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
    use cad_geom::det::DetMath;
    use serde_json::json;
    #[test]
    fn weld_named_settings_spans_and_type_sizes() {
        // the settings weld.create saves (a weld needs picks to be saved: these check the values)
        let s = Session::default();
        let saved = |p: serde_json::Value| crate::cmd::weld::settings_of(&s, &p);
        for typ in solidcraft_doc::weld::TYPES {
            saved(json!({"weld_type":typ})).unwrap().validate().unwrap();
        }
        assert_eq!(solidcraft_doc::weld::TYPES.len(), 10);
        for invalid in [
            json!({"weld_type":"groove"}),
            json!({"weld_type":"fillet","process":"MAG"}),
            json!({"weld_type":"fillet","process":"1234"}),
            json!({"weld_type":"fillet","process":"１２"}),
            json!({"weld_type":"fillet","side":"left"}),
            json!({"weld_type":"fillet","ends":"round"}),
            json!({"weld_type":"spot","spot_look":"unknown"}),
            json!({"weld_type":"fillet","reference_plane":"0"}),
            // (a and z are a butt's added fillet, guide BT08)
            json!({"weld_type":"butt","size":{"d":3}}),
            json!({"weld_type":"fillet","size":{"d":5}}),
            json!({"weld_type":"fillet","spans":{"count":1.5,"length_mm":10,"pitch_mm":40}}),
            json!({"weld_type":"fillet","spans":{"count":0,"length_mm":10,"pitch_mm":40}}),
            json!({"weld_type":"fillet","spans":{"count":10001,"length_mm":10,"pitch_mm":40}}),
            json!({"weld_type":"fillet","spans":{"count":2,"length_mm":0,"pitch_mm":40}}),
            json!({"weld_type":"fillet","spans":{"count":2,"length_mm":10,"pitch_mm":-1}}),
        ] {
            assert!(matches!(saved(invalid.clone()), Err(crate::EngineError::BadParams { .. })), "{invalid}");
        }
        let record = saved(json!({"weld_type":"butt","size":{"h":"1 mm"},"process":"135","side":"other","ends":"rounded"})).unwrap();
        assert!(record.density.is_none());
        assert_eq!(record.size.len(), 1);
        assert_eq!(record.side, "other");
        let data = saved(json!({"weld_type":"fillet","process":"522+15","position":"PB","quality":"ISO 13919-1-C","wps":"WPS-017","ndt":{"methods":{"VT":100,"UT":10},"note":"to ISO 17640"},"tail_text":"see note 4","filler":"ISO 14341-A G 3Si1"})).unwrap();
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
            json!({"weld_type":"seam","process":"52","fusion_depth":1.2}),
            json!({"weld_type":"seam","process":"22","seam_pitch":0}),
            json!({"weld_type":"spot","process":"21","seam_pitch":3}),
            json!({"weld_type":"spot","process":"52","fusion_shape":"round"}),
        ] {
            assert!(saved(invalid.clone()).is_err(), "{invalid}");
        }
        // (of another process than the setting is for: weld.create's own rule, which names the processes)
        for (process, key, value) in [("22", "fusion_depth", 0.3), ("52", "seam_pitch", 3.0)] {
            let other = json!({"weld_type":"seam","process":process,key:value});
            assert!(crate::cmd::weld::not_built(&saved(other.clone()).unwrap()).is_some(), "{other}");
        }
        let seam = saved(json!({"weld_type":"seam","spot_look":"marks_ball","nugget_depth":0.3})).unwrap();
        assert_eq!((seam.spot_look.as_str(), seam.nugget_depth), ("marks_ball", Some(0.3)));
        let laser = saved(json!({"weld_type":"seam","process":"52","fusion_depth":1,"fusion_shape":"straight"})).unwrap();
        assert_eq!((laser.fusion_depth, laser.fusion_shape.as_deref()), (Some(1.0), Some("straight")));
        assert_eq!(saved(json!({"weld_type":"seam","process":"22","seam_pitch":2.8})).unwrap().seam_pitch, Some(2.8));
        let spans = saved(json!({"weld_type":"fillet","spans":{"count":2,"length_mm":"1 cm","pitch_mm":"40 mm"}})).unwrap().spans.unwrap();
        assert_eq!((spans.count, spans.length_mm, spans.pitch_mm), (2, 10., 40.));
        // the other side's own weld: its sizes evaluated, or its type's basic ones
        let both = saved(json!({"weld_type":"fillet","both_sides":true,"other_side":{"weld_type":"fillet","size":{"a":"0.5 cm"}}})).unwrap();
        assert_eq!(both.other_side.as_ref().unwrap().size.get("a"), Some(&5.));
        let other =
            saved(json!({"weld_type":"fillet","both_sides":true,"other_side":{"weld_type":"butt","groove":"bevel"}})).unwrap().other_side.unwrap();
        assert_eq!((other.size.get("h"), other.face.as_str()), (Some(&1.), "flat"));
        assert!(saved(json!({"weld_type":"fillet","both_sides":true,"other_side":{"weld_type":"butt","groove":"w"}})).is_err());
        assert_eq!(saved(json!({"weld_type":"fillet","extent":["5 mm","2 cm"]})).unwrap().extent, Some([5., 20.]));
        assert!(saved(json!({"weld_type":"fillet","extent":["0 mm","0 mm"]})).is_err());
        // its own lengths: none said the arrow side's, null continuous (W478)
        let behind = |other: serde_json::Value| {
            let p = json!({"weld_type":"fillet","both_sides":true,"spans":{"count":3,"length_mm":20,"pitch_mm":40},"other_side":other});
            saved(p).map(|s| s.spans_of(true).map(|r| (r.count, r.length_mm, r.pitch_mm)))
        };
        assert_eq!(behind(json!({"weld_type":"fillet"})).unwrap(), Some((3, 20., 40.)));
        assert_eq!(behind(json!({"weld_type":"fillet","spans":null})).unwrap(), None);
        assert_eq!(behind(json!({"weld_type":"fillet","spans":{"count":2,"length_mm":"3 cm","pitch_mm":50}})).unwrap(), Some((2, 30., 50.)));
        assert!(behind(json!({"weld_type":"fillet","spans":{"count":0,"length_mm":30,"pitch_mm":50}})).is_err());
        let row = json!({"count":4,"length_mm":"30 mm","pitch_mm":"50 mm"});
        let sections = saved(json!({"weld_type":"fillet","spans":row,"sections":[{"number":2,"start":"6.5 cm","length":"35 mm","ends":"tapered"},{"number":3,"skip":true}]}))
            .unwrap()
            .sections;
        assert_eq!(
            (sections[0].start, sections[0].length, sections[0].ends.as_deref(), sections[1].skip),
            (Some(65.), Some(35.), Some("tapered"), true)
        );
        // a section belongs to a row, is named once, and has a usable shape
        for sections in [json!([{"number":2,"skip":true},{"number":2}]), json!([{"number":0}]), json!([{"number":1,"ends":"pointy"}])] {
            assert!(saved(json!({"weld_type":"fillet","spans":row,"sections":sections})).is_err(), "{sections}");
        }
        assert!(saved(json!({"weld_type":"fillet","sections":[{"number":1,"skip":true}]})).is_err());
        // a partial butt weld's depths along the joint (W25): the first is its size s, over four times each change
        let deep = |s: &str, end: &str| {
            let depths = json!([{"at":0,"depth":"8 mm"},{"at":end,"depth":4}]);
            saved(json!({"weld_type":"butt","penetration":"partial","size":{"s":s},"depths":depths}))
        };
        let depths = deep("8", "1.6 cm").unwrap().depths;
        assert_eq!(depths.iter().map(|d| (d.at, d.depth)).collect::<Vec<_>>(), [(0., 8.), (16., 4.)]);
        assert!(deep("8", "10 mm").is_err_and(|e| e.to_string().contains("needs 16.00 mm")));
        assert!(deep("6", "20 mm").is_err());
        assert!(saved(json!({"weld_type":"fillet","depths":[{"at":0,"depth":3},{"at":50,"depth":4}]})).is_err());
    }
    /// A fillet given by its leg or its throat alone is saved as sized by that one, on the other side
    /// too, and has its symbol; given by both, `size_by_leg` says which.
    #[test]
    fn a_fillet_is_sized_by_the_leg_or_throat_given() {
        use solidcraft_feature_weld::symbol_drawing::Size;
        let s = Session::default();
        let saved = |p: serde_json::Value| crate::cmd::weld::settings_of(&s, &p).unwrap();
        for (p, by_leg, size) in [
            (json!({"weld_type":"fillet","size":{"z":5}}), true, Size::Leg(5.)),
            (json!({"weld_type":"fillet","size":{"z":5},"size_by_leg":false}), true, Size::Leg(5.)),
            (json!({"weld_type":"fillet","size":{"a":4},"size_by_leg":true}), false, Size::Throat(4.)),
            // no size, picked on no sheet: the basic throat, 3 mm
            (json!({"weld_type":"fillet","size_by_leg":true}), false, Size::Throat(3.)),
            (json!({"weld_type":"fillet","size":{"a":4,"z":5}}), false, Size::Throat(4.)),
            (json!({"weld_type":"fillet","size":{"a":4,"z":5},"size_by_leg":true}), true, Size::Leg(5.)),
        ] {
            let settings = saved(p.clone());
            assert_eq!(settings.size_by_leg, by_leg, "{p}");
            assert_eq!(settings.symbol().unwrap().arrow_side.unwrap().size, Some(size), "{p}");
        }
        let both = saved(json!({"weld_type":"fillet","size":{"a":3},"both_sides":true,"other_side":{"weld_type":"fillet","size":{"z":4}}}));
        assert_eq!((both.size_by_leg, both.other_side.unwrap().size_by_leg), (false, true));
    }
    /// Layers of a surfacing weld that are no whole number or over the most, and a partly filled plug
    /// without its depth, are refused in a new weld and open as saved in an older design.
    #[test]
    fn weld_create_refuses_what_an_older_design_still_opens_with() {
        let s = Session::default();
        for (p, why) in [
            (json!({"weld_type":"surfacing","size":{"t":3,"n":2.5}}), "whole number"),
            (json!({"weld_type":"surfacing","size":{"t":3,"n":25}}), "whole number"),
            (json!({"weld_type":"plug","penetration":"partial","size":{"h":1}}), "depth of filling"),
            (json!({"weld_type":"fillet","both_sides":true,"other_side":{"weld_type":"plug","penetration":"partial","size":{"h":1}}}), "other side"),
        ] {
            let told = crate::cmd::weld::settings_of(&s, &p).unwrap_err().to_string();
            assert!(told.contains(why), "{p}: {told}");
            let record = json!({"id":1,"number":1,"settings":p,"symbol":null});
            let opened: solidcraft_doc::weld::WeldRecord = serde_json::from_value(record).unwrap_or_else(|e| panic!("{p}: {e}"));
            assert_eq!(opened.settings.size.get("n"), p["size"]["n"].as_f64().as_ref(), "{p}");
        }
        for p in [json!({"weld_type":"surfacing","size":{"t":3,"n":20}}), json!({"weld_type":"plug","penetration":"partial","size":{"s":2}})] {
            crate::cmd::weld::settings_of(&s, &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        }
    }
    /// A fillet weld's face set on each half (#24180 W23): `face2` and size `h2` are saved.
    #[test]
    fn weld_create_saves_a_face_on_each_half_of_a_fillet() {
        let s = Session::default();
        let settings = |p: serde_json::Value| crate::cmd::weld::settings_of(&s, &p);
        let saved = settings(
            json!({"weld_type":"fillet","different_halves":true,"face":"convex","face2":"flat","size":{"z":6,"h":1,"h2":0.5},"size_by_leg":true}),
        )
        .unwrap();
        assert_eq!((saved.different_halves, saved.face2.as_deref(), saved.size.get("h2")), (true, Some("flat"), Some(&0.5)));
        for invalid in [
            json!({"weld_type":"fillet","different_halves":true,"face2":"unknown"}),
            json!({"weld_type":"butt","face2":"flat"}),
            json!({"weld_type":"butt","size":{"h":1,"h2":1}}),
            json!({"weld_type":"fillet","both_sides":true,"other_side":{"weld_type":"fillet","face2":"unknown"}}),
            json!({"weld_type":"fillet","both_sides":true,"other_side":{"weld_type":"butt","face2":"flat"}}),
        ] {
            assert!(matches!(settings(invalid.clone()), Err(crate::EngineError::BadParams { .. })), "{invalid}");
        }
        // the other side's own (H46)
        let own = json!({"weld_type":"fillet","face2":"concave","size":{"a":4,"h":1,"h2":"0.5 mm"}});
        let both = settings(json!({"weld_type":"fillet","both_sides":true,"other_side":own})).unwrap();
        let other = both.other_side.unwrap();
        assert_eq!((both.different_halves, other.face2.as_deref(), other.size.get("h2")), (false, Some("concave"), Some(&0.5)));
    }
    #[test]
    fn weld_schemas_match_keys_and_replies() {
        crate::schema::tests::assert_strict_keeps_todays_errors(&[
            ("weld.create", json!({"weld_type":"unknown"})),
            ("weld.create", json!({"weld_type":"fillet","size":{"a":-1}})),
            ("weld.create", json!({"weld_type":"fillet","face":"unknown"})),
        ]);
        // (the keys inside `joint` and `details`: weld_create_reads_its_settings_in_groups)
        assert_keys(
            input_schema_for::<WeldCreateParams>(),
            &[
                "add_fillet",
                "all_around",
                "angle",
                "bead_colour",
                "blend_toes",
                "both_sides",
                "corners",
                "corners_at",
                "density",
                "details",
                "different_halves",
                "ends",
                "extent",
                "face",
                "face2",
                "field_weld",
                "filler",
                "flip_up",
                "groove",
                "joint",
                "last_end",
                "merge_crossing",
                "ndt",
                "nugget_depth",
                "other_side",
                "overlap",
                "pass_height",
                "passes",
                "passes_shown",
                "passes_vertical",
                "path",
                "penetration",
                "penetration_shown",
                "picks",
                "plain_texture",
                "position",
                "process",
                "quality",
                "reference_plane",
                "replace",
                "root",
                "root_face",
                "root_gap",
                "root_radius",
                "sections",
                "sharp_mitre",
                "sheet_picked",
                "side",
                "size",
                "size_by_leg",
                "spans",
                "spot_look",
                "spots_grouped",
                "staggered",
                "symbol",
                "symbol_look",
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
        // (a weld must be placed, and placed on the model it must build: each on a T joint of its own)
        for (n, extra) in [(0, json!({})), (1, json!({"size":{"z":"5 mm"}}))] {
            let p = crate::tests::tee_weld(&mut s, n, extra);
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
    /// The schemas `engine.describe` publishes for the commands that take a weld symbol accept
    /// what `weld.create` reads (each kind with a size it takes, each contour, a groove's gap and
    /// angle), and refuse an unknown word or key and a number out of its range as it does.
    #[test]
    fn published_weld_symbol_schemas_take_every_symbol_the_commands_read() {
        /// `conforms` reads neither `oneOf` nor `const`: the same schema in the words it reads.
        fn plain(node: &serde_json::Value) -> serde_json::Value {
            use serde_json::Value;
            match node {
                Value::Object(o) => Value::Object(
                    o.iter()
                        .map(|(k, v)| match k.as_str() {
                            "oneOf" => ("anyOf".to_string(), plain(v)),
                            "const" => ("enum".to_string(), json!([v])),
                            _ => (k.clone(), plain(v)),
                        })
                        .collect(),
                ),
                Value::Array(a) => Value::Array(a.iter().map(plain).collect()),
                _ => node.clone(),
            }
        }
        let mut s = Session::default();
        let mut published = |id: &str| plain(&s.execute("engine.describe", &json!({"command":id})).unwrap()["input"]);
        let schemas = [published("weld.create"), published("drawing.manual_weld.add"), published("drawing.manual_weld.edit")];
        let s = Session::default();
        let edge = json!({"edge":{"body":"Box","index":0}});
        let id = solidcraft_doc::ids::encode(1);
        // [the published schemas take the symbol, weld.create reads it]
        let taken = |symbol: &serde_json::Value| {
            let create = json!({"weld_type":"fillet","symbol":symbol});
            let calls = [create.clone(), json!({"view":id,"controls":edge,"at":[0, 0],"weld":symbol}), json!({"weld":id,"set":{"weld":symbol}})];
            let by_schema: Vec<bool> = schemas.iter().zip(&calls).map(|(schema, call)| conforms(schema, schema, call)).collect();
            (by_schema, crate::cmd::weld::settings_of(&s, &create).is_ok())
        };
        let on_arrow_side = |side: serde_json::Value| json!({"arrow_side":side,"other_side":null,"all_round":false,"field":false,"tail":null});
        let depth = json!({"kind":"butt_penetration","mm":4});
        let size = json!({"kind":"nominal","mm":8});
        let kinds = [
            ("fillet", json!({"kind":"unequal_legs","mm":{"first_mm":5,"second_mm":8}})),
            ("square_butt", depth.clone()),
            ("single_v_butt", depth.clone()),
            ("single_bevel_butt", depth.clone()),
            ("v_broad_root_butt", depth.clone()),
            ("bevel_broad_root_butt", depth.clone()),
            ("single_u_butt", depth.clone()),
            ("single_j_butt", depth.clone()),
            ("flare_v_butt", depth.clone()),
            ("flare_bevel_butt", depth.clone()),
            ("edge", size.clone()),
            ("plug", size.clone()),
            ("spot", size.clone()),
            ("resistance_spot", size.clone()),
            ("seam", size.clone()),
            ("resistance_seam", size.clone()),
            ("stake", size.clone()),
            ("stud", size.clone()),
            ("surfacing", size),
            ("backing_run", json!(null)),
            ("backing_strip", json!(null)),
            ("melt_through", json!({"kind":"nominal","mm":2})),
        ];
        let mut sides: Vec<_> = kinds.iter().map(|(kind, size)| json!({"kind":kind,"size":size})).collect();
        for size in [
            json!({"kind":"leg","mm":5}),
            json!({"kind":"throat","mm":3.5}),
            json!({"kind":"deep_penetration_throat","mm":{"total_mm":7,"nominal_mm":5}}),
        ] {
            sides.push(json!({"kind":"fillet","size":size,"length_mm":20,"intermittent":{"count":3,"pitch_mm":50}}));
        }
        for contour in ["flush", "convex", "concave", "toes_blended"] {
            sides.push(json!({"kind":"fillet","contour":contour}));
        }
        sides.push(json!({"kind":"single_v_butt","size":depth,"gap_mm":2,"angle_deg":60}));
        // a plug's hole or slot, a fillet over a groove, lengths opposite the other side's spaces
        sides.push(json!({"kind":"plug","size":{"kind":"hole","mm":{"wide_mm":12}}}));
        sides.push(json!({"kind":"plug","size":{"kind":"hole","mm":{"wide_mm":12,"slot":true,"depth_mm":6}},"length_mm":30}));
        sides.push(json!({"kind":"single_v_butt","size":depth,"fillet":{"kind":"leg","mm":5}}));
        sides.push(json!({"kind":"fillet","length_mm":20,"intermittent":{"count":3,"pitch_mm":50,"staggered":true}}));
        for side in sides {
            assert_eq!(taken(&on_arrow_side(side.clone())), (vec![true; 3], true), "{side}");
        }
        for side in [
            json!({"kind":"scarf"}),
            json!({"kind":"fillet","size":{"kind":"width","mm":5}}),
            json!({"kind":"fillet","size":{"kind":"unequal_legs","mm":{"first_mm":5}}}),
            json!({"kind":"fillet","size":{"kind":"unequal_legs","mm":{"first_mm":5,"second_mm":8,"third_mm":9}}}),
            json!({"kind":"fillet","contour":"flat"}),
            json!({"kind":"single_v_butt","gap":2}),
            json!({"kind":"fillet","size":{"kind":"leg","mm":0}}),
            json!({"kind":"fillet","size":{"kind":"unequal_legs","mm":{"first_mm":5,"second_mm":100_001}}}),
            json!({"kind":"fillet","length_mm":0}),
            json!({"kind":"fillet","length_mm":20,"intermittent":{"count":1,"pitch_mm":50}}),
            json!({"kind":"plug","size":{"kind":"hole","mm":{"wide_mm":0}}}),
            json!({"kind":"plug","size":{"kind":"hole","mm":{"slot":true}}}),
            json!({"kind":"single_v_butt","fillet":{"kind":"leg","mm":0}}),
            json!({"kind":"single_v_butt","gap_mm":0}),
            json!({"kind":"single_v_butt","angle_deg":0}),
            json!({"kind":"single_v_butt","angle_deg":360}),
        ] {
            assert_eq!(taken(&on_arrow_side(side.clone())), (vec![false; 3], false), "{side}");
        }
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
        let p = crate::tests::tee_weld(&mut s, 0, json!({"size":{"z":"5 mm"}}));
        s.execute("weld.create", &p).unwrap();
        assert_eq!(s.doc.welds[0].settings.symbol_standard, "iso2553_2019_a", "no design standard: as before");
        let r = s.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"})).unwrap();
        assert_eq!(r["standard"], "aws_a2_4_2020", "{r}");
        assert!(conforms(&schema, &schema, &r), "{r}");
        assert_eq!(saved(&s)["weld_standard"], "aws_a2_4_2020");
        let back = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
        assert_eq!(back.weld_standard.as_deref(), Some("aws_a2_4_2020"), "read back");
        let p = crate::tests::tee_weld(&mut s, 1, json!({"size":{"z":"4 mm"}}));
        s.execute("weld.create", &p).unwrap();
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
        let p = crate::tests::tee_weld(&mut s, 0, json!({"size":{"a":"5 mm","s":"7 mm"}}));
        s.execute("weld.create", &p).unwrap();
        let undo = s.undo.len();
        let deep = s.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"}));
        assert!(deep.as_ref().is_err_and(|e| e.to_string().contains("W1 has no symbol under aws_a2_4_2020")), "{deep:?}");
        assert_eq!((s.undo.len(), s.doc.weld_standard.clone()), (undo, None), "every weld updates or none does");
        assert_eq!(s.doc.welds[0].settings.symbol_standard, "iso2553_2019_a");
        s.execute("edit.undo", &json!({})).unwrap();
        let p = crate::tests::tee_weld(&mut s, 1, json!({"size":{"a":"5 mm"}}));
        s.execute("weld.create", &p).unwrap();
        let p = crate::tests::tee_weld(&mut s, 2, json!({"size":{"z":"6 mm"}}));
        s.execute("weld.create", &p).unwrap();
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
    /// #37634: a new weld the design's standard has no symbol for is refused as the switch to that
    /// standard is, and nothing is saved; a size it draws is taken.
    #[test]
    fn an_aws_design_refuses_a_new_deep_penetration_fillet() {
        let mut s = Session::default();
        s.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"})).unwrap();
        let mut p = crate::tests::tee_weld(&mut s, 0, json!({"size":{"a":"5 mm","s":"7 mm"}}));
        let undo = s.undo.len();
        let refused = s.execute("weld.create", &p);
        assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("aws_a2_4_2020 has no symbol for this weld")), "{refused:?}");
        assert_eq!((s.undo.len(), s.doc.welds.len()), (undo, 0), "nothing is saved");
        p["size"] = json!({"a":"5 mm"});
        s.execute("weld.create", &p).unwrap();
        assert_eq!(s.doc.welds.len(), 1, "a plain throat is sized by its leg");
        // ISO 2553 draws the deep throat.
        let mut s = Session::default();
        s.execute("weld.standard", &json!({"standard":"iso2553_2019_b"})).unwrap();
        let p = crate::tests::tee_weld(&mut s, 0, json!({"size":{"a":"5 mm","s":"7 mm"}}));
        s.execute("weld.create", &p).unwrap();
        assert_eq!(s.doc.welds.len(), 1);
    }
    /// #37634: the check on a new weld's symbol does not take away a fillet laid in lengths: an AWS
    /// design takes it, and lets it be edited. Its size is still checked.
    #[test]
    fn an_aws_design_takes_and_edits_an_intermittent_fillet() {
        let mut s = Session::default();
        s.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"})).unwrap();
        let lengths = json!({"count":3,"length_mm":8,"pitch_mm":15});
        let mut p = crate::tests::tee_weld(&mut s, 0, json!({"size":{"z":"4 mm"},"spans":lengths}));
        let id = s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap();
        assert_eq!(s.doc.welds.len(), 1);
        assert_eq!(s.doc.welds[0].settings.spans.as_ref().map(|r| (r.count, r.length_mm, r.pitch_mm)), Some((3, 8.0, 15.0)));
        p["replace"] = json!(id);
        p["size"] = json!({"z":"5 mm"});
        s.execute("weld.create", &p).unwrap();
        assert_eq!(s.doc.welds.len(), 1, "edited, not added");
        assert_eq!(s.doc.welds[0].settings.size.get("z"), Some(&5.0));
        assert!(s.doc.welds[0].settings.spans.is_some(), "still laid in lengths");
        p["size"] = json!({"a":"5 mm","s":"7 mm"});
        let refused = s.execute("weld.create", &p);
        assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("has no symbol for this weld")), "{refused:?}");
        assert_eq!(s.doc.welds[0].settings.size.get("z"), Some(&5.0), "a refused edit changes nothing");
    }
    /// AlexanderMech and the review on #29347: under AWS a throat becomes the leg that keeps it at the
    /// weld's own joint angle and with its own face, on a switch and for a new weld; joints at
    /// different angles, which no one leg serves, refuse the switch by the weld's name.
    #[test]
    fn an_aws_design_sizes_fillets_by_the_leg_that_keeps_their_throat() {
        use solidcraft_doc::weld_tolerance::ACCURACY;
        // a base 8 high and a web 30 high on it, its top `lean` over to -x: its +x side is 120 degrees to
        // the base's top where that is 30 / tan 60
        let web_on_base = |s: &mut Session, lean: f64, extra: serde_json::Value| {
            s.execute("solid.box", &json!({"length":120,"width":40,"height":8,"corner":[-60,-20,0],"operation":"new","body_name":"Base"})).unwrap();
            s.execute("sketch.create", &json!({"plane":"XZ"})).unwrap();
            // (the XZ plane's second axis points down)
            let points = json!([[4.0, -8.0], [4.0 - lean, -38.0], [-8.0 - lean, -38.0], [-8.0, -8.0], [4.0, -8.0]]);
            s.execute("sketch.line", &json!({"points":points})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("solid.extrude", &json!({"distance":40,"symmetric":true,"operation":"new","body_name":"Web"})).unwrap();
            let state = s.model.state();
            let hit = |name: &str, from: [f64; 3], dir: [f64; 3]| {
                let hits = state.body(name).unwrap().body.face_hits_by_ray(from, dir).unwrap();
                hits.into_iter().min_by(|a, b| a.distance.total_cmp(&b.distance)).unwrap()
            };
            let (side, top) = (hit("Web", [40.0, 0.0, 20.0], [-1.0, 0.0, 0.0]), hit("Base", [20.0, 0.0, 50.0], [0.0, 0.0, -1.0]));
            let mut weld = json!({"weld_type":"fillet","face":"flat","size":{"a":5},"picks":{"line":[
                {"face":side.point,"body":"Web","index":side.face},
                {"face":top.point,"body":"Base","index":top.face}
            ]}});
            weld.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            weld
        };
        let volume = |s: &Session| s.weld_beads().iter().map(|b| b.body.volume_at(1e-9).unwrap()).sum::<f64>();
        let leg = |s: &Session| {
            let w = &s.doc.welds[0].settings;
            assert!(w.size_by_leg && !w.size.contains_key("a"), "{:?}", w.size);
            w.size["z"]
        };
        let over = 30.0 / 3f64.sqrt();
        let aws = json!({"standard":"aws_a2_4_2020"});
        // 120 degrees: a 5 throat takes a 10 leg, and the bead stays as it was
        let mut s = Session::default();
        let weld = web_on_base(&mut s, over, json!({}));
        s.execute("weld.create", &weld).unwrap();
        let before = volume(&s);
        s.execute("weld.standard", &aws).unwrap();
        assert!((leg(&s) - 10.0).abs() < 1e-6, "{}", leg(&s));
        assert!((volume(&s) - before).abs() < before * 1e-6, "{} against {before}", volume(&s));
        // the web leans the other way on its other side (60 degrees): no one leg keeps both throats
        let mut s = Session::default();
        let weld = web_on_base(&mut s, over, json!({"both_sides":true}));
        s.execute("weld.create", &weld).unwrap();
        let doc = s.doc.clone();
        let refused = s.execute("weld.standard", &aws);
        assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("W1") && e.to_string().contains("no one leg")), "{refused:?}");
        assert_eq!(s.doc, doc, "every weld updates or none does");
        // a concave face 1 deep: the throat counts the dip and stays 5
        let mut s = Session::default();
        let weld = web_on_base(&mut s, 0.0, json!({"face":"concave","size":{"a":5,"h":1}}));
        s.execute("weld.create", &weld).unwrap();
        let before = volume(&s);
        s.execute("weld.standard", &aws).unwrap();
        assert!(leg(&s) > 5.0 * std::f64::consts::SQRT_2 + 1.0, "the leg takes the dip: {}", leg(&s));
        let built = solidcraft_kernel::bead::legs_and_throat(solidcraft_kernel::bead::Size::Legs([leg(&s); 2]), std::f64::consts::FRAC_PI_2, -1.0);
        assert!(built.is_some_and(|(_, throat)| (throat - 5.0).abs() < ACCURACY), "{built:?}");
        assert!((volume(&s) - before).abs() < before * 1e-6, "{} against {before}", volume(&s));
        // a new weld with no size in an AWS design: its default throat is saved as its leg, so its
        // symbol draws
        let mut s = Session::default();
        s.execute("weld.standard", &aws).unwrap();
        let weld = crate::tests::tee_weld(&mut s, 0, json!({}));
        s.execute("weld.create", &weld).unwrap();
        assert!((leg(&s) - 3.0 * std::f64::consts::SQRT_2).abs() < 1e-6, "{}", leg(&s));
        let symbol = s.doc.welds[0].symbol.clone().unwrap();
        use solidcraft_feature_weld::symbol_drawing::{Convention, Style};
        let round = |v: f64| Ok((format!("{v:.1}"), (v * 10.0).round() / 10.0));
        let drawn = symbol.draw(Convention::AwsA2_4_2020, Style::default(), round, |t, h| t.len() as f64 * h * 0.6).unwrap();
        assert!(drawn.text.iter().any(|t| t.text == "4.2"), "{:?}", drawn.text.iter().map(|t| &t.text).collect::<Vec<_>>());
    }
    /// W42: switching to GB/T accepts the switch and names any weld the standard cannot draw
    /// (unequal fillet legs) in `notes`, while a drawable throat (kept as throat) and valid
    /// permanent or removable backing strips switch cleanly without false-positive notices.
    #[test]
    fn weld_standard_gb_notes_unequal_legs_and_accepts_drawable_throat_and_backing() {
        let mut s = Session::default();
        let schema = serde_json::to_value(output_schema_for::<WeldDesignStandard>()).unwrap();
        let p1 = crate::tests::tee_weld(&mut s, 0, json!({"size":{"z":"6 mm"}}));
        s.execute("weld.create", &p1).unwrap();
        let p2 = crate::tests::tee_weld(&mut s, 1, json!({"size":{"z1":"6 mm","z2":"4 mm"}}));
        s.execute("weld.create", &p2).unwrap();
        let undo = s.undo.len();
        let r = s.execute("weld.standard", &json!({"standard":"gb_t_324_2008"})).unwrap();
        assert!(conforms(&schema, &schema, &r), "{r}");
        assert_eq!(r["standard"], "gb_t_324_2008", "{r}");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        assert_eq!(s.doc.weld_standard.as_deref(), Some("gb_t_324_2008"));
        assert!(s.doc.welds.iter().all(|w| w.settings.symbol_standard == "gb_t_324_2008"));
        let notes: Vec<&str> = r["notes"].as_array().unwrap().iter().filter_map(serde_json::Value::as_str).collect();
        assert_eq!(notes.len(), 1, "{r}");
        assert!(notes[0].contains("W2") && notes[0].contains("two different legs") && !notes[0].contains("welding symbol:"), "{notes:?}");
        // weld.create in a GB/T design also accepts unequal legs with a notice (not refused)
        let p3 = crate::tests::tee_weld(&mut s, 2, json!({"size":{"z1":"6 mm","z2":"4 mm"}}));
        let made = s.execute("weld.create", &p3).unwrap();
        assert!(made["notes"].to_string().contains("GB/T 324"), "{made}");
        // undo back past create, tee_weld's boxes and the switch restores ISO A cleanly
        while s.undo.len() > undo {
            s.execute("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(s.doc.weld_standard, None);
        assert!(s.doc.welds.iter().all(|w| w.settings.symbol_standard == "iso2553_2019_a"));

        // Drawable throat (a=5, preserved as throat) and backed grooves (permanent M, removable MR): clean switch
        let mut s = Session::default();
        let p = crate::tests::tee_weld(&mut s, 0, json!({"size":{"a":"5 mm"}}));
        s.execute("weld.create", &p).unwrap();
        for (n, root) in [(2u32, "backing_permanent"), (3u32, "backing_removable")] {
            let mut settings = solidcraft_doc::weld::WeldSettings {
                weld_type: "butt".into(),
                groove: "v".into(),
                penetration: "full".into(),
                root: root.into(),
                size: std::collections::BTreeMap::from([("h".into(), 1.0)]),
                ..Default::default()
            };
            settings.symbol_standard = "iso2553_2019_a".into();
            settings.validate().unwrap();
            let symbol = settings.symbol().unwrap();
            let doc = s.doc_mut();
            let id = doc.allocate_id().unwrap();
            doc.welds.push(solidcraft_doc::weld::WeldRecord {
                id,
                number: n,
                label: None,
                settings,
                symbol: Some(symbol),
                symbol_place: None,
                suppressed: false,
                symbol_deleted: false,
                review: None,
                tests: Vec::new(),
            });
        }
        let r = s.execute("weld.standard", &json!({"standard":"gb_t_324_2008"})).unwrap();
        assert!(conforms(&schema, &schema, &r), "{r}");
        assert_eq!(r["standard"], "gb_t_324_2008", "{r}");
        assert!(r.get("notes").is_none(), "drawable throat and backed grooves produce no undrawn notice: {r}");
        assert_eq!(s.doc.welds[0].settings.size.get("a"), Some(&5.0), "saved throat stays as throat");
    }
    /// W42: switching to JIS accepts the switch and names an uncounted intermittent fillet in
    /// `notes`, while a counted intermittent fillet switches cleanly.
    #[test]
    fn weld_standard_jis_notes_uncounted_intermittent_and_accepts_counted() {
        let mut s = Session::default();
        let p = crate::tests::tee_weld(&mut s, 0, json!({"size":{"z":"4 mm"},"symbol":{"by_hand":{"arrow_side":{"length_mm":8,"pitch_mm":15}}}}));
        s.execute("weld.create", &p).unwrap();
        let r = s.execute("weld.standard", &json!({"standard":"jis_z_3021_2016"})).unwrap();
        assert_eq!(r["standard"], "jis_z_3021_2016", "{r}");
        assert_eq!(s.doc.weld_standard.as_deref(), Some("jis_z_3021_2016"));
        assert_eq!(s.doc.welds[0].settings.symbol_standard, "jis_z_3021_2016");
        let notes: Vec<&str> = r["notes"].as_array().unwrap().iter().filter_map(serde_json::Value::as_str).collect();
        assert_eq!(notes.len(), 1, "{r}");
        assert!(notes[0].contains("W1") && notes[0].contains("count"), "{notes:?}");
        // weld.create in a JIS design also accepts an uncounted intermittent symbol with a notice
        let p2 = crate::tests::tee_weld(&mut s, 1, json!({"size":{"z":"4 mm"},"symbol":{"by_hand":{"arrow_side":{"length_mm":8,"pitch_mm":15}}}}));
        let made = s.execute("weld.create", &p2).unwrap();
        assert!(made["notes"].to_string().contains("JIS Z 3021"), "{made}");

        // With a count, JIS draws the symbol cleanly without notes
        let mut s = Session::default();
        let p = crate::tests::tee_weld(&mut s, 0, json!({"size":{"z":"4 mm"},"spans":{"count":3,"length_mm":8,"pitch_mm":15}}));
        s.execute("weld.create", &p).unwrap();
        let r = s.execute("weld.standard", &json!({"standard":"jis_z_3021_2016"})).unwrap();
        assert_eq!(r["standard"], "jis_z_3021_2016", "{r}");
        assert!(r.get("notes").is_none(), "counted intermittent fillet switches cleanly: {r}");
    }
    /// W42: switching to GOST accepts the switch and names welds missing `joint_standard` or
    /// `weld_code` in `notes`, while a weld with both (including intermittent lengths) switches
    /// cleanly and formats its GOST shelf text.
    #[test]
    fn weld_standard_gost_notes_missing_designation_and_accepts_complete() {
        // Missing both (even with an unrelated process tail), missing weld_code alone, missing joint_standard alone
        let mut s = Session::default();
        let p1 = crate::tests::tee_weld(&mut s, 0, json!({"size":{"z":"5 mm"},"process":"135"}));
        s.execute("weld.create", &p1).unwrap();
        let p2 = crate::tests::tee_weld(&mut s, 1, json!({"size":{"z":"5 mm"},"details":{"joint_standard":"5264-80"}}));
        s.execute("weld.create", &p2).unwrap();
        let p3 = crate::tests::tee_weld(&mut s, 2, json!({"size":{"z":"5 mm"},"details":{"weld_code":"Т1"}}));
        s.execute("weld.create", &p3).unwrap();
        let r = s.execute("weld.standard", &json!({"standard":"gost_2_312_72"})).unwrap();
        assert_eq!(r["standard"], "gost_2_312_72", "{r}");
        assert_eq!(s.doc.weld_standard.as_deref(), Some("gost_2_312_72"));
        assert!(s.doc.welds.iter().all(|w| w.settings.symbol_standard == "gost_2_312_72"));
        let notes: Vec<&str> = r["notes"].as_array().unwrap().iter().filter_map(serde_json::Value::as_str).collect();
        assert_eq!(notes.len(), 3, "{r}");
        assert!(notes[0].contains("W1") && notes[0].contains("joint standard") && notes[0].contains("weld code"), "{notes:?}");
        assert!(notes[1].contains("W2") && notes[1].contains("weld code"), "{notes:?}");
        assert!(notes[2].contains("W3") && notes[2].contains("joint standard"), "{notes:?}");
        // weld.create in a GOST design also accepts a weld missing its designation with a notice
        let p4 = crate::tests::tee_weld(&mut s, 3, json!({"size":{"z":"5 mm"}}));
        let made = s.execute("weld.create", &p4).unwrap();
        assert!(made["notes"].to_string().contains("GOST 2.312-72"), "{made}");

        // With both joint_standard and weld_code (and intermittent spans), GOST switches cleanly
        let mut s = Session::default();
        let p = crate::tests::tee_weld(
            &mut s,
            0,
            json!({"size":{"z":"5 mm"},"spans":{"count":3,"length_mm":8,"pitch_mm":15},"details":{"joint_standard":"5264-80","weld_code":"Т1"}}),
        );
        let id = s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap();
        let r = s.execute("weld.standard", &json!({"standard":"gost_2_312_72"})).unwrap();
        assert_eq!(r["standard"], "gost_2_312_72", "{r}");
        assert!(r.get("notes").is_none(), "complete GOST designation switches cleanly: {r}");
        let _ = s.weld_beads();
        assert_eq!(s.weld_symbol_text(id).as_deref(), Some("ГОСТ 5264-80-Т1-◺5-8/15"));
    }
    /// W42: an unknown standard name error lists all six canonical standards, and all six names
    /// round-trip through save/reload and undo cleanly.
    #[test]
    fn weld_standard_six_names_round_trip_and_undo() {
        use solidcraft_doc::weld::SYMBOL_STANDARDS;
        let mut s = Session::default();
        let err = s.execute("weld.standard", &json!({"standard":"not_a_standard"})).unwrap_err().to_string();
        for name in SYMBOL_STANDARDS {
            assert!(err.contains(name), "error must list {name}: {err}");
        }
        let p = crate::tests::tee_weld(&mut s, 0, json!({"size":{"z":"5 mm"},"details":{"joint_standard":"5264-80","weld_code":"Т1"}}));
        s.execute("weld.create", &p).unwrap();
        for &name in SYMBOL_STANDARDS {
            let undo = s.undo.len();
            let r = s.execute("weld.standard", &json!({"standard":name})).unwrap();
            assert_eq!(r["standard"], name, "{r}");
            assert!(r.get("notes").is_none(), "{name}: {r}");
            assert_eq!(s.undo.len(), undo + 1, "{name}");
            assert_eq!(s.doc.welds[0].settings.symbol_standard, name);
            let back = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
            assert_eq!(back.weld_standard.as_deref(), Some(name), "round-trip {name}");
            // setting the same standard again adds no undo step
            s.execute("weld.standard", &json!({"standard":name})).unwrap();
            assert_eq!(s.undo.len(), undo + 1, "no-op {name}");
        }
        // undoing walks back through every standard to unset
        for expected in SYMBOL_STANDARDS.iter().rev().skip(1).map(|&n| Some(n)).chain(std::iter::once(None)) {
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(s.doc.weld_standard.as_deref(), expected);
        }
        assert_eq!(s.doc.welds[0].settings.symbol_standard, "iso2553_2019_a");
    }
    /// W42: `weld.standard` checks the built symbol as the view draws it (matching `weld.create`
    /// and `weld.status`), catching intermittent rows cut down to a single length on a short joint
    /// under GOST, while skipping suppressed welds and welds whose symbol was deleted.
    #[test]
    fn weld_standard_checks_built_symbol_and_skips_suppressed_or_deleted() {
        let mut s = Session::default();
        // 40 mm tee joint with 15 mm lengths at 50 mm pitch: only 1 length fits (no pitch to write under GOST)
        let p1 = crate::tests::tee_weld(
            &mut s,
            0,
            json!({"size":{"z":"5 mm"},"spans":{"count":3,"length_mm":15,"pitch_mm":50},"details":{"joint_standard":"5264-80","weld_code":"Т1"}}),
        );
        let id1 = s.execute("weld.create", &p1).unwrap()["id"].as_u64().unwrap();
        let p2 = crate::tests::tee_weld(&mut s, 1, json!({"size":{"z1":"6 mm","z2":"4 mm"}}));
        let id2 = s.execute("weld.create", &p2).unwrap()["id"].as_u64().unwrap();
        s.execute("weld.suppress", &json!({"ids":[id2],"suppressed":true})).unwrap();
        let p3 = crate::tests::tee_weld(&mut s, 2, json!({"size":{"z1":"6 mm","z2":"4 mm"}}));
        let id3 = s.execute("weld.create", &p3).unwrap()["id"].as_u64().unwrap();
        s.execute("weld.symbol.delete", &json!({"ids":[id3]})).unwrap();

        // Double switch (ISO → JIS → GOST) without calling weld_beads() in between: the second
        // switch refreshes out-of-date beads so the cut-row single length is still caught under GOST.
        let jis = s.execute("weld.standard", &json!({"standard":"jis_z_3021_2016"})).unwrap();
        assert!(jis.get("notes").is_none(), "JIS draws the cut row cleanly: {jis}");
        let r = s.execute("weld.standard", &json!({"standard":"gost_2_312_72"})).unwrap();
        assert_eq!(r["standard"], "gost_2_312_72", "{r}");
        let notes: Vec<&str> = r["notes"].as_array().unwrap().iter().filter_map(serde_json::Value::as_str).collect();
        assert_eq!(notes.len(), 1, "only W1 is named; suppressed W2 and deleted-symbol W3 are skipped: {r}");
        assert!(notes[0].contains("W1") && notes[0].contains("no form") && !notes[0].contains("welding symbol:"), "{notes:?}");
        let _ = s.weld_beads();
        assert_eq!(s.weld_symbol_text(id1), None, "matches view/export: no GOST text for single-length cut row");
    }
    /// W42: switching ISO → JIS → AWS keeps a built symbol following its weld's settings rather
    /// than treating JIS's generated tail text as hand-set when moving to AWS.
    #[test]
    fn weld_standard_iso_jis_aws_updates_built_symbol() {
        let mut s = Session::default();
        let p = crate::tests::tee_weld(&mut s, 0, json!({"weld_type":"tack","tack_mode":"count","size":{"l":"5 mm","n":4}}));
        s.execute("weld.create", &p).unwrap();
        let tail = |s: &Session| s.doc.welds[0].symbol.as_ref().and_then(|sym| sym.tail.clone()).unwrap_or_default();
        assert!(tail(&s).contains("tack 4\u{d7}5"), "ISO tail: {}", tail(&s));

        s.execute("weld.standard", &json!({"standard":"jis_z_3021_2016"})).unwrap();
        assert!(tail(&s).contains("tack 5(4)"), "JIS tail: {}", tail(&s));

        s.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"})).unwrap();
        assert!(tail(&s).contains("tack 4\u{d7}5") && !tail(&s).contains("5(4)"), "AWS tail must not keep JIS text: {}", tail(&s));
        assert_eq!(s.doc.welds[0].symbol, s.doc.welds[0].settings.symbol().ok());
    }
    /// W42: switching standards (`ISO → JIS → GOST`) while an exploded view is active refreshes
    /// assembled weld notices so a cut-row intermittent fillet is still reported under GOST,
    /// without disturbing the exploded view's display placements or showing beads there.
    #[test]
    fn weld_standard_exploded_view_refreshes_assembled_notices_without_disturbing_display() {
        let mut s = Session::default();
        for (name, size, corner) in [("Plate", [200, 60, 8], [-100, -30, -8]), ("Stem", [40, 8, 40], [-20, -4, 0])] {
            s.execute("component.create", &json!({"name":name,"activate":true})).unwrap();
            let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new"});
            s.execute("solid.box", &p).unwrap();
            s.execute("component.activate", &json!({"component":0})).unwrap();
        }
        let world = s.world_state().unwrap();
        let stem = world.bodies.iter().find(|b| b.body.exact_bounds().unwrap().max.z > 30.0).unwrap();
        let (edge, _) = stem.body.nearest_edge([0.0, -4.0, 0.0].into(), 1e-6).unwrap().unwrap();
        let picks = json!({"line":[{"body":stem.name,"index":edge,"edge":[0,-4,0]}]});
        // 40 mm joint with 15 mm lengths at 50 mm pitch: only 1 length fits on the assembled joint
        let id = s
            .execute(
                "weld.create",
                &json!({"weld_type":"fillet","size":{"z":"5 mm"},"spans":{"count":3,"length_mm":15,"pitch_mm":50},"details":{"joint_standard":"5264-80","weld_code":"Т1"},"picks":picks}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let lifted = s.doc.occurrences.last().unwrap().id;
        s.execute("explode.create", &json!({"name":"Apart","moves":[{"occurrence":lifted,"translate":[0,0,50]}]})).unwrap();
        s.execute("explode.show", &json!({"view":"Apart"})).unwrap();
        assert!(s.shown_apart() && s.weld_beads().is_empty(), "exploded view hides beads");
        let exploded_moves = s.pending_moves.clone();

        let jis = s.execute("weld.standard", &json!({"standard":"jis_z_3021_2016"})).unwrap();
        assert!(jis.get("notes").is_none(), "JIS draws the cut row cleanly: {jis}");
        let gost = s.execute("weld.standard", &json!({"standard":"gost_2_312_72"})).unwrap();
        let notes: Vec<&str> = gost["notes"].as_array().unwrap().iter().filter_map(serde_json::Value::as_str).collect();
        assert_eq!(notes.len(), 1, "assembled cut-row notice still fires in exploded view: {gost}");
        assert!(notes[0].contains("W1") && notes[0].contains("no form"), "{notes:?}");
        let _ = s.refresh_assembled_weld_beads(s.world_state().unwrap());
        assert!(s.shown_apart() && s.weld_beads().is_empty(), "exploded view still hides beads");
        assert_eq!(s.pending_moves, exploded_moves, "exploded display placements untouched");
        assert_eq!(s.weld_symbol_text(id), None);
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
        // (a weld must be placed, and placed on the model it must build: each on a T joint of its own)
        let ids: Vec<u64> = (0..3)
            .map(|n| {
                let p = crate::tests::tee_weld(&mut s, n, json!({}));
                s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap()
            })
            .collect();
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

    /// w868: weld.edit with `fit` gives a weld drawn at half of the throat asked that half, a 4 to a 2, and leaves one
    /// drawn as asked; one undo step, and done again it changes nothing.
    #[test]
    fn weld_edit_takes_over_the_sizes_that_fit_w868() {
        use solidcraft_doc::weld_build::WeldNotice;
        let mut s = Session::default();
        let ids = [0, 1].map(|n| {
            let p = crate::tests::tee_weld(&mut s, n, json!({"size": {"a": 4}}));
            s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap()
        });
        let world = s.world_state().unwrap();
        s.with_weld_beads(world.clone());
        s.keep_weld_beads(ids[0], &world, Vec::new(), vec![WeldNotice::SizeReduced { share: 0.5 }].into());
        let throats = |s: &Session| s.doc.welds.iter().map(|w| w.settings.size["a"]).collect::<Vec<_>>();
        let undo = s.undo.len();
        s.execute("weld.edit", &json!({"ids": ids, "fit": true})).unwrap();
        assert_eq!((throats(&s), s.undo.len()), (vec![2.0, 4.0], undo + 1));
        s.execute("weld.edit", &json!({"ids": ids, "fit": true})).unwrap();
        assert_eq!((throats(&s), s.undo.len()), (vec![2.0, 4.0], undo + 1), "nothing left to take over");
    }
    /// H66: a density in kg/m³ by number or expression, taken off again, for several welds; none that is no density.
    #[test]
    fn weld_edit_sets_the_density_h66() {
        let mut s = Session::default();
        let ids: Vec<u64> = (0..2)
            .map(|n| {
                let p = crate::tests::tee_weld(&mut s, n, json!({}));
                s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap()
            })
            .collect();
        let own = |s: &Session| s.doc.welds.iter().map(|w| w.settings.density).collect::<Vec<_>>();
        s.execute("weld.edit", &json!({"ids": ids, "set": {"density": "7800 + 50"}})).unwrap();
        assert_eq!(own(&s), [Some(7850.0); 2]);
        for wrong in [json!(0), json!("steel"), json!({"a": 1})] {
            assert!(s.execute("weld.edit", &json!({"ids": ids, "set": {"density": wrong}})).is_err(), "{wrong}");
        }
        s.execute("weld.edit", &json!({"ids": [ids[0]], "set": {"density": null}})).unwrap();
        s.execute("weld.edit", &json!({"ids": [ids[1]], "clear": ["density"]})).unwrap();
        assert_eq!(own(&s), [None; 2]);
    }
    /// H9 (W65): a throat of 4 and a leg of 6 both to a throat of 5, in one step; a size one of them has not, lengths one of
    /// them is not laid in and a finish taken off change neither; of the lengths only the one given changes.
    #[test]
    fn weld_edit_sets_the_sizes_and_lengths_of_several_welds_h9() {
        let mut s = Session::default();
        let mut create = |n: u32, extra: serde_json::Value| {
            let p = crate::tests::tee_weld(&mut s, n, extra);
            s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap()
        };
        let ids = [create(0, json!({"size": {"a": 4}})), create(1, json!({"size": {"z": 6}}))];
        let spans = json!({"count": 2, "length_mm": 5, "pitch_mm": 15});
        let laid = create(2, json!({"spans": spans}));
        let undo = s.undo.len();
        s.execute("weld.edit", &json!({"ids": ids, "set": {"size": {"a": "5 mm"}, "face": "concave"}})).unwrap();
        assert_eq!(s.undo.len(), undo + 1);
        for w in s.doc.welds.iter().filter(|w| ids.contains(&w.id)) {
            let size: Vec<_> = w.settings.size.iter().map(|(letter, mm)| (letter.as_str(), *mm)).collect();
            assert_eq!((&size[..], w.settings.size_by_leg, w.settings.face.as_str()), (&[("a", 5.0)][..], false, "concave"));
            assert_eq!(w.symbol, w.settings.symbol().ok(), "a built symbol follows the size");
        }
        let before = s.doc.welds.clone();
        for wrong in [
            json!({"size": {"s": 3}}),
            json!({"size": {"a": 3, "z": 4}}),
            json!({"size": {}}),
            json!({"spans": {"length_mm": 6}}),
            json!({"face": null}),
        ] {
            assert!(s.execute("weld.edit", &json!({"ids": ids, "set": wrong})).is_err(), "{wrong}");
        }
        assert!(s.execute("weld.edit", &json!({"ids": ids, "clear": ["size"]})).is_err());
        assert_eq!(s.doc.welds, before, "nothing changed");
        s.execute("weld.edit", &json!({"ids": [laid], "set": {"spans": {"length_mm": 6}}})).unwrap();
        let own = |s: &Session| s.doc.welds.iter().find(|w| w.id == laid).unwrap().settings.spans.clone();
        assert_eq!(own(&s).map(|spans| (spans.count, spans.length_mm, spans.pitch_mm)), Some((2, 6.0, 15.0)));
        s.execute("weld.edit", &json!({"ids": [laid], "set": {"spans": null}})).unwrap();
        assert_eq!(own(&s), None);
    }
    /// W65 (#24180): weld.edit sets and clears the manufacturing data of several welds in one undo
    /// step; a refused value leaves every weld as it was; a symbol built from the settings follows
    /// them, one a weld was given stays.
    #[test]
    fn weld_edit_sets_the_data_of_several_welds_at_once() {
        let mut s = Session::default();
        let schema = serde_json::to_value(output_schema_for::<WeldEdited>()).unwrap();
        assert_keys(input_schema_for::<WeldEditParams>(), &["clear", "fit", "ids", "set"]);
        let mut create = |n: u32, extra: serde_json::Value| {
            let p = crate::tests::tee_weld(&mut s, n, extra);
            s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap()
        };
        let mut ids: Vec<u64> = (0..2).map(|n| create(n, json!({"wps":"WPS-1"}))).collect();
        let other = create(2, json!({}));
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
            // 9 entries, past the schema's 8 (part 35): one field twice
            json!({"ids": ids, "clear":["wps","process","position","quality","filler","tail_text","ndt","treatment","wps"]}),
        ] {
            assert!(s.execute("weld.edit", &wrong).is_err(), "{wrong}");
        }
        assert!(s.doc.welds.iter().all(|w| w.settings.process.is_none() && w.settings.quality.is_none()), "nothing changed");
        let twice = s.execute("weld.edit", &json!({"ids": [ids[0]], "clear":["wps","wps"]})).unwrap_err().to_string();
        assert!(twice.contains("cleared twice"), "{twice}");
        // a null removes a field; setting what a weld has changes nothing
        s.execute("weld.edit", &json!({"ids": [ids[0]], "set": {"wps": null}})).unwrap();
        assert_eq!(s.doc.welds.iter().find(|w| w.id == ids[0]).unwrap().settings.wps, None);
        let undo = s.undo.len();
        s.execute("weld.edit", &json!({"ids": [ids[0]], "clear": ["wps"]})).unwrap();
        assert_eq!(s.undo.len(), undo, "no change, no undo step");
    }
    /// W39 by weld.edit (#24180 W38): the treatment is set as a whole, stays when another field is
    /// edited, is refused when it says nothing, and is cleared.
    #[test]
    fn weld_edit_sets_and_clears_the_treatment() {
        let mut s = Session::default();
        let p = crate::tests::tee_weld(&mut s, 0, json!({}));
        let id = s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap();
        s.execute("weld.edit", &json!({"ids": [id], "set": {"treatment": {"preheat": "min 100 °C", "low_hydrogen": true}}})).unwrap();
        s.execute("weld.edit", &json!({"ids": [id], "set": {"process": "135"}})).unwrap();
        let set = solidcraft_doc::weld::WeldTreatment { preheat: Some("min 100 °C".into()), pwht: None, low_hydrogen: true };
        assert_eq!(s.doc.welds[0].settings.treatment, Some(set.clone()));
        for wrong in [json!({}), json!({"preheat": " "}), json!({"soak": "1 h"}), json!("min 100 °C")] {
            assert!(s.execute("weld.edit", &json!({"ids": [id], "set": {"treatment": wrong}})).is_err(), "{wrong}");
        }
        assert_eq!(s.doc.welds[0].settings.treatment, Some(set));
        s.execute("weld.edit", &json!({"ids": [id], "clear": ["treatment"]})).unwrap();
        assert_eq!(s.doc.welds[0].settings.treatment, None);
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
    /// W66: the next and previous weld go round the design's welds in its order, from the weld
    /// named or, with none named, from the ends; a design with no weld and a weld that is not
    /// there are refused, and nothing in the design changes.
    #[test]
    fn weld_next_and_previous_go_round_the_designs_welds() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        assert_keys(input_schema_for::<WeldStepParams>(), &["id"]);
        let schema = serde_json::to_value(output_schema_for::<WeldStepped>()).unwrap();
        assert!(s.execute("weld.next", &json!({})).is_err(), "no weld to go to");
        for n in 0..3 {
            let weld = crate::tests::tee_weld(&mut s, n, json!({}));
            s.execute("weld.create", &weld).unwrap();
        }
        let ids: Vec<u64> = s.doc.welds.iter().map(|w| w.id).collect();
        let (doc, undo) = (s.doc.clone(), s.undo.len());
        // three welds in a ring, W1 to W3: from none, the ends; from W3 on, W1; from W1 back, W3
        for (from, next, previous) in [(None, 1, 3), (Some(0), 2, 3), (Some(1), 3, 1), (Some(2), 1, 2)] {
            let from = from.map(|i: usize| ids[i]);
            for (command, place) in [("weld.next", next), ("weld.previous", previous)] {
                let r = s.execute(command, &json!({ "id": from })).unwrap();
                assert_eq!(r, json!({"id": ids[place - 1], "number": format!("W{place}"), "place": place, "count": 3}), "{command} from {from:?}");
                assert!(conforms(&schema, &schema, &r), "{r}");
            }
        }
        assert!(s.execute("weld.next", &json!({"id": 999_999})).is_err());
        assert_eq!((&s.doc, s.undo.len()), (&doc, undo), "nothing in the design changes");
        // W898: a weld with a label is told with it, beside its number
        s.execute("weld.rename", &json!({"id": ids[1], "name": "Rib"})).unwrap();
        let r = s.execute("weld.next", &json!({"id": ids[0]})).unwrap();
        assert_eq!(r, json!({"id": ids[1], "number": "W2", "label": "Rib", "place": 2, "count": 3}));
        assert!(conforms(&schema, &schema, &r), "{r}");
    }
    /// T355: a fillet's leg up to a plate's edge is measured once, as a number; nothing is saved,
    /// and a pick that tells no one leg is refused in words.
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
        // a point off both faces: the leg on the nearer one, 46 off the web (W136); as near to both, none
        let reply = s.execute("weld.size_up_to", &json!({"weld":weld,"size":"z","target":{"point":[50,0,50]}})).unwrap();
        assert!(reply["value_mm"].as_f64().is_some_and(|v| (v - 46.0).abs() < 1e-9), "{reply}");
        // a concave face 2 deep: the throat of legs of 8, 2 less
        let mut concave = weld.clone();
        (concave["face"], concave["size"]) = (json!("concave"), json!({"a":"","h":"2 mm"}));
        let reply = s.execute("weld.size_up_to", &json!({"weld":concave,"size":"a","target":{"point":[12,0,8]}})).unwrap();
        assert!(reply["value_mm"].as_f64().is_some_and(|v| (v - (8.0 / 2f64.sqrt() - 2.0)).abs() < 1e-9), "{reply}");
        // the other side's own weld (W477), its size half typed: the plate ends 26 behind the web, 8 in front
        let mut own = weld.clone();
        (own["both_sides"], own["other_side"]) = (json!(true), json!({"weld_type":"fillet","size":{"z":"5 +"}}));
        for (other_side, x, leg) in [(true, -30, 26.0), (false, 12, 8.0)] {
            let asked = json!({"weld":own,"size":"z","target":{"point":[x,0,8]},"other_side":other_side});
            let reply = s.execute("weld.size_up_to", &asked).unwrap();
            assert!(reply["value_mm"].as_f64().is_some_and(|v| (v - leg).abs() < 1e-9), "{reply}");
        }
        // asked for where the weld has none
        assert!(s.execute("weld.size_up_to", &json!({"weld":weld,"size":"z","target":{"point":[-30,0,8]},"other_side":true})).is_err());
        // the joint picked as the web's foot edge, the plate it stands on named by no pick: the leg up
        // the web to its top, 32 over the plate
        let foot = {
            let state = s.model.state();
            let edges = state.body("Web").unwrap().body.edge_faces_and_points();
            edges.iter().position(|(_, pts)| pts.len() > 1 && pts.iter().all(|q| (q.x - 4.0).abs() < 1e-9 && (q.z - 8.0).abs() < 1e-9)).unwrap()
        };
        let by_edge = json!({"weld_type":"fillet","picks":{"line":[{"edge":[4,0,8],"body":"Web","index":foot}]}});
        let reply = s.execute("weld.size_up_to", &json!({"weld":by_edge,"size":"z","target":{"point":[4,20,40]}})).unwrap();
        assert!(reply["value_mm"].as_f64().is_some_and(|v| (v - 32.0).abs() < 1e-9), "{reply}");
        let refused = s.execute("weld.size_up_to", &json!({"weld":weld,"size":"z","target":{"point":[24,0,28]}}));
        assert!(matches!(&refused, Err(crate::EngineError::BadParams { .. })), "{refused:?}");
        assert!(refused.is_err_and(|e| e.to_string().contains("tells no one leg")));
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
        let mut reply = status(&mut s);
        // W40: both its parts were picked
        let members = reply["welds"][0].as_object_mut().and_then(|weld| weld.remove("members"));
        assert_eq!(members, Some(json!([{"part":"Web","found":false},{"part":"Base","found":false}])), "{reply}");
        assert_eq!(reply["welds"], json!([{"id":id,"number":"W1","status":"built","grade":"ok"}]), "{reply}");
        let web_feature = s.doc.features[1].id;
        s.execute("timeline.suppress", &json!({"feature":web_feature,"suppressed":true})).unwrap();
        let reply = status(&mut s);
        let entry = &reply["welds"][0];
        assert_eq!(entry["status"], "suppressed", "{reply}");
        assert!(entry.get("grade").is_none(), "{reply}");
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
    /// WW3 (18 Dec): a spot with no sheet under it (here a sheet 20 mm under the top one, past the
    /// 10 mm the spot's line looks) is drawn as its mark and joins nothing, so weld.status says
    /// failed, in the notice's words; on sheets lying on each other it is built.
    #[test]
    fn weld_status_says_a_spot_joining_nothing_failed() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        for (name, x, z, t) in [("Bottom", -30, -1.5, 1.5), ("Top", -30, 0.0, 1.0), ("Far", 50, -21.5, 1.5), ("Lone", 50, 0.0, 1.0)] {
            s.execute("solid.box", &json!({"length":60,"width":40,"height":t,"corner":[x,-20,z],"operation":"new","body_name":name})).unwrap();
        }
        let state = s.model.state();
        let spot = |s: &mut Session, name: &str, x: f64| {
            let body = &state.body(name).unwrap().body;
            let hit = body.face_hits_by_ray([x, 0.0, 50.0], [0.0, 0.0, -1.0]).unwrap()[0];
            let created = s
                .execute(
                    "weld.create",
                    &json!({"weld_type":"spot","size":{"d":5},"picks":{"point":[{"face":hit.point,"body":name,"index":hit.face}]}}),
                )
                .unwrap();
            s.execute("weld.status", &json!({"id":created["id"]})).unwrap()["welds"][0].clone()
        };
        let joined = spot(&mut s, "Top", 0.0);
        assert_eq!(joined["status"], "built", "{joined}");
        // W40: picked on the top sheet alone, it found the one under it
        assert_eq!(joined["members"], json!([{"part":"Top","found":false},{"part":"Bottom","found":true}]), "{joined}");
        let alone = spot(&mut s, "Lone", 80.0);
        assert_eq!((&alone["status"], &alone["grade"]), (&json!("failed"), &json!("fault")), "{alone}");
        assert!(alone["why"].as_str().is_some_and(|why| why.contains("joins nothing")), "{alone}");
        assert!(alone.get("members").is_none(), "{alone}");
    }
    /// W15: a projection weld's long and ring projections, the sizes left out those of ISO 8167:2021 for d (Table 3:
    /// 4 wide, 8 to 12.8 long; Table 2: 4 out, 2 in), none where it lists none; and in the symbol's tail, a long one
    /// with no diameter before its sign.
    #[test]
    fn weld_create_takes_long_and_ring_projections_w15() {
        use solidcraft_doc::weld_projected::ProjectionForm::{Long, Ring};
        use solidcraft_feature_weld::symbol_drawing::Size;
        let s = Session::default();
        let read = |projection: serde_json::Value, d: f64| {
            crate::cmd::weld::settings_of(&s, &json!({"weld_type":"spot","process":"23","size":{"d":d},"projection":projection}))
        };
        for (given, d, form, tail, size) in [
            (json!({"shape":"long"}), 4.0, Some(Long { length: 8.0, angle: 0.0 }), Some("23/projection EP 4\u{d7}8"), None),
            (
                json!({"shape":"long","length":"1 cm","angle":30}),
                4.0,
                Some(Long { length: 10.0, angle: 30.0 }),
                Some("23/projection EP 4\u{d7}10"),
                None,
            ),
            (json!({"shape":"ring"}), 4.0, Some(Ring { inner: 2.0 }), Some("23/projection RP 4, inner 2"), Some(Size::Nominal(4.0))),
            (json!({"shape":"round"}), 4.0, None, Some("23"), Some(Size::Nominal(4.0))),
        ] {
            let settings = read(given.clone(), d).unwrap();
            assert_eq!(settings.projection, form, "{given}");
            let symbol = settings.symbol().unwrap();
            assert_eq!((symbol.tail.as_deref(), symbol.arrow_side.unwrap().size), (tail, size), "{given}");
        }
        for wrong in [json!({"shape":"long"}), json!({"shape":"ring"}), json!({"shape":"ring","length":8}), json!({"shape":"oval"})] {
            assert!(read(wrong.clone(), 7.0).is_err(), "{wrong}");
        }
        let resistance = crate::cmd::weld::settings_of(&s, &json!({"weld_type":"spot","size":{"d":4},"projection":{"shape":"ring"}})).unwrap();
        assert!(crate::cmd::weld::not_built(&resistance).is_some_and(|why| why.contains("process 23")));
    }
    /// W83: a built weld's notices reach weld.status in the builder's words: a spot on two sheets
    /// 0.15 mm apart (past 0.2 it is refused) builds and says the sheet before the lower one ends 0.15 mm short of it.
    #[test]
    fn weld_status_tells_a_built_welds_notices() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        s.execute("solid.box", &json!({"length":40,"width":40,"height":1.5,"corner":[-20,-20,0],"operation":"new","body_name":"Lower"})).unwrap();
        s.execute("solid.box", &json!({"length":40,"width":40,"height":1,"corner":[-20,-20,1.65],"operation":"new","body_name":"Upper"})).unwrap();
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
        let (upper_top, lower_top) = (top_at("Upper", 2.65), top_at("Lower", 1.5));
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
        assert!(notices.iter().any(|n| n.as_str().is_some_and(|t| t.contains("0.15 mm") && t.contains("off the sheet before it"))), "{reply}");
        assert_eq!(entry["grade"], "notice", "{reply}");
        assert_eq!(s.execute("weld.status", &json!({"id":id})).unwrap()["welds"][0]["notices"].as_array().map(Vec::len), Some(notices.len()));
    }
    /// #24180 W60: a fillet with legs of 4 along a web 400 long (its bead x from 4 to 8, z from 8
    /// to 12) runs into a rib standing on the base at x from 7.65, y from -2 to 2: they share
    /// 0.35² / 2 × 4 = 0.245 mm³ around x 7.825, y 0, z 8.175. That is under a hundredth of the
    /// 4 mm of bead beside the rib (4² / 2 × 4 = 32 mm³), so it is not cut out of the bead, and the
    /// note names the rib. The rib moved clear, or only touching the bead's toe, nothing is told;
    /// moved back, the note is back. At x from 6 they share 8 mm³, a quarter of that stretch: the
    /// bead stops at the rib, and nothing is told. Suppressed, the note is gone.
    #[test]
    fn weld_status_names_a_part_the_bead_runs_into() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        s.execute("solid.box", &json!({"length":60,"width":400,"height":8,"corner":[-30,-200,0],"operation":"new","body_name":"Base"})).unwrap();
        s.execute("solid.box", &json!({"length":8,"width":400,"height":32,"corner":[-4,-200,8],"operation":"new","body_name":"Web"})).unwrap();
        s.execute("solid.box", &json!({"length":4,"width":4,"height":6,"corner":[7.65,-2,8],"operation":"new","body_name":"Rib"})).unwrap();
        let rib = s.doc.features.last().unwrap().id;
        let state = s.model.state();
        let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
        let side = web.face_hits_by_ray([20.0, 15.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
        let top = base.face_hits_by_ray([20.0, 15.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
        let weld = json!({"weld_type":"fillet","size":{"z":4},"face":"flat","picks":{"line":[
            {"face":side.point,"body":"Web","index":side.face},
            {"face":top.point,"body":"Base","index":top.face}
        ]}});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldStatuses>()).unwrap();
        let notes = |s: &mut Session| {
            let reply = s.execute("weld.status", &json!({"id":id})).unwrap();
            assert!(conforms(&schema, &schema, &reply), "{reply}");
            assert_eq!(reply["welds"][0]["status"], "built", "{reply}");
            reply["welds"][0].get("notes").and_then(serde_json::Value::as_array).cloned().unwrap_or_default()
        };
        let clashes = |s: &mut Session| {
            let notes = notes(s);
            let [note] = notes.as_slice() else { panic!("{notes:?}") };
            assert_eq!((&note["code"], &note["words"]["part"]), (&json!("clash"), &json!("Rib")), "{note}");
            let near = |key: &str, want: f64| note["values"][key].as_f64().is_some_and(|v| (v - want).abs() < 1e-3);
            assert!(near("volume", 0.245) && near("x", 7.825) && near("y", 0.0) && near("z", 8.175), "{note}");
        };
        clashes(&mut s);
        // clear of the bead, then with its foot's edge on the bead's toe,
        // and well into the bead, which is cut there
        for corner in [[20, -2, 8], [8, -2, 8], [6, -2, 8]] {
            s.execute("timeline.edit", &json!({"feature":rib,"set":{"corner":corner}})).unwrap();
            assert!(notes(&mut s).is_empty(), "the rib at {corner:?}");
        }
        s.execute("timeline.edit", &json!({"feature":rib,"set":{"corner":[7.65,-2,8]}})).unwrap();
        clashes(&mut s);
        s.execute("timeline.suppress", &json!({"feature":rib,"suppressed":true})).unwrap();
        assert!(notes(&mut s).is_empty(), "the rib suppressed");
    }
    /// #24180 W60: a weldment moved as one onto a standing part is built again there, so its bead's
    /// clash is told: carried along, it would keep what was told where it stood.
    #[test]
    fn a_weldment_moved_onto_a_part_tells_the_clash_there() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        s.execute("solid.box", &json!({"length":60,"width":400,"height":8,"corner":[-30,-200,0],"operation":"new","body_name":"Base"})).unwrap();
        s.execute("solid.box", &json!({"length":8,"width":400,"height":32,"corner":[-4,-200,8],"operation":"new","body_name":"Web"})).unwrap();
        // where the bead of the parts moved 100 along x runs, and far from it before
        s.execute("solid.box", &json!({"length":4,"width":4,"height":6,"corner":[107.65,-2,8],"operation":"new","body_name":"Rib"})).unwrap();
        let state = s.model.state();
        let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
        let side = web.face_hits_by_ray([20.0, 15.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
        let top = base.face_hits_by_ray([20.0, 15.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
        let weld = json!({"weld_type":"fillet","size":{"z":4},"face":"flat","picks":{"line":[
            {"face":side.point,"body":"Web","index":side.face},
            {"face":top.point,"body":"Base","index":top.face}
        ]}});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        s.tie_welds_to_model();
        assert!(!s.weld_notices(id).unwrap().iter().any(|n| matches!(n, solidcraft_doc::weld_build::WeldNotice::Clash { .. })));
        s.execute("solid.move", &json!({"bodies":["Base","Web"],"translate":[100,0,0]})).unwrap();
        s.tie_welds_to_model();
        let told = s.weld_notices(id).unwrap();
        let at = told.iter().find_map(|n| match n {
            solidcraft_doc::weld_build::WeldNotice::Clash { part, at, .. } if part == "Rib" => Some(*at),
            _ => None,
        });
        assert!(at.is_some_and(|[x, y, z]| (x - 107.825).abs() < 1e-3 && y.abs() < 1e-3 && (z - 8.175).abs() < 1e-3), "{told:?}");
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
        assert!(s.weld_notices(id).is_some_and(|n| n.iter().any(|n| n.told().is_some())), "the panel's read");
    }
    /// pg-merge 11 (item 7, notices from the CLI): weld.create tells what the Weld panel tells of
    /// the weld it builds: 10 mm legs on 8 mm plates are longer than the thinner part is thick
    /// (AWS D1.1:2025 Table 7.7 note b), built as asked and said so.
    #[test]
    fn weld_create_gives_the_notes_the_panel_shows() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        s.execute("solid.box", &json!({"length":60,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
        s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"})).unwrap();
        let state = s.model.state();
        let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
        let side = web.face_hits_by_ray([20.0, 15.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
        let top = base.face_hits_by_ray([20.0, 15.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
        let weld = json!({"weld_type":"fillet","size":{"z":10},"face":"flat","picks":{"line":[
            {"face":side.point,"body":"Web","index":side.face},
            {"face":top.point,"body":"Base","index":top.face}
        ]}});
        let reply = s.execute("weld.create", &weld).unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldCreated>()).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        let notes = reply["notes"].as_array().unwrap_or_else(|| panic!("{reply}"));
        assert!(notes.iter().filter_map(serde_json::Value::as_str).any(|n| n.contains("longer than the thinner part")), "{reply}");
    }
    /// #24180 W59: a fillet with legs of 4 on Web's right side (x = 4) and the base, copied
    /// mirrored about x = 20 onto Web 2 (x from 36 to 44) and moved 50 along x onto Web 3 (x from
    /// 46 to 54): each copy is the next number, finds its faces on its own web and the base, builds
    /// a bead of the same volume (8 × 40 = 320) and undoes in one step. A copy onto a part its
    /// point misses, in place on its own parts, or with both an offset and a mirror is refused,
    /// and nothing is saved.
    #[test]
    fn weld_copy_mirrors_or_moves_a_weld_onto_other_parts() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        s.execute("solid.box", &json!({"length":100,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
        for (name, x) in [("Web", -4), ("Web 2", 36), ("Web 3", 46)] {
            s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[x,-20,8],"operation":"new","body_name":name})).unwrap();
        }
        let state = s.model.state();
        let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
        let side = web.face_hits_by_ray([20.0, 5.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
        let top = base.face_hits_by_ray([6.0, 5.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
        let weld = json!({"weld_type":"fillet","size":{"z":4},"face":"flat","picks":{"line":[
            {"face":side.point,"body":"Web","index":side.face},
            {"face":top.point,"body":"Base","index":top.face}
        ]}});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldCopied>()).unwrap();
        let mirrored = s.execute("weld.copy", &json!({"id":id,"parts":{"Web":"Web 2"},"mirror":{"point":[20,0,0],"normal":[1,0,0]}})).unwrap();
        assert!(conforms(&schema, &schema, &mirrored), "{mirrored}");
        assert_eq!(mirrored["number"], "W2", "{mirrored}");
        let moved = s.execute("weld.copy", &json!({"id":id,"parts":{"Web":"Web 3"},"offset":[50,0,0]})).unwrap();
        assert_eq!(moved["number"], "W3", "{moved}");
        let reply = s.execute("weld.status", &json!({})).unwrap();
        let built: Vec<&str> = reply["welds"].as_array().unwrap().iter().filter_map(|w| w["status"].as_str()).collect();
        assert_eq!(built, ["built", "built", "built"], "{reply}");
        // beads are for display only (#29046): read from the drawn beads, not the model
        let beads = s.weld_beads();
        for bead in ["W1 fillet 1", "W2 fillet 1", "W3 fillet 1"] {
            let volume = beads.iter().find(|b| b.name == bead).unwrap_or_else(|| panic!("{bead}")).body.volume_at(1e-9).unwrap();
            assert!((volume - 320.0).abs() < 1e-6, "{bead}: {volume}");
        }
        let copied = |n: usize| s.doc.welds[n].settings.picks["line"].iter().map(|p| p.body.clone().unwrap_or_default()).collect::<Vec<_>>();
        assert_eq!(copied(1), ["Web 2", "Base"]);
        assert_eq!(copied(2), ["Web 3", "Base"]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.welds.len(), 2, "one undo step");

        let before = s.doc.clone();
        let missed = s.execute("weld.copy", &json!({"id":id,"parts":{"Web":"Web 2"},"offset":[0,0,100]}));
        assert!(missed.as_ref().is_err_and(|e| e.to_string().contains("lands on no face")), "{missed:?}");
        let twice = s.execute("weld.copy", &json!({"id":id}));
        assert!(twice.as_ref().is_err_and(|e| e.to_string().contains("twice")), "{twice:?}");
        let both = s.execute("weld.copy", &json!({"id":id,"offset":[1,0,0],"mirror":{"point":[0,0,0],"normal":[1,0,0]}}));
        assert!(both.is_err(), "{both:?}");
        // a zero offset, or a part map naming the same parts, leaves every pick where it is
        for in_place in [json!({"id":id,"offset":[0,0,0]}), json!({"id":id,"parts":{"Web":"Web"}})] {
            let got = s.execute("weld.copy", &in_place);
            assert!(got.as_ref().is_err_and(|e| e.to_string().contains("twice")), "{in_place}: {got:?}");
        }
        let flat = s.execute("weld.copy", &json!({"id":id,"parts":{"Web":"Web 2"},"mirror":{"point":[20,0,0],"normal":[0,0,0]}}));
        assert!(flat.as_ref().is_err_and(|e| e.to_string().contains("no length")), "{flat:?}");
        assert_eq!(s.doc, before, "nothing saved");
        // a part hung 6 mm over the base: the picks land on both, but no bead of 4 bridges the gap, so
        // the copy is refused, as weld.create refuses a weld that does not build, and nothing is saved
        s.execute("solid.box", &json!({"length":8,"width":40,"height":26,"corner":[56,-20,14],"operation":"new","body_name":"Hung"})).unwrap();
        let before = s.doc.clone();
        let hung = s.execute("weld.copy", &json!({"id":id,"parts":{"Web":"Hung"},"offset":[60,0,0]}));
        assert!(hung.as_ref().is_err_and(|e| !e.to_string().contains("lands on no")), "the builder refuses it: {hung:?}");
        assert_eq!(s.doc, before, "nothing saved");

        // review on #32707: the copy starts from where the weld is now. Web made 10 long, its side
        // face moves from x = 4 to x = 6; mirrored about x = 26 it lands on Web 3's face at x = 46 (W2
        // welds Web 2's at x = 36)
        // picks made in the panel carry their names; these, made without, are named on the parts as
        // they are (a pick with no name is found again only where it was picked, #27177)
        let named = {
            let state = s.world_state().unwrap();
            let parts: Vec<_> = state.bodies.iter().collect();
            solidcraft_doc::weld_follow::follow_picks(&s.doc.welds[0].settings, &parts).unwrap()
        };
        s.doc_mut().welds[0].settings = named;
        let web_box = s.doc.features[1].id;
        s.execute("timeline.edit", &json!({"feature": web_box.to_string(), "set": {"length": 10}})).unwrap();
        let after = s.execute("weld.copy", &json!({"id":id,"parts":{"Web":"Web 3"},"mirror":{"point":[26,0,0],"normal":[1,0,0]}})).unwrap();
        let reply = s.execute("weld.status", &json!({})).unwrap();
        let built: Vec<&str> = reply["welds"].as_array().unwrap().iter().filter_map(|w| w["status"].as_str()).collect();
        assert_eq!(built, ["built", "built", "built"], "{reply}");
        let copy = s.doc.welds.iter().find(|w| Some(w.id) == after["id"].as_u64()).unwrap();
        let on_web = copy.settings.picks["line"].iter().find(|p| p.body.as_deref() == Some("Web 3")).unwrap();
        assert!(on_web.face.is_some_and(|q| (q[0] - 46.0).abs() < 1e-6), "{on_web:?}");
        assert!(s.doc.welds[0].settings.picks["line"][0].face.is_some_and(|q| (q[0] - 4.0).abs() < 1e-6), "the source weld is not written");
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
        // in words once, with the place: the toe 4 out from the web, over the hole's middle (W586)
        let texts: Vec<&str> = entry["notices"].as_array().into_iter().flatten().filter_map(|n| n.as_str()).collect();
        let about: Vec<&&str> = texts.iter().filter(|t| t.contains("hole")).collect();
        assert!(matches!(about[..], [text] if text.contains("x 8.0 mm, y 9.0 mm, z 8.0 mm")), "{reply}");
        // renamed, the base keeps its geometry and the note names it by its new name
        s.execute("body.rename", &json!({"body":"Base","name":"Plate"})).unwrap();
        let reply = s.execute("weld.status", &json!({"id":id})).unwrap();
        let notes = reply["welds"][0]["notes"].as_array().unwrap_or_else(|| panic!("{reply}"));
        assert!(notes.iter().any(|n| n["code"] == "hole_under_toe" && n["words"]["part"] == "Plate"), "{reply}");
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
    /// W32: a fillet along y on a tee's web, from the XZ plane (y 0) to a rib's face at y 5. The saved numbers are
    /// what they measured, its symbol says 5 long. The rib moved to y 10: the bead shown is 10 long; the rib deleted: it
    /// stays 10, not the 5 it was saved with, and its status says why. To a corner of the rib alone, from
    /// the start typed; from a plane alone, on to the path's end. A plane that is not there is refused.
    #[test]
    fn weld_create_runs_between_limits_that_it_follows_w32() {
        let mut s = Session::default();
        let mut weld = crate::tests::tee_weld(&mut s, 0, json!({"size":{"z":4},"face":"flat"}));
        s.execute("solid.box", &json!({"length":8,"width":3,"height":12,"corner":[4,5,8],"operation":"new","body_name":"Rib","name":"Rib"})).unwrap();
        let state = s.world_state().unwrap();
        let hits = state.body("Rib").unwrap().body.face_hits_by_ray([8.0, -30.0, 14.0], [0.0, 1.0, 0.0]).unwrap();
        let near = hits.iter().find(|h| (h.point[1] - 5.0).abs() < 1e-6).unwrap();
        weld["from"] = json!({"plane":"XZ"});
        weld["to"] = json!({"face":near.point,"body":"Rib","index":near.face});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let long = |s: &Session| {
            let shown = s.with_weld_beads(s.world_state().unwrap());
            let beads: Vec<_> = shown.bodies.iter().filter(|b| b.name.starts_with("W1 ")).map(|b| b.body.exact_bounds().unwrap()).collect();
            let low = beads.iter().map(|b| b.min.y).fold(f64::INFINITY, f64::min);
            assert!(low.abs() < 1e-3, "from the XZ plane: {low}");
            beads.iter().map(|b| b.max.y).fold(f64::NEG_INFINITY, f64::max)
        };
        assert!((long(&s) - 5.0).abs() < 1e-3);
        let record = &s.doc.welds[0];
        assert!(record.settings.extent.is_some_and(|[_, length]| (length - 5.0).abs() < 1e-6), "{:?}", record.settings.extent);
        let says = record.symbol.as_ref().and_then(|symbol| symbol.arrow_side.as_ref()).and_then(|side| side.length_mm);
        assert!(says.is_some_and(|length| (length - 5.0).abs() < 1e-6), "{says:?}");

        s.execute("timeline.edit", &json!({"feature":"Rib","set":{"corner":[4,10,8]}})).unwrap();
        assert!((long(&s) - 10.0).abs() < 1e-3, "it follows the rib");
        s.execute("timeline.delete", &json!({"feature":"Rib"})).unwrap();
        assert!((long(&s) - 10.0).abs() < 1e-3, "as last measured");
        let status = s.execute("weld.status", &json!({"id":id})).unwrap();
        assert_eq!(status["welds"][0]["status"], "built", "{status}");
        assert!(status["welds"][0]["notes"].as_array().unwrap().iter().any(|n| n["code"] == "limit_lost"), "{status}");

        weld["replace"] = json!(id);
        weld["size"] = json!({"z":5});
        s.execute("weld.create", &weld).unwrap();
        assert!((long(&s) - 10.0).abs() < 1e-3, "an edit that leaves the limit that is gone as it is");

        s.execute("solid.box", &json!({"length":8,"width":3,"height":12,"corner":[4,5,8],"operation":"new","body_name":"Post"})).unwrap();
        let mut again = |from: serde_json::Value, to: serde_json::Value| {
            (weld["replace"], weld["from"], weld["to"]) = (json!(id), from, to);
            s.execute("weld.create", &weld).map(|_| s.doc.welds[0].settings.extent.unwrap())
        };
        // the path is 40 long, y -20 to 20: y 0 is its middle, the corner at y 5 is 25 or 15 along it
        let [start, length] = again(json!(null), json!({"point":[4,5,8],"body":"Post","offset":1})).unwrap();
        assert!(start.abs() < 1e-6 && [24.0, 14.0].iter().any(|l| (length - l).abs() < 1e-6), "{start} {length}");
        let [start, length] = again(json!({"plane":"XZ"}), json!(null)).unwrap();
        assert!((start - 20.0).abs() < 1e-6 && (length - 20.0).abs() < 1e-6, "{start} {length}");
        assert!(again(json!({"plane":"Elsewhere"}), json!(null)).is_err());
        assert!(again(json!({"plane":"XY"}), json!(null)).is_err(), "it runs beside the path");
    }

    /// W32: 10 typed from the plane of a part standing apart, on a path 40 long, its middle at y 0. The part 15 on: 5
    /// are left to the path's end. The weld edited there and the part put back: 10 again, and 10 saved all along.
    #[test]
    fn a_length_typed_from_a_limit_is_back_when_there_is_room_w32() {
        let mut s = Session::default();
        let mut weld = crate::tests::tee_weld(&mut s, 0, json!({"size":{"z":4},"face":"flat","extent":["0 mm","10 mm"]}));
        let mark = json!({"length":8,"width":3,"height":12,"corner":[60,0,60],"operation":"new","body_name":"Mark","name":"Mark"});
        s.execute("solid.box", &mark).unwrap();
        let state = s.world_state().unwrap();
        let hits = state.body("Mark").unwrap().body.face_hits_by_ray([64.0, -30.0, 66.0], [0.0, 1.0, 0.0]).unwrap();
        let near = hits.iter().find(|h| h.point[1].abs() < 1e-6).unwrap();
        weld["from"] = json!({"face":near.point,"body":"Mark","index":near.face});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let lies = |s: &Session| {
            let shown = s.with_weld_beads(s.world_state().unwrap());
            let beads: Vec<_> = shown.bodies.iter().filter(|b| b.name.starts_with("W1 ")).map(|b| b.body.exact_bounds().unwrap()).collect();
            let low = beads.iter().map(|b| b.min.y).fold(f64::INFINITY, f64::min);
            [low, beads.iter().map(|b| b.max.y).fold(f64::NEG_INFINITY, f64::max)]
        };
        // (which end of the path it starts from is the joint's)
        let way = if lies(&s)[1] > 5.0 { 1.0 } else { -1.0 };
        let check = |s: &Session, from: f64, long: f64| {
            let (got, mut want) = (lies(s), [way * from, way * (from + long)]);
            want.sort_by(f64::total_cmp);
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3), "{got:?}, not {want:?}");
            let typed = s.doc.welds[0].settings.extent.unwrap()[1];
            assert!((typed - 10.0).abs() < 1e-9, "{typed} saved");
        };
        check(&s, 0.0, 10.0);
        s.execute("timeline.edit", &json!({"feature":"Mark","set":{"corner":[60,way * 15.0,60]}})).unwrap();
        check(&s, 15.0, 5.0);
        (weld["replace"], weld["size"], weld["from"]["face"]) = (json!(id), json!({"z":5}), json!([64.0, way * 15.0, 66.0]));
        s.execute("weld.create", &weld).unwrap();
        check(&s, 15.0, 5.0);
        s.execute("timeline.edit", &json!({"feature":"Mark","set":{"corner":[60,0,60]}})).unwrap();
        check(&s, 0.0, 10.0);
    }

    /// W61 (#24180): weld.like lays a new weld on other picks with an existing weld's settings;
    /// where that weld lies on its own joint (its picks, its From/To) is not taken.
    #[test]
    fn weld_like_takes_the_settings_and_not_the_place() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        assert_keys(input_schema_for::<WeldLikeParams>(), &["id", "path", "picks"]);
        let set = json!({"size":{"a":"4 mm"},"face":"flat","process":"141","wps":"WPS-1","extent":["5 mm","20 mm"]});
        let first = crate::tests::tee_weld(&mut s, 0, set);
        let id = s.execute("weld.create", &first).unwrap()["id"].as_u64().unwrap();
        let there = crate::tests::tee_weld(&mut s, 1, json!({}));
        let reply = s.execute("weld.like", &json!({"id":id,"picks":there["picks"]})).unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldCreated>()).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        assert_eq!((s.doc.welds.len(), reply["number"].as_str()), (2, Some("W2")), "{reply}");
        let (old, new) = (&s.doc.welds[0].settings, &s.doc.welds[1].settings);
        assert_eq!(new.size, [("a".to_owned(), 4.0)].into_iter().collect());
        assert_eq!((new.face.as_str(), new.process.as_deref(), new.wps.as_deref()), ("flat", Some("141"), Some("WPS-1")));
        assert_eq!((old.extent, new.extent), (Some([5.0, 20.0]), None));
        assert!(new.picks.values().flatten().all(|p| matches!(p.body.as_deref(), Some("Base1" | "Web1"))), "{:?}", new.picks);
        // no weld of that id, or no joint named: refused, nothing saved
        for wrong in [json!({"id":999_999,"picks":there["picks"]}), json!({"id":id})] {
            assert!(s.execute("weld.like", &wrong).is_err(), "{wrong}");
        }
        assert_eq!(s.doc.welds.len(), 2);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.welds.len(), 1, "one undo step");
    }
    /// W862: a weld takes a typed number or a label, a number or label another weld has is refused in words, and
    /// Renumber gives W1 to Wn; each one undo step, none where nothing changes.
    #[test]
    fn weld_rename_and_renumber() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let mut weld = |n: u32| {
            let p = crate::tests::tee_weld(&mut s, n, json!({}));
            s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap()
        };
        let (a, b) = (weld(0), weld(1));
        let names = |s: &Session| s.doc.welds.iter().map(|w| w.name()).collect::<Vec<_>>();
        let schema = serde_json::to_value(output_schema_for::<WeldRenamed>()).unwrap();
        let reply = s.execute("weld.rename", &json!({"id":a,"name":"W12"})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        assert_eq!(reply, json!({"id":a,"number":"W12"}));
        assert_eq!(names(&s), ["W12", "W2"]);
        let reply = s.execute("weld.rename", &json!({"id":b,"name":"Rib left"})).unwrap();
        assert_eq!(reply, json!({"id":b,"number":"W2","label":"Rib left"}));
        let status = s.execute("weld.status", &json!({"id":b})).unwrap();
        assert_eq!((&status["welds"][0]["number"], &status["welds"][0]["label"]), (&json!("W2"), &json!("Rib left")), "{status}");
        let (undo, before) = (s.undo.len(), s.doc.clone());
        s.execute("weld.rename", &json!({"id":b,"name":"Rib left"})).unwrap();
        for (name, why) in
            [("W2", "another weld has the number W2 already (it is shown as \"Rib left\")"), ("Rib left", "another weld (W2) is called")]
        {
            let told = s.execute("weld.rename", &json!({"id":a,"name":name})).unwrap_err().to_string();
            assert!(told.contains(why), "{told}");
        }
        assert!(s.execute("weld.rename", &json!({"id":b + 1000,"name":"W5"})).is_err());
        assert!(s.execute("weld.renumber", &json!({"id":a})).is_err());
        assert_eq!((s.undo.len(), &s.doc), (undo, &before), "the name it has, or a refused one, changes nothing");

        let schema = serde_json::to_value(output_schema_for::<WeldsRenumbered>()).unwrap();
        let reply = s.execute("weld.renumber", &json!({})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        assert_eq!(reply["renumbered"], json!([{"id":a,"was":"W12","number":"W1"}]));
        assert_eq!(names(&s), ["W1", "Rib left"], "a label stays");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(names(&s), ["W12", "Rib left"], "one undo step");
        s.execute("weld.rename", &json!({"id":b,"name":""})).unwrap();
        assert_eq!(names(&s), ["W12", "W2"], "the number again");
    }
    /// W71: results are added, changed and taken away in one undo step each, kept through an edit of the weld, and filled in
    /// on the inspection sheet, but for who tested; hostile ones change nothing.
    #[test]
    fn a_weld_keeps_its_test_results_w71() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let weld = crate::tests::tee_weld(&mut s, 0, json!({}));
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldTestsReply>()).unwrap();
        let seen = json!({"method":"VT","result":"accepted","date":"2026-12-26"});
        let reply = s.execute("weld.inspection", &json!({"ids":[id],"test":seen})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        assert_eq!(reply["welds"], json!([{"id": id, "tests": [seen]}]));
        let cracked = json!({"method":"MT","result":"rejected","date":"2026-12-27","report":"MT-12","remark":"crack at the end"});
        s.execute("weld.inspection", &json!({"ids":[id],"test":cracked})).unwrap();
        s.execute("weld.edit", &json!({"ids":[id],"set":{"process":"135"}})).unwrap();

        let text = s.execute("weld.export", &json!({"report":"inspection"})).unwrap()["text"].as_str().unwrap().to_owned();
        let sheet: serde_json::Value = serde_json::from_str(&text).unwrap();
        let row = &sheet["welds"][0];
        assert_eq!(row["tests"], json!([seen, cracked]));
        let filled = ["result", "test_date", "imperfections", "tester"].map(|item| row["test_record"][item].clone());
        let want = [json!("VT accepted; MT rejected (MT-12)"), json!("2026-12-26; 2026-12-27"), json!("crack at the end"), json!(null)];
        assert_eq!(filled, want);

        let read = |s: &mut Session| s.execute("weld.inspection", &json!({"ids":[id]})).unwrap()["welds"][0]["tests"].clone();
        let mended = json!({"method":"MT","result":"repaired","date":"2026-12-28"});
        s.execute("weld.inspection", &json!({"ids":[id],"at":1,"test":mended})).unwrap();
        assert_eq!(read(&mut s), json!([seen, mended]));
        s.execute("weld.inspection", &json!({"ids":[id],"at":0})).unwrap();
        assert_eq!(read(&mut s), json!([mended]));
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(read(&mut s), json!([seen, mended]), "one undo step");
        for bad in [
            json!({"ids":[id],"at":2}),
            json!({"ids":[id + 1000]}),
            json!({"ids":[id],"test":{"method":"XT","result":"accepted"}}),
            json!({"ids":[id],"test":{"method":"VT","result":"good"}}),
            json!({"ids":[id],"test":{"method":"VT","result":"accepted","date":"2026-02-30"}}),
            json!({"ids":[id],"test":{"method":"VT","result":"accepted","remark":"a\nb"}}),
            json!({"ids":[id],"test":{"method":"VT","result":"accepted","tester":"somebody"}}),
        ] {
            assert!(s.execute("weld.inspection", &bad).is_err(), "{bad}");
        }
        assert_eq!(read(&mut s), json!([seen, mended]));
    }
    /// T283: welds are marked in one undo step, the mark is in the list, kept through an edit of the weld, and taken away
    /// again; a mark there is none of is refused.
    #[test]
    fn a_weld_keeps_its_review_mark_t283() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let weld = crate::tests::tee_weld(&mut s, 0, json!({}));
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let mark = |s: &Session| s.doc.welds[0].review.map(solidcraft_doc::weld::WeldReview::name);
        let schema = serde_json::to_value(output_schema_for::<WeldReviewed>()).unwrap();
        let reply = s.execute("weld.review", &json!({"ids":[id],"review":"checked"})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        assert_eq!(mark(&s), Some("checked"));
        let list = s.execute("weld.export", &json!({"format":"json"})).unwrap()["text"].as_str().unwrap().to_owned();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&list).unwrap()["welds"][0]["review"], "checked");
        s.execute("weld.edit", &json!({"ids":[id],"set":{"process":"135"}})).unwrap();
        assert_eq!(mark(&s), Some("checked"), "the app never changes it");
        s.execute("weld.review", &json!({"ids":[id],"review":"none"})).unwrap();
        assert_eq!(mark(&s), None);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(mark(&s), Some("checked"), "one undo step");
        for bad in [json!({"ids":[id],"review":"done"}), json!({"ids":[id]}), json!({"ids":[id + 1000],"review":"draft"})] {
            assert!(s.execute("weld.review", &bad).is_err(), "{bad}");
        }
    }
    /// W87: several welds are suppressed and brought back, their symbols deleted and brought back,
    /// and they are deleted, one undo step each; a suppressed weld's status says so; a list naming
    /// a weld that does not exist changes nothing.
    #[test]
    fn weld_suppress_and_symbol_delete() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        // each on a T joint of its own (a weld needs picks)
        let mut weld = |n: u32| {
            let p = crate::tests::tee_weld(&mut s, n, json!({}));
            s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap()
        };
        let (a, b) = (weld(0), weld(1));
        let schema = serde_json::to_value(output_schema_for::<WeldSuppressed>()).unwrap();
        let reply = s.execute("weld.suppress", &json!({"ids":[a,b],"suppressed":true})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        assert!(s.doc.welds.iter().all(|w| w.suppressed));
        let status = s.execute("weld.status", &json!({"id":a})).unwrap();
        assert_eq!(status["welds"][0]["status"], "suppressed", "{status}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc.welds.iter().all(|w| !w.suppressed), "one undo step");
        let reply = s.execute("weld.symbol.delete", &json!({"ids":[b]})).unwrap();
        assert_eq!(reply["deleted"], true, "{reply}");
        assert!(s.doc.welds.iter().any(|w| w.id == b && w.symbol_deleted) && s.doc.welds.iter().any(|w| w.id == a && !w.symbol_deleted));
        s.execute("weld.symbol.delete", &json!({"ids":[b],"restore":true})).unwrap();
        assert!(s.doc.welds.iter().all(|w| !w.symbol_deleted));
        for bad in [
            json!({"ids":[a, a + 1000],"suppressed":true}),
            json!({"ids":[],"suppressed":true}),
            json!({"ids":[a]}),
            json!({"ids":[a],"suppressed":true,"spin":1}),
        ] {
            assert!(s.execute("weld.suppress", &bad).is_err(), "{bad}");
        }
        assert!(s.doc.welds.iter().all(|w| !w.suppressed), "a refused list changes nothing");
        // with the schema check off too, an unknown key is refused, never read as "every weld"
        // (part 35: weld.to_bodies {"foo":1} converted every weld)
        let check = s.param_check;
        s.param_check = ParamCheck::Off;
        let before = s.doc.clone();
        for (cmd, bad) in [
            ("weld.to_bodies", json!({"foo":1})),
            ("weld.delete", json!({"ids":[a],"foo":1})),
            ("weld.suppress", json!({"ids":[a],"suppressed":true,"foo":1})),
            ("weld.symbol.delete", json!({"ids":[a],"foo":1})),
            ("weld.symbol.place", json!({"id":a,"along":0.5,"foo":1})),
        ] {
            assert!(matches!(s.execute(cmd, &bad), Err(crate::EngineError::BadParams { .. })), "{cmd} {bad}");
        }
        assert_eq!(s.doc, before, "refused keys change nothing");
        s.param_check = check;
        let reply = s.execute("weld.delete", &json!({"ids":[a,b]})).unwrap();
        assert_eq!(reply["all"], json!([a, b]), "{reply}");
        assert!(s.doc.welds.is_empty());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.welds.len(), 2, "both come back in one undo step");
    }
    /// W503 (w394): a size set on the symbol alone changes no bead, and is told when the weld is made,
    /// in weld.status and not in the export, which lists the weld; the tail goes on following it; an
    /// edit that says nothing of the symbol keeps it, null brings back what is built. A pitch with no
    /// length to repeat is refused.
    #[test]
    fn a_size_set_on_the_symbol_alone_leaves_the_weld_as_it_is_w503() {
        use solidcraft_feature_weld::symbol_drawing::Size;
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let mut p = crate::tests::tee_weld(
            &mut s,
            0,
            json!({"size":{"a":3},"face":"flat","symbol":{"by_hand":{"arrow_side":{"size":{"kind":"throat","mm":5}}}}}),
        );
        let told = "On the symbol only: arrow side size a5 (the weld: a3).";
        let has = |list: &serde_json::Value| list.as_array().is_some_and(|list| list.iter().any(|note| note == told));
        let reply = s.execute("weld.create", &p).unwrap();
        assert!(has(&reply["notes"]), "{reply}");
        let id = reply["id"].as_u64().unwrap();
        let says = |s: &Session| {
            let weld = &s.doc.welds[0];
            let symbol = weld.symbol.clone().unwrap();
            assert_eq!(Some(&symbol), weld.settings.symbol().ok().as_ref());
            (weld.settings.size["a"], symbol.arrow_side.unwrap().size, symbol.tail)
        };
        assert_eq!(says(&s), (3.0, Some(Size::Throat(5.0)), None));
        let status = s.execute("weld.status", &json!({"id":id})).unwrap();
        assert!(has(&status["welds"][0]["notices"]), "{status}");
        assert_eq!(status["welds"][0]["grade"], "ok", "as the user asked: {status}");
        let checked = s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap();
        let row = checked["findings"].as_array().into_iter().flatten().find(|row| row["rule"] == "symbol").unwrap_or_else(|| panic!("{checked}"));
        assert_eq!((&row["grade"], &row["text"], &checked["ok"]), (&json!("ok"), &json!(told), &json!(1)), "{checked}");
        s.execute("inspect.weld_check", &json!({"enabled": false})).unwrap();
        let list = s.execute("weld.export", &json!({"format":"json"})).unwrap();
        let list: serde_json::Value = serde_json::from_str(list["text"].as_str().unwrap()).unwrap();
        assert_eq!(list["welds"][0]["sides"][0]["size"]["a"], 3.0, "the list says the weld");
        s.execute("weld.edit", &json!({"ids":[id],"set":{"tail_text":"site"}})).unwrap();
        assert_eq!(says(&s), (3.0, Some(Size::Throat(5.0)), Some("site".into())));

        let back = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
        assert_eq!(back.welds, s.doc.welds, "saved and read back");
        p["replace"] = json!(id);
        p.as_object_mut().unwrap().remove("symbol");
        assert!(has(&s.execute("weld.create", &p).unwrap()["notes"]));
        p["symbol"] = json!({"by_hand":{"arrow_side":{"pitch_mm":40}}});
        assert!(s.execute("weld.create", &p).unwrap_err().to_string().contains("pitch needs an element length"));
        p["symbol"] = json!(null);
        assert!(!has(&s.execute("weld.create", &p).unwrap()["notes"]));
        assert_eq!((says(&s), &s.doc.welds[0].settings.symbol_by_hand), ((3.0, Some(Size::Throat(3.0)), None), &None));
    }
    /// W640: a weld's own tolerance values are given and changed by command, in the design's unit (1/16 in is 1.5875 mm; a
    /// tilt in degrees): an edit that says nothing of them keeps them, null takes them off. They could not be changed.
    #[test]
    fn a_saved_weld_s_own_tolerance_values_are_changed_w640() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let mut p = crate::tests::tee_weld(&mut s, 0, json!({"joint":{"tolerances":{"gap":"2.5 mm","tilt":5}}}));
        let id = s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap();
        let own = |s: &Session| s.doc.welds[0].settings.tolerances.clone().into_iter().collect::<Vec<(String, f64)>>();
        let both = vec![("gap".to_owned(), 2.5), ("tilt".to_owned(), 5.0)];
        assert_eq!(own(&s), both);
        p["replace"] = json!(id);
        p.as_object_mut().unwrap().remove("joint");
        s.execute("weld.create", &p).unwrap();
        assert_eq!(own(&s), both, "nothing said of them");
        p["joint"] = json!({"tolerances":{"convexity": 1}});
        s.execute("weld.create", &p).unwrap();
        assert_eq!(own(&s), vec![("convexity".to_owned(), 1.0)]);
        for wrong in [json!({"width": 1}), json!({"gap": -1}), json!([1])] {
            p["joint"] = json!({"tolerances": wrong});
            assert!(s.execute("weld.create", &p).is_err(), "{p}");
        }
        p["joint"] = json!({"tolerances": null});
        s.execute("weld.create", &p).unwrap();
        assert!(own(&s).is_empty(), "{:?}", own(&s));
        s.doc_mut().units = "in".into();
        let inch = crate::cmd::weld::settings_of(&s, &json!({"weld_type":"fillet","tolerances":{"gap":"1/16","tilt":2}})).unwrap().tolerances;
        assert!((inch["gap"] - 1.5875).abs() < 1e-9 && (inch["tilt"] - 2.0).abs() < 1e-9, "{inch:?}");
    }
    /// The settings in `joint` and `details` are read as those beside them, which still work, and each group takes what its
    /// schema has: one given twice, unknown or in no object is refused by name.
    #[test]
    fn weld_create_reads_its_settings_in_groups() {
        use super::{GROUPS, grouped, ungrouped};
        let schema = serde_json::to_value(schemars::schema_for!(super::WeldCreateParams)).unwrap();
        for ((group, keys), name) in GROUPS.iter().zip(["WeldJointParams", "WeldDetailParams"]) {
            let has: std::collections::BTreeSet<&str> =
                schema["$defs"][name]["properties"].as_object().unwrap_or_else(|| panic!("{schema}")).keys().map(String::as_str).collect();
            assert_eq!(keys.iter().copied().collect::<std::collections::BTreeSet<_>>(), has, "{group}");
        }
        let flat = json!({"weld_type":"seam","size":{"w":5},"seam_pitch":3,"finishing":"grinding","from":null});
        let in_groups = json!({"weld_type":"seam","size":{"w":5},"details":{"seam_pitch":3,"finishing":"grinding"},"joint":{"from":null}});
        assert_eq!(grouped(flat.clone()), in_groups);
        assert_eq!((&*ungrouped(&in_groups).unwrap(), &*ungrouped(&flat).unwrap()), (&flat, &flat));
        for (wrong, says) in [
            (json!({"seam_pitch":3,"details":{"seam_pitch":4}}), "twice"),
            (json!({"joint":{"seam_pitch":4}}), "has no `seam_pitch`"),
            (json!({"joint":[1]}), "must be an object"),
        ] {
            assert!(ungrouped(&wrong).unwrap_err().contains(says), "{wrong}");
        }
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let p = crate::tests::tee_weld(&mut s, 0, json!({"details":{"finishing":"grinding"}}));
        s.execute("weld.create", &p).unwrap();
        assert_eq!(s.doc.welds[0].settings.finishing.as_deref(), Some("grinding"));
    }
    /// W41: the browser's group commands group, move and order welds in the Welds folder and the
    /// weld symbols; a key that is no weld is refused, and a deleted weld leaves its groups.
    #[test]
    fn weld_browser_groups() {
        use solidcraft_doc::{BrowserEntry, ids::ObjectId};
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let mut weld = |n: u32| {
            let p = crate::tests::tee_weld(&mut s, n, json!({}));
            s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap().to_string()
        };
        let (a, b) = (weld(0), weld(1));
        let made = s.execute("browser.group", &json!({"folder":"welds","items":[a],"name":"Frame"})).unwrap();
        let g = ObjectId::from_json(&made["group"]).unwrap();
        s.execute("browser.move", &json!({"folder":"welds","items":[b],"group":g,"before":a})).unwrap();
        let items = |s: &Session, g: ObjectId| s.doc.browser_group(g).map(|g| g.items.clone()).unwrap_or_default();
        assert_eq!(items(&s, g), [BrowserEntry::item(&b), BrowserEntry::item(&a)]);
        let made = s.execute("browser.group", &json!({"folder":"weld_symbols","items":[b]})).unwrap();
        let symbols = ObjectId::from_json(&made["group"]).unwrap();
        assert_eq!(items(&s, g).len(), 2, "a symbol's group is apart from its weld's");
        assert!(s.execute("browser.group", &json!({"folder":"welds","items":["999999"]})).is_err(), "no such weld");
        s.execute("weld.delete", &json!({"ids":[b.parse::<u64>().unwrap()]})).unwrap();
        assert_eq!((items(&s, g), items(&s, symbols)), (vec![BrowserEntry::item(&a)], Vec::new()), "a deleted weld leaves its groups");
    }
    /// T309: a weld's 3D symbol place is set, partly changed and put back by command, as one undo
    /// step each; hostile places and unknown welds are refused.
    #[test]
    fn weld_symbol_place() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let p = crate::tests::tee_weld(&mut s, 0, json!({}));
        let id = s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap();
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
    /// W51: welds with the same symbol take their arrows from one symbol, as one undo step; a weld of another size is
    /// refused, and none is changed then; taken apart, each has its own again.
    #[test]
    fn one_weld_symbol_takes_an_arrow_to_each_of_several_same_welds() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let made = |s: &mut Session, n: u32, a: f64| {
            let p = crate::tests::tee_weld(s, n, json!({"size":{"a":a}}));
            s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap()
        };
        let (a, b, c, other) = (made(&mut s, 0, 3.0), made(&mut s, 1, 3.0), made(&mut s, 2, 3.0), made(&mut s, 3, 4.0));
        let with = |s: &Session| s.doc.welds.iter().map(|w| w.symbol_place.and_then(|p| p.with)).collect::<Vec<_>>();
        for bad in [json!({"id":a,"with":[b, other]}), json!({"id":a,"with":[other + 1000]})] {
            assert!(s.execute("weld.symbol.place", &bad).is_err(), "{bad}");
            assert_eq!(with(&s), [None; 4], "{bad}: nothing changed");
        }
        let schema = serde_json::to_value(output_schema_for::<WeldSymbolPlaced>()).unwrap();
        let reply = s.execute("weld.symbol.place", &json!({"id":b,"with":[c]})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        assert_eq!(reply["with"], json!([c]));
        // the symbol joined brings its arrows along
        s.execute("weld.symbol.place", &json!({"id":a,"with":[b]})).unwrap();
        assert_eq!(with(&s), [None, Some(a), Some(a), None]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(with(&s), [None, None, Some(b), None], "one undo step");
        s.execute("edit.redo", &json!({})).unwrap();
        // a place of its own is kept
        s.execute("weld.symbol.place", &json!({"id":c,"along":0.25})).unwrap();
        assert_eq!(with(&s)[2], Some(a));
        s.execute("weld.symbol.place", &json!({"id":a,"with":[]})).unwrap();
        assert_eq!(with(&s), [None; 4]);
        assert_eq!(s.doc.welds[2].symbol_place.unwrap().along, Some(0.25));
    }
    /// W79: a weld's own symbol look comes with weld.create and is set by weld.symbol.look, as is
    /// the design's default (no id), each one undo step; hostile looks are refused.
    #[test]
    fn weld_symbol_look() {
        use solidcraft_doc::weld_symbol_place::{Font, Look};
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let create = crate::tests::tee_weld(&mut s, 0, json!({"symbol_look":{"colour":[200,30,30],"font_size":20}}));
        let id = s.execute("weld.create", &create).unwrap()["id"].as_u64().unwrap();
        assert_eq!(s.doc.welds[0].settings.symbol_look, Some(Look { colour: Some([200, 30, 30]), font_size: Some(20.0), ..Default::default() }));
        let schema = serde_json::to_value(output_schema_for::<WeldSymbolLooked>()).unwrap();
        let reply = s.execute("weld.symbol.look", &json!({"look":{"font":"monospace","line_width":2,"tail_lines":true,"jogged":true}})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}\n{schema}");
        let look = Look { font: Some(Font::Monospace), line_width: Some(2.0), tail_lines: Some(true), jogged: Some(true), ..Default::default() };
        assert_eq!(s.doc.weld_symbol_look, Some(look));
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.weld_symbol_look, None, "one undo step");
        s.execute("weld.symbol.look", &json!({"id":id,"look":{}})).unwrap();
        assert_eq!(s.doc.welds[0].settings.symbol_look, None, "an empty look is the default, saved as nothing");
        for bad in [
            json!({"look":{"font_size":500}}),
            json!({"id":id,"look":{"line_width":-1}}),
            json!({"id":id + 1000,"look":{}}),
            json!({"look":{"font":"comic"}}),
            json!({"look":{"glow":1}}),
        ] {
            assert!(s.execute("weld.symbol.look", &bad).is_err(), "{bad}");
        }
        assert!(crate::cmd::weld::settings_of(&s, &json!({"weld_type":"fillet","symbol_look":{"font_size":0}})).is_err());
    }

    /// Floating welds (T79) along a sketch line with no part: a fillet with legs 6 along a 40 mm
    /// line is a prism of 18 mm² × 40 = 720 mm³; one at 60° below the sketch, and a V groove in
    /// plates 6 thick, their sections × 40. A path with picks too, a sketch that is not there, a
    /// groove with no depth or welded from both sides, an angle without a path or of 180°, and a
    /// thickness t on a butt weld without a path, a floating spot weld and an edge weld with no
    /// width are refused, the design unchanged. Tacks along the line build as domes.
    #[test]
    fn weld_floating_along_a_sketch() {
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let line = s.execute("sketch.line", &json!({"points":[[0, 0], [40, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let path = json!({"sketch":sketch,"curves":line["curves"]});
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"z":6},"face":"flat","path":path})).unwrap();
        let shown = s.with_weld_beads(s.world_state().unwrap());
        let beads: Vec<_> = shown.bodies.iter().filter(|b| b.name.starts_with("W1")).collect();
        assert_eq!(beads.len(), 1, "one bead");
        let volume = beads[0].body.volume_at(1e-9).unwrap();
        assert!((volume - 720.0).abs() <= 1e-6 * 720.0, "volume {volume}");
        // its 3D symbol stands on the line, its leader from above the sketch
        let tie = solidcraft_doc::weld_path::float_tie(&s.doc.welds[0].settings, &s.world_state().unwrap()).unwrap();
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-9);
        assert!(near(tie.run[0], [0.0; 3]) && near(tie.run[1], [40.0, 0.0, 0.0]) && near(tie.side, [0.0, 0.0, 1.0]), "{:?}", tie.run);
        // legs 6 at 60° below the sketch: ½ · 6 · 6 · sin 60° × 40; a V groove (ISO 9692-1 Table
        // 1 ref. 1.3, α 50°, b 2, c 1) in plates 6 thick: (2 + (4 + 10 tan 25°) / 2 · 5) × 40
        let v_groove = 2.0 + (4.0 + 10.0 * 25f64.to_radians().det_tan()) / 2.0 * 5.0;
        for (weld, area) in [
            (json!({"weld_type":"fillet","size":{"z":6},"face":"flat","angle":60,"flip_up":true,"path":path}), 18.0 * 60f64.to_radians().det_sin()),
            (json!({"weld_type":"butt","groove":"v","size":{"t":6},"path":path}), v_groove),
        ] {
            let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
            // (as laid alone: drawn, the metal it shares with a weld on the same line is the first one's, W591)
            let laid = s.weld_laid_on(id, &s.world_state().unwrap()).unwrap_or_else(|| panic!("{weld}"));
            let volume = laid.bodies[0].volume_at(1e-9).unwrap();
            assert!((volume - area * 40.0).abs() <= 1e-6 * area * 40.0, "{weld}: volume {volume}");
        }
        // tacks with the basic sizes (5 long, 40 apart): domes on the line, none below the sketch
        let id = s.execute("weld.create", &json!({"weld_type":"tack","path":path})).unwrap()["id"].as_u64().unwrap();
        let number = s.doc.welds.iter().find(|w| w.id == id).unwrap().number;
        let shown = s.with_weld_beads(s.world_state().unwrap());
        let tacks: Vec<_> = shown.bodies.iter().filter(|b| b.name.starts_with(&format!("W{number} "))).collect();
        assert!(!tacks.is_empty(), "tacks along the line");
        assert!(tacks.iter().all(|t| t.body.exact_bounds().unwrap().min.z > -1e-9), "standing on the sketch");
        let point = json!({"point":[0, 0, 0]});
        for bad in [
            json!({"weld_type":"fillet","size":{"z":6},"path":path,"picks":{"point":[point]}}),
            json!({"weld_type":"fillet","size":{"z":6},"path":{"sketch":sketch + 1000,"curves":line["curves"]}}),
            json!({"weld_type":"butt","size":{"h":1},"path":path}),
            json!({"weld_type":"spot","size":{"d":5},"path":path}),
            json!({"weld_type":"edge","path":path}),
            json!({"weld_type":"fillet","size":{"z":6},"angle":60}),
            json!({"weld_type":"fillet","size":{"z":6},"angle":180,"path":path}),
            json!({"weld_type":"butt","size":{"t":6}}),
        ] {
            let before = s.doc.clone();
            assert!(s.execute("weld.create", &bad).is_err(), "{bad}");
            assert_eq!(s.doc, before, "{bad}");
        }
    }

    /// A groove depth given with a weld's symbol is in the command's published schema, saved, read
    /// back and written left of the weld size under AWS, and stays with the weld when its other data
    /// is edited, or when it is replaced with no symbol given. A symbol built from the settings
    /// never has one of its own. One with no weld size beside it is refused.
    #[test]
    fn weld_symbol_given_with_a_groove_depth_keeps_it() {
        use solidcraft_feature_weld::symbol_drawing::{Convention, Style};
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let line = s.execute("sketch.line", &json!({"points":[[0, 0], [40, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"})).unwrap();
        let mut weld =
            json!({"weld_type":"butt","groove":"v","penetration":"partial","size":{"s":16},"path":{"sketch":sketch,"curves":line["curves"]}});
        let written = |s: &Session, n: usize| {
            let number = |v: f64| Ok((format!("{v}"), v));
            let symbol = s.doc.welds[n].symbol.clone().unwrap();
            let drawn = symbol.draw(Convention::AwsA2_4_2020, Style::default(), number, |t, h| t.len() as f64 * h * 0.6).unwrap();
            drawn.text.into_iter().map(|t| t.text).collect::<Vec<_>>()
        };
        s.execute("weld.create", &weld).unwrap();
        assert!(written(&s, 0).contains(&"(16)".to_owned()), "{:?}", written(&s, 0));
        let mut symbol = serde_json::to_value(&s.doc.welds[0].symbol).unwrap();
        assert!(symbol["arrow_side"].get("groove_depth_mm").is_none(), "never worked out: {symbol}");
        symbol["arrow_side"]["groove_depth_mm"] = json!(10);
        weld["symbol"] = symbol;
        let schema = serde_json::to_value(input_schema_for::<WeldCreateParams>()).unwrap();
        assert!(conforms(&schema, &schema, &json!({"weld_type":"butt","symbol":weld["symbol"]})), "{}", weld["symbol"]);
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        assert!(written(&s, 1).contains(&"10(16)".to_owned()), "{:?}", written(&s, 1));
        s.execute("weld.edit", &json!({"ids":[id],"set":{"position":"PA"}})).unwrap();
        assert!(written(&s, 1).contains(&"10(16)".to_owned()), "{:?}", written(&s, 1));
        let back = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
        assert_eq!(back.welds, s.doc.welds, "saved and read back");
        // replaced as Edit Weld does with a size it cannot work out itself, then with a symbol given
        let mut again = weld.clone();
        (again["replace"], again["size"], again["symbol"]) = (json!(id), json!({"s":"7 mm + 7 mm"}), json!(null));
        s.execute("weld.create", &again).unwrap();
        assert!(written(&s, 1).contains(&"10(14)".to_owned()), "{:?}", written(&s, 1));
        again["symbol"] = serde_json::to_value(&s.doc.welds[0].symbol).unwrap();
        s.execute("weld.create", &again).unwrap();
        assert!(written(&s, 1).contains(&"(16)".to_owned()), "as given: {:?}", written(&s, 1));
        weld["symbol"]["arrow_side"]["size"] = json!(null);
        let before = s.doc.clone();
        let refused = s.execute("weld.create", &weld);
        assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("groove depth")), "{refused:?}");
        assert_eq!(s.doc, before);
    }

    /// A groove depth does not stop its symbol following the weld: the size it stands beside is built
    /// again when a named parameter changes, and the tail when the position does.
    #[test]
    fn weld_symbol_with_a_groove_depth_follows_its_weld() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let line = s.execute("sketch.line", &json!({"points":[[0, 0], [40, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("parameters.add", &json!({"name":"reach","expression":"14 mm"})).unwrap();
        let mut weld =
            json!({"weld_type":"butt","groove":"v","penetration":"partial","size":{"s":"reach"},"path":{"sketch":sketch,"curves":line["curves"]}});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        weld["symbol"] = serde_json::to_value(&s.doc.welds[0].symbol).unwrap();
        weld["symbol"]["arrow_side"]["groove_depth_mm"] = json!(10);
        weld["replace"] = json!(id);
        s.execute("weld.create", &weld).unwrap();
        s.execute("parameters.change", &json!({"name":"reach","expression":"12 mm"})).unwrap();
        s.execute("weld.edit", &json!({"ids":[id],"set":{"position":"PA"}})).unwrap();
        let record = &s.doc.welds[0];
        let mut built = record.settings.symbol().unwrap();
        assert!(built.text().unwrap().contains("butt penetration=12 mm"), "{}", built.text().unwrap());
        built.arrow_side.as_mut().unwrap().groove_depth_mm = Some(10.0);
        assert_eq!(record.symbol, Some(built));
        assert_eq!(record.settings.position.as_deref(), Some("PA"));
        let tail = |s: &Session| s.doc.welds[0].symbol.as_ref().unwrap().tail.clone().unwrap_or_default();
        assert!(tail(&s).split('/').any(|part| part == "PA"), "{}", tail(&s));

        // a gap changed by less than a weld is told apart by is saved as it was, and the symbol is
        // built on that: it still follows the weld
        for gap in [2.04998, 2.05002] {
            weld["root_gap"] = json!(gap);
            s.execute("weld.create", &weld).unwrap();
            weld.as_object_mut().unwrap().remove("symbol");
        }
        assert_eq!(s.doc.welds[0].settings.root_gap, Some(2.04998));
        assert_eq!(s.doc.welds[0].symbol.as_ref().unwrap().arrow_side.as_ref().unwrap().groove_depth_mm, Some(10.0));
        s.execute("weld.edit", &json!({"ids":[id],"set":{"position":"PC"}})).unwrap();
        assert!(tail(&s).split('/').any(|part| part == "PC"), "{}", tail(&s));
    }

    /// A fillet of throat 5 with a partial V of its own on the other side, a groove depth given on the V:
    /// made in an AWS design, or in an ISO one switched to AWS, the fillet's callout is its leg, 5√2,
    /// and the V keeps its depth. A throat of 80 m has a leg past the largest size, 100 m, so that
    /// switch is refused and changes nothing.
    #[test]
    fn weld_symbol_with_a_groove_depth_takes_the_other_sides_leg_under_aws() {
        const AWS: &str = "aws_a2_4_2020";
        const ISO: &str = "iso2553_2019_a";
        // (`alone`: the symbol given is the V's only, so not the one the settings make)
        for (first, throat, alone) in [(AWS, 5.0, false), (ISO, 5.0, false), (ISO, 80_000.0, false), (ISO, 80_000.0, true)] {
            let mut s = Session::default();
            s.execute("weld.standard", &json!({"standard":first})).unwrap();
            let mut weld = json!({"weld_type":"fillet","face":"flat","size":{"a":throat},"symbol_standard":first,"both_sides":true,
                "other_side":{"weld_type":"butt","groove":"v","penetration":"partial","size":{"s":16}}});
            // (as a design with no standard makes it, by its throat)
            let mut symbol = crate::cmd::weld::settings_of(&Session::default(), &weld).unwrap().symbol().unwrap();
            symbol.other_side.as_mut().unwrap().groove_depth_mm = Some(10.0);
            if alone {
                symbol.arrow_side = None;
            }
            weld["symbol"] = serde_json::to_value(&symbol).unwrap();
            let (settings, symbol) = crate::cmd::weld::settings_from(&s, "weld.create", &weld, None).unwrap();
            let doc = s.doc_mut();
            let id = doc.allocate_id().unwrap();
            doc.welds.push(solidcraft_doc::weld::WeldRecord {
                id,
                number: 1,
                label: None,
                settings,
                symbol,
                symbol_place: None,
                suppressed: false,
                symbol_deleted: false,
                review: None,
                tests: Vec::new(),
            });
            let before = s.doc.clone();
            let switched = s.execute("weld.standard", &json!({"standard":AWS}));
            if throat > 5.0 {
                assert!(switched.as_ref().is_err_and(|e| e.to_string().contains("cannot be sized by its leg")), "{alone}: {switched:?}");
                assert_eq!(s.doc, before);
                continue;
            }
            switched.unwrap();
            let text = s.doc.welds[0].symbol.as_ref().unwrap().text().unwrap();
            assert!(text.contains("leg=7.07") && text.contains("groove depth=10 mm"), "{first}: {text}");
        }
    }

    /// A groove depth is never lost without a word. Under AWS a fillet opposite whose leg is past the
    /// largest size is refused, and one of throat 5 is taken. Replacing the weld with no symbol
    /// given is refused where the depth on either side has no place in the symbol built again: none
    /// can be built, it has no such side, or the groove has no weld size. Each changes nothing.
    /// With the symbol given too, the weld is replaced.
    #[test]
    fn weld_with_a_groove_depth_is_refused_where_the_depth_would_be_lost() {
        let with = |base: &serde_json::Value, more: serde_json::Value| {
            let mut p = base.clone();
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            p
        };
        // Part 1: bevelled T-joint under AWS, with a fillet on the other side
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":80,"width":60,"height":10,"corner":[-40,-30,0],"operation":"new","body_name":"Base"})).unwrap();
        s.execute("solid.box", &json!({"length":12,"width":60,"height":30,"corner":[-6,-30,10],"operation":"new","body_name":"Web"})).unwrap();
        s.execute("solid.chamfer", &json!({"body":"Web","edges":[[6, 0, 10]],"distance":6})).unwrap();
        let web = s.world_state().unwrap().body("Web").unwrap().body.clone();
        let bevel = web.face_hits_by_ray([20.0, 0.0, 13.0], [-1.0, 0.0, 0.0]).unwrap()[0];
        s.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"})).unwrap();
        let tee = json!({
            "weld_type":"butt",
            "groove":"bevel",
            "penetration":"partial",
            "size":{"s":5},
            "picks":{"groove":[{"body":"Web","index":bevel.face,"face":bevel.point}]}
        });
        for throat in [80_000.0, 5.0] {
            let mut p = with(&tee, json!({"both_sides":true,"other_side":{"weld_type":"fillet","face":"flat","size":{"a":throat}}}));
            let mut symbol = crate::cmd::weld::settings_of(&Session::default(), &p).unwrap().symbol().unwrap();
            symbol.arrow_side.as_mut().unwrap().groove_depth_mm = Some(5.0);
            p["symbol"] = serde_json::to_value(&symbol).unwrap();
            let before = s.doc.clone();
            let made = s.execute("weld.create", &p);
            if throat > 5.0 {
                assert!(made.as_ref().is_err_and(|e| e.to_string().contains("sizes a fillet by its leg")), "{made:?}");
                assert_eq!(s.doc, before);
            } else {
                made.unwrap();
                assert_eq!(s.doc.welds[0].symbol.as_ref().unwrap().arrow_side.as_ref().unwrap().groove_depth_mm, Some(5.0));
            }
        }

        // Part 2: double-sided groove on two butt plates; replacing without a symbol refuses any change that would drop a depth
        let mut s = Session::default();
        for (name, x) in [("A", -100), ("B", 1)] {
            s.execute("solid.box", &json!({"length":99,"width":60,"height":40,"corner":[x,-30,0],"operation":"new","body_name":name})).unwrap();
        }
        let a = s.world_state().unwrap().body("A").unwrap().body.clone();
        let (_, end) = a.nearest_face([-1.0, 0.0, 20.0].into()).unwrap();
        s.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"})).unwrap();
        let weld = json!({
            "weld_type":"butt",
            "groove":"v",
            "penetration":"partial",
            "size":{"s":16},
            "picks":{"groove":[{"body":"A","index":end,"face":[-1, 0, 20]}]}
        });
        let two = with(&weld, json!({"both_sides":true}));
        let id = s.execute("weld.create", &two).unwrap()["id"].as_u64().unwrap();
        let mut symbol = s.doc.welds[0].symbol.clone().unwrap();
        symbol.arrow_side.as_mut().unwrap().groove_depth_mm = Some(10.0);
        symbol.other_side.as_mut().unwrap().groove_depth_mm = Some(12.0);
        s.execute("weld.create", &with(&two, json!({"replace":id,"symbol":symbol}))).unwrap();
        s.execute("weld.create", &with(&two, json!({"replace":id}))).unwrap();
        assert_eq!(s.doc.welds[0].symbol.as_ref(), Some(&symbol), "both kept");
        let bevel_other = json!({"weld_type":"butt","groove":"bevel","penetration":"partial","size":{"s":16}});
        for change in [
            json!({"both_sides":false}),
            json!({"both_sides":false,"root":"backing_run","spans":{"count":2,"length_mm":10,"pitch_mm":30}}),
            json!({"other_side":bevel_other}),
            json!({"penetration":"full","size":{"h":1}}),
        ] {
            let p = with(&with(&two, change.clone()), json!({"replace":id}));
            let before = s.doc.clone();
            let refused = s.execute("weld.create", &p);
            assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("groove depth")), "{change}: {refused:?}");
            assert_eq!(s.doc, before, "{change}");
        }
        let mut one_symbol = crate::cmd::weld::settings_of(&s, &weld).unwrap().symbol().unwrap();
        one_symbol.arrow_side.as_mut().unwrap().groove_depth_mm = Some(10.0);
        s.execute("weld.create", &with(&weld, json!({"replace":id,"symbol":one_symbol}))).unwrap();
        assert_eq!(s.doc.welds[0].symbol.as_ref(), Some(&one_symbol));
    }

    /// A weld replaced with neither its groove nor its symbol named takes the groove its plates are cut
    /// to first: the depth stays on that groove. Where a groove kind was set by hand on square plates,
    /// omitting `symbol` keeps both the by-hand sign and the depth, while resetting `symbol` to `null`
    /// is refused because the plates' square groove cannot hold a groove depth.
    #[test]
    fn weld_replaced_keeps_its_groove_depth_on_the_groove_its_plates_have() {
        use solidcraft_feature_weld::symbol_drawing::Kind;
        for chamfer in [true, false] {
            let mut s = Session::default();
            for (name, x) in [("A", -100), ("B", 2)] {
                s.execute("solid.box", &json!({"length":98,"width":60,"height":6,"corner":[x,-30,0],"operation":"new","body_name":name})).unwrap();
            }
            if chamfer {
                s.execute("solid.chamfer", &json!({"body":"B","edges":[[2, 0, 6]],"distance":3})).unwrap();
            }
            let a = s.world_state().unwrap().body("A").unwrap().body.clone();
            let (_, end) = a.nearest_face([-2.0, 0.0, 3.0].into()).unwrap();
            let mut weld =
                json!({"weld_type":"butt","penetration":"partial","size":{"s":3},"picks":{"groove":[{"body":"A","index":end,"face":[-2, 0, 3]}]}});
            let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
            let groove = s.doc.welds[0].settings.groove.clone();
            // 3 of 6 cut from one plate alone: a bevel with a broad root face, half a Y
            let (named, kind) = if chamfer { ("hy", Kind::BevelBroadRootButt) } else { ("square", Kind::SquareButt) };
            assert_eq!(groove, named);
            // (on the square plates, a depth given with a V's symbol sets that sign by hand)
            let mut symbol = s.doc.welds[0].settings.symbol().unwrap();
            if !chamfer {
                symbol.arrow_side.as_mut().unwrap().kind = Kind::SingleVButt;
            }
            symbol.arrow_side.as_mut().unwrap().groove_depth_mm = Some(3.0);
            weld["replace"] = json!(id);
            let mut given = weld.clone();
            given["symbol"] = serde_json::to_value(&symbol).unwrap();
            s.execute("weld.create", &given).unwrap();
            assert_eq!(s.doc.welds[0].symbol.as_ref(), Some(&symbol));
            if !chamfer {
                // Omitting `symbol` keeps the by-hand V sign and its groove depth.
                s.execute("weld.create", &weld).unwrap();
                assert_eq!(s.doc.welds[0].symbol.as_ref(), Some(&symbol));
                // Clearing the by-hand symbol (`symbol: null`) falls back to the plates' square
                // groove, which cannot hold a groove depth and is refused.
                let mut reset = weld.clone();
                reset["symbol"] = serde_json::Value::Null;
                let refused = s.execute("weld.create", &reset);
                assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("groove depth")), "{refused:?}");
                assert_eq!(s.doc.welds[0].symbol.as_ref(), Some(&symbol));
                continue;
            }
            s.execute("weld.create", &weld).unwrap();
            let mut built = s.doc.welds[0].settings.symbol().unwrap();
            built.arrow_side.as_mut().unwrap().groove_depth_mm = Some(3.0);
            assert_eq!(built.arrow_side.as_ref().unwrap().kind, kind);
            assert_eq!(s.doc.welds[0].symbol, Some(built), "{groove}");
        }
    }

    /// A floating fillet's angle read from a plane or a direction, at a line along x drawn on XY (its
    /// first leg along y): a plane tilted 60 degrees from the sketch, saved as 60 (legs 6: 18 sin 60 x 40
    /// mm³); XZ stands square to it, 90; (0, 1, 1) leans 45. XY (the sketch's own plane), YZ (square to
    /// the line), a direction along the line, an angle given too, both picks, neither, no path: refused.
    #[test]
    fn a_floating_weld_reads_its_angle_from_a_plane_or_direction_w890() {
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let line = s.execute("sketch.line", &json!({"points":[[0, 0], [40, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let path = json!({"sketch":sketch,"curves":line["curves"]});
        let sin: f64 = 60f64.to_radians().det_sin();
        let tilted = json!({"plane":{"origin":[0, 0, 0],"normal":[0, -sin, 0.5]}});
        for (from, angle) in [(tilted.clone(), 60.0), (json!({"plane":"XZ"}), 90.0), (json!({"direction":{"vector":[0, 1, 1]}}), 45.0)] {
            let weld = json!({"weld_type":"fillet","size":{"z":6},"face":"flat","angle_from":from,"path":path});
            let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
            assert_eq!(s.doc.welds.iter().find(|w| w.id == id).unwrap().settings.angle, Some(angle), "{weld}");
            let laid = s.weld_laid_on(id, &s.world_state().unwrap()).unwrap_or_else(|| panic!("{weld}"));
            let (volume, area) = (laid.bodies[0].volume_at(1e-9).unwrap(), 18.0 * angle.to_radians().det_sin());
            assert!((volume - area * 40.0).abs() <= 1e-6 * area * 40.0, "{weld}: volume {volume}");
        }
        for bad in [
            json!({"weld_type":"fillet","size":{"z":6},"path":path,"angle_from":{"plane":"XY"}}),
            json!({"weld_type":"fillet","size":{"z":6},"path":path,"angle_from":{"plane":"YZ"}}),
            json!({"weld_type":"fillet","size":{"z":6},"path":path,"angle_from":{"direction":"X"}}),
            json!({"weld_type":"fillet","size":{"z":6},"path":path,"angle_from":{"direction":"Z"},"angle":60}),
            json!({"weld_type":"fillet","size":{"z":6},"path":path,"angle_from":{"direction":"Z","plane":"XZ"}}),
            json!({"weld_type":"fillet","size":{"z":6},"path":path,"angle_from":{}}),
            json!({"weld_type":"fillet","size":{"z":6},"angle_from":tilted}),
        ] {
            assert!(s.execute("weld.create", &bad).is_err(), "{bad}");
        }
    }

    /// An edge weld on two sketch lines that meet shows the other shape of its corner, as one on parts does.
    #[test]
    fn a_weld_on_a_sketch_has_its_ghost_corner_w493() {
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let lines = s.execute("sketch.line", &json!({"points":[[0, 0], [40, 0], [40, 40]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let path = json!({"sketch":sketch,"curves":lines["curves"]});
        s.execute("weld.create", &json!({"weld_type":"edge","size":{"w":8},"face":"flat","path":path})).unwrap();
        let world = s.world_state().unwrap();
        let ghosts = crate::weld_beads::weld_corner_ghosts(&s.doc.welds[0].settings, &world, &[([40.0, 0.0, 0.0], "wrapped")]);
        assert_eq!(ghosts.len(), 1);
    }

    /// W639: an edge weld given by its width alone has no number on its symbol, and the reply says so; with s 3 the symbol
    /// has 3 (ISO 2553:2019 5.10) and nothing is said.
    #[test]
    fn an_edge_weld_with_only_its_width_is_told_to_have_no_number_w639() {
        use solidcraft_feature_weld::symbol_drawing::Size;
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let line = s.execute("sketch.line", &json!({"points":[[0, 0], [40, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        for (size, number) in [(json!({"w":8}), None), (json!({"w":8,"s":3}), Some(Size::Nominal(3.0)))] {
            let path = json!({"sketch":sketch,"curves":line["curves"]});
            let made = s.execute("weld.create", &json!({"weld_type":"edge","size":size,"face":"flat","path":path})).unwrap();
            let told = made["notes"].as_array().is_some_and(|notes| notes.iter().any(|n| n.as_str().is_some_and(|n| n.contains("size s"))));
            assert_eq!(told, number.is_none(), "{made}");
            let weld = s.doc.welds.iter().find(|w| Some(w.id) == made["id"].as_u64()).unwrap();
            assert_eq!(weld.symbol.as_ref().unwrap().arrow_side.as_ref().unwrap().size, number);
            s.execute("weld.delete", &json!({"id":made["id"]})).unwrap();
        }
    }

    /// W639: a weld replaced without its root reinforcement named keeps it while its root stays melt-through.
    #[test]
    fn a_replaced_weld_keeps_its_root_reinforcement_w639() {
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let line = s.execute("sketch.line", &json!({"points":[[0, 0], [40, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let mut weld = json!({"weld_type":"butt","groove":"v","size":{"t":6},"root":"melt_through","root_height":1.5,
            "path":{"sketch":sketch,"curves":line["curves"]}});
        weld["replace"] = s.execute("weld.create", &weld).unwrap()["id"].clone();
        weld.as_object_mut().unwrap().remove("root_height");
        for (root, height) in [("melt_through", Some(1.5)), ("as_welded", None)] {
            weld["root"] = json!(root);
            s.execute("weld.create", &weld).unwrap();
            assert_eq!(s.doc.welds[0].settings.root_height, height, "{root}");
        }
    }

    /// W878: a weld replaced without its root insert named, as the Weld panel does, keeps it with its note; `null` takes
    /// it off, and so does a joint that cannot have one.
    #[test]
    fn a_replaced_weld_keeps_its_root_insert_w878() {
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let line = s.execute("sketch.line", &json!({"points":[[0, 0], [40, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let weld = json!({"weld_type":"butt","groove":"v","size":{"t":6},"root_insert":"consumable","root_insert_note":"3 mm 308L",
            "path":{"sketch":sketch,"curves":line["curves"]}});
        let id = s.execute("weld.create", &weld).unwrap()["id"].clone();
        let mut again = weld.clone();
        again["replace"] = id;
        again.as_object_mut().unwrap().retain(|key, _| !key.starts_with("root_insert"));
        let has = |s: &Session| (s.doc.welds[0].settings.root_insert.clone(), s.doc.welds[0].settings.root_insert_note.clone());
        s.execute("weld.create", &again).unwrap();
        assert_eq!(has(&s), (Some("consumable".into()), Some("3 mm 308L".into())));
        assert_eq!(s.doc.welds[0].symbol.as_ref().unwrap().tail.as_deref(), Some("consumable insert 3 mm 308L"));
        // (an X on a sketch is welded on both faces: no insert there)
        let mut double = again.clone();
        double["groove"] = json!("x");
        s.execute("weld.create", &double).unwrap();
        assert_eq!(has(&s), (None, None));
        s.execute("edit.undo", &json!({})).unwrap();
        again["root_insert"] = json!(null);
        s.execute("weld.create", &again).unwrap();
        assert_eq!(has(&s), (None, None));
    }

    /// W89: tacks at points of a sketch with no curve named stand on its plane, along its x axis: two
    /// 10 long at (10, 20) and (40, 20), half ellipsoids ½ · 4/3 π · 5 · r², r a tack's radius 3√2.
    /// Beside a curve named they stand on it. A point off the sketch's plane, no point, and a pitch
    /// with no curve are refused. A contour's layer with a row width is bead rows, under the smooth
    /// 20 · 10 · 2 = 400.
    #[test]
    fn weld_floating_tacks_at_sketch_points_and_rows() {
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let line = s.execute("sketch.line", &json!({"points":[[0, 50], [40, 50]]})).unwrap();
        s.execute("sketch.line", &json!({"points":[[0, 0], [20, 0], [20, 10], [0, 10], [0, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let tacks = |path: serde_json::Value, points: &[[f64; 3]]| {
            let points: Vec<_> = points.iter().map(|p| json!({"point":p})).collect();
            json!({"weld_type":"tack","tack_mode":"points","size":{"l":10},"path":path,"picks":{"point":points}})
        };
        let mut beads = |weld: serde_json::Value| -> Vec<(f64, [f64; 4])> {
            let id = s.execute("weld.create", &weld).unwrap_or_else(|e| panic!("{weld}: {e}"))["id"].as_u64().unwrap();
            let number = s.doc.welds.iter().find(|w| w.id == id).unwrap().number;
            let shown = s.with_weld_beads(s.world_state().unwrap());
            let beads = shown.bodies.iter().filter(|b| b.name.starts_with(&format!("W{number} ")));
            beads
                .map(|b| {
                    let bounds = b.body.exact_bounds().unwrap();
                    (b.body.volume_at(1e-9).unwrap(), [bounds.min.x, bounds.max.x, bounds.min.z, bounds.max.z])
                })
                .collect()
        };
        let dome = 0.5 * 4.0 / 3.0 * std::f64::consts::PI * 5.0 * 18.0;
        let stands = |got: &[(f64, [f64; 4])], from: &[f64]| {
            got.len() == from.len()
                && got.iter().zip(from).all(|((v, [x0, x1, z0, _]), from)| {
                    (v - dome).abs() < 1e-6 * dome && (x0 - from).abs() < 1e-3 && (x1 - from - 10.0).abs() < 1e-3 && *z0 > -1e-9
                })
        };
        let alone = json!({"sketch":sketch});
        let got = beads(tacks(alone.clone(), &[[10.0, 20.0, 0.0], [40.0, 20.0, 0.0]]));
        assert!(stands(&got, &[5.0, 35.0]), "on the sketch alone: {got:?}");
        let got = beads(tacks(json!({"sketch":sketch,"curves":line["curves"]}), &[[20.0, 50.0, 0.0]]));
        assert!(stands(&got, &[15.0]), "on the line: {got:?}");
        let got = beads(json!({"weld_type":"surfacing","size":{"t":2,"w":5},"path":{"sketch":sketch,"profiles":[0]}}));
        assert!(matches!(got[..], [(v, [_, _, z0, z1])] if v > 200.0 && v < 400.0 && z0.abs() < 1e-6 && (z1 - 2.0).abs() < 1e-6), "rows: {got:?}");
        let pitched = json!({"weld_type":"tack","path":alone});
        for bad in [tacks(alone.clone(), &[[10.0, 20.0, 5.0]]), tacks(alone.clone(), &[]), pitched] {
            assert!(s.execute("weld.create", &bad).is_err(), "{bad}");
        }
    }

    /// W89: a tack 10 long at a sketch's point goes with it from x = 10 to 40, its bead from 5 before the point; one at a point
    /// drawn in space stands there. A spot on two sheets goes with its point from x = 60 to 70, and is edited from there.
    #[test]
    fn tacks_and_spots_go_with_their_sketch_point_w933b() {
        let mut s = Session::default();
        let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        for (name, z) in [("Low", -2), ("Top", -1)] {
            run(&mut s, "solid.box", json!({"length":80,"width":40,"height":1,"corner":[0,0,z],"operation":"new","body_name":name}));
        }
        let sketch = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.point", json!({"point":[10,20],"id":"tack"}));
        run(&mut s, "sketch.point", json!({"point":[60,20],"id":"spot"}));
        run(&mut s, "sketch.finish", json!({}));
        let space = run(&mut s, "sketch.create3d", json!({}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.point3d", json!({"point":[10,30,5]}));
        run(&mut s, "sketch.finish", json!({}));
        let tack = |sketch: u64, p: [f64; 3]| json!({"weld_type":"tack","tack_mode":"points","size":{"l":10},"path":{"sketch":sketch},"picks":{"point":[{"point":p}]}});
        run(&mut s, "weld.create", tack(sketch, [10.0, 20.0, 0.0]));
        run(&mut s, "weld.create", tack(space, [10.0, 30.0, 5.0]));
        run(&mut s, "weld.create", json!({"weld_type":"spot","size":{"d":5},"picks":{"point":[{"point":[60,20,0]}]}}));
        let lows = |s: &Session| -> Vec<[f64; 2]> {
            let shown = s.with_weld_beads(s.world_state().unwrap());
            let low = |n: u32| {
                let beads = shown.bodies.iter().filter(|b| b.name.starts_with(&format!("W{n} "))).map(|b| b.body.exact_bounds().unwrap().min);
                beads.fold([f64::INFINITY; 2], |low, p| [low[0].min(p.x), low[1].min(p.z)])
            };
            s.doc.welds.iter().map(|w| low(w.number)).collect()
        };
        let near = |got: [f64; 2], x: f64, z: f64| (got[0] - x).abs() < 1e-3 && got[1] > z - 1e-3;
        let before = lows(&s);
        assert!(near(before[0], 5.0, 0.0) && near(before[1], 5.0, 5.0), "{before:?}");
        run(&mut s, "sketch.edit", json!({"sketch":sketch}));
        run(&mut s, "sketch.drag", json!({"entity":"tack","from":[10,20],"to":[40,20]}));
        run(&mut s, "sketch.drag", json!({"entity":"spot","from":[60,20],"to":[70,20]}));
        run(&mut s, "sketch.finish", json!({}));
        let after = lows(&s);
        assert!(near(after[0], 35.0, 0.0) && near(after[1], 5.0, 5.0), "{after:?}");
        assert!((after[2][0] - before[2][0] - 10.0).abs() < 1e-3, "the spot: {before:?} {after:?}");
        let (now, gone) = s.weld_to_edit(s.doc.welds[2].id).unwrap();
        let at = now.picks["point"][0].point.unwrap();
        assert!(gone.is_empty() && (at[0] - 70.0).abs() < 1e-3 && (at[1] - 20.0).abs() < 1e-3, "{at:?}");
    }

    /// W89: one weld of two tacks 10 long at points of two sketches: one on XY stands up from z = 0, the other's sketch is on XZ, and it
    /// stands out from y = 0 to one side, its middle at the height of its point. The corners of a seam on two sheets go with their
    /// sketch points, 60 along x to 70.
    #[test]
    fn tacks_in_two_planes_and_seam_corners_at_sketch_points_w979zzm() {
        let mut s = Session::default();
        let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        let flat = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.point", json!({"point":[10,20],"id":"low"}));
        run(&mut s, "sketch.point", json!({"point":[20,30],"id":"from"}));
        run(&mut s, "sketch.point", json!({"point":[60,30],"id":"to"}));
        run(&mut s, "sketch.finish", json!({}));
        let upright = run(&mut s, "sketch.create", json!({"plane":"XZ"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.point", json!({"point":[60,30],"id":"high"}));
        run(&mut s, "sketch.finish", json!({}));
        let high = solidcraft_doc::construct::sketch_point_position(&s.world_state().unwrap(), upright, "high").unwrap();
        let points = json!([{"point":[10,20,0]},{"point":[high.x, high.y, high.z]}]);
        run(&mut s, "weld.create", json!({"weld_type":"tack","tack_mode":"points","size":{"l":10},"path":{"sketch":flat},"picks":{"point":points}}));
        let shown = s.with_weld_beads(s.world_state().unwrap());
        let room = |x: f64| {
            let beads = shown.bodies.iter().filter(|b| b.name.starts_with("W1 ")).map(|b| b.body.exact_bounds().unwrap());
            beads.filter(|b| (b.min.x - (x - 5.0)).abs() < 1e-3).map(|b| (b.min, b.max)).next().unwrap()
        };
        let ((a, b), (c, d)) = (room(10.0), room(high.x));
        assert!(a.z.abs() < 1e-3 && b.z > 0.1 && (a.y + b.y - 40.0).abs() < 1e-3, "{a} {b}");
        assert!((c.z + d.z - 2.0 * high.z).abs() < 1e-3 && c.y.abs().min(d.y.abs()) < 1e-3 && d.y - c.y > 0.1, "{c} {d}");

        for (name, z) in [("Low", -2), ("Top", -1)] {
            run(&mut s, "solid.box", json!({"length":80,"width":40,"height":1,"corner":[0,0,z],"operation":"new","body_name":name}));
        }
        let (_, top) = s.world_state().unwrap().body("Top").unwrap().body.nearest_face([20.0, 30.0, 0.0].into()).unwrap();
        let line = json!([{"body":"Top","index":top,"face":[20,30,0]},{"body":"Top","index":top,"face":[60,30,0]}]);
        let seam = run(&mut s, "weld.create", json!({"weld_type":"seam","size":{"w":4},"picks":{"line":line}}))["id"].as_u64().unwrap();
        run(&mut s, "sketch.edit", json!({"sketch":flat}));
        run(&mut s, "sketch.drag", json!({"entity":"to","from":[60,30],"to":[70,30]}));
        run(&mut s, "sketch.finish", json!({}));
        let (now, gone) = s.weld_to_edit(seam).unwrap();
        let ends: Vec<[f64; 3]> = now.picks["line"].iter().filter_map(|p| p.face.or(p.point)).collect();
        assert!(gone.is_empty() && (ends[0][0] - 20.0).abs() < 1e-3 && (ends[1][0] - 70.0).abs() < 1e-3, "{ends:?}");
    }

    /// A floating weld laid in lengths and round a contour (T79): From/To 20 long and two lengths
    /// of 10 of a fillet 18 mm² in section along 40 mm; a contour of 20 by 10 picked whole, filled
    /// 2 thick by a surfacing weld and welded round inside by a fillet of legs 3 (4.5 mm² × 60,
    /// less 3³/3 where the corners overlap), saved by the curves round it. A double V's symbol is on
    /// both sides with its gap and angle. A contour that is not there is refused.
    #[test]
    fn weld_floating_in_lengths_and_round_a_contour() {
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let line = s.execute("sketch.line", &json!({"points":[[0, 50], [40, 50]]})).unwrap();
        s.execute("sketch.line", &json!({"points":[[0, 0], [20, 0], [20, 10], [0, 10], [0, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let along = json!({"sketch":sketch,"curves":line["curves"]});
        let contour = json!({"sketch":sketch,"profiles":[0]});
        let mut volumes = |weld: serde_json::Value| -> Vec<f64> {
            let id = s.execute("weld.create", &weld).unwrap_or_else(|e| panic!("{weld}: {e}"))["id"].as_u64().unwrap();
            // (each as laid alone: they lie on one line, and drawn share their metal, W591)
            let laid = s.weld_laid_on(id, &s.world_state().unwrap()).unwrap();
            laid.bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).collect()
        };
        let near = |got: &[f64], want: &[f64]| got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 1e-6 * b);
        let fillet = |more: serde_json::Value| {
            let mut weld = json!({"weld_type":"fillet","size":{"z":6},"face":"flat","path":along});
            weld.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            weld
        };
        let got = volumes(fillet(json!({"extent":[5, 20]})));
        assert!(near(&got, &[360.0]), "From/To: {got:?}");
        let got = volumes(fillet(json!({"spans":{"count":2,"length_mm":10,"pitch_mm":30}})));
        assert!(near(&got, &[180.0, 180.0]), "two lengths: {got:?}");
        let got = volumes(fillet(json!({"ends":"tapered"})));
        assert!(near(&got, &[720.0 - 2.0 * 18.0 * 8f64.sqrt()]), "tapered ends: {got:?}");
        let got = volumes(json!({"weld_type":"surfacing","size":{"t":2},"path":contour}));
        assert!(near(&got, &[400.0]), "the contour filled: {got:?}");
        let got = volumes(json!({"weld_type":"fillet","size":{"z":3},"face":"flat","path":contour}));
        assert!(near(&got, &[270.0 - 4.0 * 9.0]), "round the contour: {got:?}");
        assert_eq!(volumes(json!({"weld_type":"butt","groove":"x","size":{"t":20},"root_gap":3,"path":along})).len(), 2);
        let saved = s.doc.welds.iter().rev().nth(1).and_then(|w| w.settings.path.clone()).unwrap();
        assert!(saved.curves.is_empty() && matches!(saved.contours.as_slice(), [one] if one.len() == 4), "{saved:?}");
        let symbol = s.doc.welds.last().unwrap().symbol.clone().unwrap();
        assert_eq!(symbol.arrow_side, symbol.other_side, "a double V welded from both faces");
        assert_eq!(symbol.arrow_side.map(|side| (side.gap_mm, side.angle_deg)), Some((Some(3.0), Some(50.0))));
        for bad in [json!({"sketch":sketch,"profiles":[7]}), json!({"sketch":sketch}), json!({"sketch":sketch,"contours":[[]]})] {
            assert!(s.execute("weld.create", &json!({"weld_type":"surfacing","size":{"t":2},"path":bad})).is_err(), "{bad}");
        }
    }

    /// B27-U5: sketch curves that do not meet, picked for one floating weld, are each welded. A
    /// rectangle 150 × 110 with a circle of 40 in it, legs 6 flat (18 mm²): inside the rectangle
    /// 18 · 520, less 6³/3 at each corner; inside the circle a ring whose section's middle is 6 / 3 in
    /// from radius 20 (Pappus), 18 · 36 π. Two lines 80 long apart from each other, and three 40 long
    /// from one point: two of those are one path, the third its own. Curves that do not meet are a weld
    /// each, by command too (his ruling, 19 Dec): two, two, and one for the three lines. By runs the
    /// lines apart are two welds, an end on the middle of a line and two lines crossing one, a contour
    /// and the circle in it two. A layer on an outline and the one in it is refused, on two beside each
    /// other laid on both.
    #[test]
    fn weld_floating_along_curves_that_do_not_meet() {
        use solidcraft_doc::weld_path::{PathPick, connected_runs};
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let mut drawn = |command: &str, shape: serde_json::Value| -> Vec<String> {
            let made = s.execute(command, &shape).unwrap_or_else(|e| panic!("{shape}: {e}"));
            serde_json::from_value(made["curves"].clone()).unwrap()
        };
        let outline = drawn("sketch.line", json!({"points":[[0, 0], [150, 0], [150, 110], [0, 110]],"closed":true}));
        let circle = drawn("sketch.circle.center", json!({"center":[75, 55],"diameter":40}));
        let one = drawn("sketch.line", json!({"points":[[0, -60], [80, -60]]}));
        let two = drawn("sketch.line", json!({"points":[[0, -160], [80, -160]]}));
        let on_one = drawn("sketch.line", json!({"points":[[40, -60], [40, -100]]}));
        let across_two = drawn("sketch.line", json!({"points":[[60, -140], [60, -180]]}));
        let star: Vec<String> =
            [[340, 0], [260, 0], [300, 40]].iter().flat_map(|end| drawn("sketch.line", json!({"points":[[300, 0], end]}))).collect();
        let far = drawn("sketch.line", json!({"points":[[400, 0], [420, 0], [420, 10], [400, 10]],"closed":true}));
        s.execute("sketch.finish", &json!({})).unwrap();
        let mut volumes = |weld: serde_json::Value| -> std::result::Result<Vec<f64>, String> {
            let made = s.execute("weld.create", &weld).map_err(|e| e.to_string())?;
            let ids: Vec<u64> = serde_json::from_value(made.get("all").cloned().unwrap_or_else(|| json!([made["id"]]))).unwrap();
            // (each as laid alone: the layer lies over the fillet on its outline, W591)
            let world = s.world_state().unwrap();
            Ok(ids.iter().flat_map(|&id| s.weld_laid_on(id, &world).unwrap().bodies).map(|b| b.volume_at(1e-9).unwrap()).collect())
        };
        let mut fillet = |curves: Vec<&String>| {
            volumes(json!({"weld_type":"fillet","size":{"z":6},"face":"flat","path":{"sketch":sketch,"curves":curves}})).unwrap()
        };
        let near = |got: &[f64], want: &[f64]| got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 1e-6 * b);
        let got = fillet(outline.iter().chain(&circle).collect());
        assert!(near(&got, &[18.0 * 520.0 - 4.0 * 72.0, 18.0 * 36.0 * std::f64::consts::PI]), "an outline and a circle: {got:?}");
        let got = fillet(one.iter().chain(&two).collect());
        assert!(near(&got, &[1440.0, 1440.0]), "two lines apart: {got:?}");
        let got = fillet(star.iter().collect());
        assert!(near(&[got.iter().sum()], &[2160.0]), "three lines from one point: {got:?}");
        let mut layer = |curves: Vec<&String>| volumes(json!({"weld_type":"surfacing","size":{"t":2},"path":{"sketch":sketch,"curves":curves}}));
        let got = layer(outline.iter().chain(&far).collect()).unwrap();
        assert!(near(&got, &[2.0 * 150.0 * 110.0, 2.0 * 20.0 * 10.0]), "two outlines filled: {got:?}");
        assert!(layer(outline.iter().chain(&circle).collect()).is_err_and(|why| why.contains("contour")));
        assert_eq!(s.doc.welds.len(), 2 + 2 + 1 + 1, "a weld per run, and one layer");

        let state = s.world_state().unwrap();
        let runs = |picks: Vec<PathPick>| connected_runs(&state, &picks.into_iter().map(|pick| (sketch, pick)).collect::<Vec<_>>());
        let curve = |ids: &[String]| PathPick::Curve(ids[0].clone());
        assert_eq!(runs(vec![curve(&one), curve(&two)]), [[0], [1]]);
        assert_eq!(runs(vec![curve(&one), curve(&two), curve(&on_one), curve(&across_two)]), [[0, 2], [1, 3]]);
        let ring = state.sketch(sketch).unwrap().profiles.iter().position(|p| outline.iter().all(|id| p.outer_curves.contains(id))).unwrap();
        assert_eq!(runs(vec![PathPick::Contour(ring), curve(&circle), curve(&outline)]), [vec![0, 2], vec![1]]);
    }

    /// A weld along a sketch is laid on one side: another weld, or the same one, asked for on its
    /// other side is refused, naming the key, and nothing is saved. Each side as a weld of its own
    /// builds, and so does a double groove, which is prepared from both faces. An older design that
    /// saved such a weld still opens, and its arrow side still builds.
    #[test]
    fn weld_floating_refuses_the_other_side_it_does_not_build() {
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let line = s.execute("sketch.line", &json!({"points":[[0, 0], [100, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let path = json!({"sketch":sketch,"curves":line["curves"]});
        let vee = json!({"weld_type":"butt","groove":"v"});
        let one_side = "a weld along a sketch is built on one side only";
        for (weld, key, why) in [
            (json!({"weld_type":"butt","groove":"bevel","size":{"t":12},"both_sides":true,"other_side":vee}), "`other_side`", one_side),
            (json!({"weld_type":"butt","groove":"bevel","size":{"t":12},"other_side":vee}), "`other_side`", one_side),
            (json!({"weld_type":"butt","groove":"bevel","size":{"t":12},"both_sides":true}), "`both_sides`", one_side),
            (json!({"weld_type":"fillet","size":{"z":5},"both_sides":true}), "`both_sides`", one_side),
            (json!({"weld_type":"seam","size":{"w":4},"both_sides":true,"other_side":vee}), "`other_side`", "a seam weld along a sketch"),
            (
                json!({"weld_type":"butt","groove":"x","size":{"t":12},"both_sides":true,"other_side":vee}),
                "`other_side`",
                "a groove x along a sketch",
            ),
        ] {
            let mut weld = weld;
            weld["path"] = path.clone();
            let before = s.doc.clone();
            let error = s.execute("weld.create", &weld).err().unwrap_or_else(|| panic!("taken: {weld}")).to_string();
            assert!(error.contains(&format!("{key}: {why}")), "{weld}: {error}");
            assert_eq!(s.doc, before, "{weld}");
        }
        for weld in [
            json!({"weld_type":"fillet","size":{"z":5},"path":path}),
            json!({"weld_type":"fillet","size":{"z":5},"side":"other","path":path}),
            json!({"weld_type":"butt","groove":"x","size":{"t":20},"both_sides":true,"path":path}),
        ] {
            s.execute("weld.create", &weld).unwrap_or_else(|e| panic!("{weld}: {e}"));
        }
        assert_eq!(s.weld_beads().len(), 4, "a fillet each side and the double V's two halves");
        // the bevel with its V as an older version saved it
        let bevel = json!({"weld_type":"butt","groove":"bevel","size":{"t":12},"path":path});
        s.execute("weld.create", &bevel).unwrap();
        let last = s.doc.welds.len() - 1;
        let old = &mut s.doc_mut().welds[last].settings;
        old.other_side = Some(solidcraft_doc::weld::WeldOtherSide { groove: "v".into(), ..solidcraft_doc::weld::WeldOtherSide::of(old) });
        old.both_sides = true;
        let back = solidcraft_doc::format::read(&serde_json::to_string(&s.doc).unwrap()).unwrap();
        assert_eq!(back.welds, s.doc.welds);
        let mut opened = Session::new(back);
        assert_eq!(opened.execute("weld.status", &json!({})).unwrap()["welds"][last]["status"], "built");
        // a new colour alone builds nothing, so it is taken; another size is refused
        opened.weld_beads();
        let mut edit = serde_json::to_value(&opened.doc.welds[last].settings).unwrap();
        (edit["replace"], edit["bead_colour"]) = (json!(opened.doc.welds[last].id), json!([200, 10, 10]));
        opened.execute("weld.create", &edit).unwrap();
        assert_eq!(opened.doc.welds[last].settings.bead_colour, Some([200, 10, 10]));
        edit["size"]["t"] = json!(10);
        assert!(opened.execute("weld.create", &edit).unwrap_err().to_string().contains(one_side));
    }

    /// A seam clicked at the ends of a guide sketch's line follows the line, and so is one weld along
    /// a sketch: another weld asked for on its other side is refused, though no path was given.
    #[test]
    fn weld_seam_clicked_on_a_guide_sketch_refuses_the_other_side_it_does_not_build() {
        let mut s = Session::default();
        for (name, z) in [("Lower", -4), ("Upper", -2)] {
            let sheet = json!({"length":60,"width":40,"height":2,"corner":[-30,-20,z],"operation":"new","body_name":name});
            s.execute("solid.box", &sheet).unwrap();
        }
        s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
        s.execute("sketch.line", &json!({"points":[[-15, 0], [15, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let state = s.model.state();
        let top = state.body("Upper").unwrap().body.face_hits_by_ray([0.0, 0.0, 10.0], [0.0, 0.0, -1.0]).unwrap()[0].face;
        let click = |x: f64| json!({"face":[x, 0, 0],"body":"Upper","index":top});
        let mut seam = json!({"weld_type":"seam","size":{"w":4},"both_sides":true,"picks":{"line":[click(-15.0), click(15.0)]}});
        seam["other_side"] = json!({"weld_type":"butt","groove":"v"});
        let error = s.execute("weld.create", &seam).unwrap_err().to_string();
        assert!(error.contains("`other_side`: a seam weld along a sketch"), "{error}");
        assert!(s.doc.welds.is_empty());
        seam.as_object_mut().unwrap().remove("other_side");
        s.execute("weld.create", &seam).unwrap();
        assert!(s.doc.welds[0].settings.path.is_some(), "the clicks give the line as its path");
    }

    /// FO44: Tangent Chain on an edge picked by command. A block 40 × 20 × 10 rounded 5 at its
    /// upright edge at (40, 0): the top's front edge brings the round's top arc and the right
    /// side's top edge (a square corner ends the chain), each once; again, nothing more; off,
    /// nothing.
    #[test]
    fn weld_tangentchain_brings_the_edges_running_on() {
        use solidcraft_doc::weld::{WeldPick, WeldSettings};
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":40,"width":20,"height":10,"body_name":"B"})).unwrap();
        s.execute("solid.fillet", &json!({"edges":[[40, 0, 5]],"radius":5})).unwrap();
        let state = s.world_state().unwrap();
        let block = &state.bodies.iter().find(|b| b.body.face_count() == 7).unwrap();
        let edge_at = |p: [f64; 3]| block.body.nearest_edge(p.into(), 1e-6).unwrap().unwrap().0;
        let (front, side) = (edge_at([20.0, 0.0, 10.0]), edge_at([40.0, 12.0, 10.0]));
        let pick = WeldPick {
            point: None,
            edge: Some([20.0, 0.0, 10.0]),
            face: None,
            body: Some(block.name.clone()),
            index: Some(front),
            name: None,
            from_edges: None,
            source: None,
        };
        let mut settings = WeldSettings { tangent_chain: true, ..WeldSettings::default() };
        settings.picks.insert("line".into(), vec![pick.clone()]);
        solidcraft_doc::weld_path::chain_edge_picks(&mut settings, &state);
        let indices = |s: &WeldSettings| s.picks["line"].iter().map(|p| p.index.unwrap()).collect::<Vec<_>>();
        let got = indices(&settings);
        assert!(got.len() == 3 && got[0] == front && got.contains(&side), "{got:?}");
        solidcraft_doc::weld_path::chain_edge_picks(&mut settings, &state);
        assert_eq!(indices(&settings), got, "taken once");
        let mut off = WeldSettings::default();
        off.picks.insert("line".into(), vec![pick]);
        solidcraft_doc::weld_path::chain_edge_picks(&mut off, &state);
        assert_eq!(indices(&off), [front], "off: the pick alone");
    }

    /// B3-11, B47-U4: Tangent Chain on picked faces. A block 40 × 20 × 10 on a plate, rounded 5 at its
    /// upright edge at (40, 0), legs 3 flat (4.5 mm²). Its front face, with the plate or alone, goes
    /// on round the corner as its foot edge does: 35 + 15 straight and a quarter turn at radius
    /// 5 + 3 / 3 (Pappus), 4.5 · (50 + 6 π / 2) = 267.41. Off: the front alone, 4.5 · 35 = 157.5.
    #[test]
    fn weld_tangentchain_on_faces_goes_round_the_foot() {
        // each weld on a fresh design, so two on one joint are not refused as one place
        let volume = |plate: bool, chain: bool| -> f64 {
            let mut s = Session::default();
            for (name, corner, size) in [("Plate", [-20, -20, -5], [80, 60, 5]), ("Block", [0, 0, 0], [40, 20, 10])] {
                let [length, width, height] = size;
                let mut solid = json!({"corner":corner,"length":length,"width":width,"height":height,"body_name":name});
                (solid["operation"], solid["touching"]) = (json!("new_body"), json!("separate"));
                s.execute("solid.box", &solid).unwrap();
            }
            s.execute("solid.fillet", &json!({"body":"Block","edges":[[40, 0, 5]],"radius":5})).unwrap();
            let state = s.world_state().unwrap();
            let face = |name: &str, p: [f64; 3]| {
                let index = state.body(name).unwrap().body.face_within(p.into(), 1e-6).unwrap().unwrap();
                json!({"face":p,"body":name,"index":index})
            };
            let mut line = vec![face("Block", [17.5, 0.0, 5.0])];
            if plate {
                line.push(face("Plate", [-10.0, -10.0, 0.0]));
            }
            let weld = json!({"weld_type":"fillet","size":{"z":3},"face":"flat","tangent_chain":chain,"picks":{"line":line}});
            s.execute("weld.create", &weld).unwrap();
            let shown = s.with_weld_beads(s.world_state().unwrap());
            shown.bodies.iter().filter(|b| b.name.starts_with("W1")).map(|b| b.body.volume_at(1e-6).unwrap()).sum()
        };
        let round = 4.5 * (50.0 + 6.0 * std::f64::consts::FRAC_PI_2);
        for (plate, chain, want) in [(true, true, round), (false, true, round), (true, false, 157.5)] {
            let got = volume(plate, chain);
            assert!((got - want).abs() <= 1e-3 * want, "plate {plate}, chain {chain}: {got}, by hand {want}");
        }
    }

    /// Tangent Chain past another part: the block and plate of the test above, legs 3 flat (4.5 mm²), a rib 10 high against
    /// the block. All along its side (y 5 to 20) it covers that edge: the front clicked brings the round corner alone,
    /// 4.5 · (35 + 6 π / 2) = 199.91. On x 15 to 20 of the front it covers that edge's middle: the side clicked brings the
    /// corner and the front, bare under the rib, 4.5 · (15 + 6 π / 2 + 35 - 5) = 244.91.
    #[test]
    fn weld_tangentchain_leaves_out_what_another_part_covers() {
        let round = 6.0 * std::f64::consts::FRAC_PI_2;
        let cases = [
            ([40, 5, 0], [20, 15, 10], [17.5, 0.0, 0.0], 2, 4.5 * (35.0 + round)),
            ([15, -10, 0], [5, 10, 10], [40.0, 12.5, 0.0], 3, 4.5 * (45.0 + round)),
        ];
        for (corner, size, click, picks, want) in cases {
            let mut s = Session::default();
            for (name, corner, size) in [("Rib", corner, size), ("Plate", [-20, -20, -5], [100, 60, 5]), ("Block", [0, 0, 0], [40, 20, 10])] {
                let [length, width, height] = size;
                let mut solid = json!({"corner":corner,"length":length,"width":width,"height":height,"body_name":name});
                (solid["operation"], solid["touching"]) = (json!("new_body"), json!("separate"));
                s.execute("solid.box", &solid).unwrap();
            }
            s.execute("solid.fillet", &json!({"body":"Block","edges":[[40, 0, 5]],"radius":5})).unwrap();
            let state = s.world_state().unwrap();
            let index = state.body("Block").unwrap().body.nearest_edge(click.into(), 1e-6).unwrap().unwrap().0;
            let line = json!([{"edge":click,"body":"Block","index":index}]);
            let weld = json!({"weld_type":"fillet","size":{"z":3},"face":"flat","tangent_chain":true,"picks":{"line":line}});
            s.execute("weld.create", &weld).unwrap();
            assert_eq!(s.doc.welds[0].settings.picks["line"].len(), picks, "rib at {corner:?}: the edges with an open stretch");
            let shown = s.with_weld_beads(s.world_state().unwrap());
            let got: f64 = shown.bodies.iter().filter(|b| b.name.starts_with("W1")).map(|b| b.body.volume_at(1e-6).unwrap()).sum();
            assert!((got - want).abs() <= 1e-3 * want, "rib at {corner:?}: {got}, by hand {want}");
        }
    }

    /// An edited weld keeps its beads only while they are its own: with Tangent Chain turned on for
    /// the same pick it is built again round the whole foot, as a new weld with the chain on is,
    /// and sizes each too close to the last to build again never add up. A 40 mm post with 5 mm
    /// rounds on a plate, one foot edge picked, flat fillets of legs 4: the straight edge is
    /// 8 · 30, and round the foot 8 · 120 more straight and a triangle of area 8 turned about the
    /// rounds' axes at 5 + 4 / 3.
    #[test]
    fn weld_edited_with_its_chain_or_size_is_not_the_bead_it_had() {
        let post = || {
            let mut s = Session::default();
            for (name, corner, size) in [("Base", [-60, -60, -8], [120, 120, 8]), ("Post", [-20, -20, 0], [40, 40, 30])] {
                let [length, width, height] = size;
                s.execute("solid.box", &json!({"length":length,"width":width,"height":height,"corner":corner,"operation":"new","body_name":name}))
                    .unwrap();
            }
            s.execute("solid.fillet", &json!({"body":"Post","edges":[[20, 20, 15], [-20, 20, 15], [-20, -20, 15], [20, -20, 15]],"radius":5}))
                .unwrap();
            s
        };
        let weld = |s: &mut Session, more: serde_json::Value| {
            let foot = [20.0, 0.0, 0.0];
            let index = s.world_state().unwrap().body("Post").unwrap().body.nearest_edge(foot.into(), 1e-6).unwrap().unwrap().0;
            let mut p = json!({"weld_type":"fillet","size":{"z":4},"face":"flat","picks":{"line":[{"edge":foot,"body":"Post","index":index}]}});
            for (key, value) in more.as_object().unwrap() {
                p[key.as_str()] = value.clone();
            }
            s.execute("weld.create", &p).unwrap();
        };
        let beads = |s: &Session| -> (f64, Vec<usize>) {
            let world = s.with_weld_beads(s.world_state().unwrap());
            let beads: Vec<_> = world.bodies.iter().filter(|b| s.weld_of_body(&b.name).is_some()).collect();
            (beads.iter().map(|b| b.body.volume_at(1e-9).unwrap()).sum(), beads.iter().map(|b| b.body.solid_id()).collect())
        };
        let round = 8.0 * 120.0 + std::f64::consts::TAU * (5.0 + 4.0 / 3.0) * 8.0;
        let mut fresh = post();
        weld(&mut fresh, json!({"tangent_chain":true}));
        let whole = beads(&fresh).0;
        assert!((whole - round).abs() < 1e-3 * round, "{whole} for {round}");

        let mut s = post();
        weld(&mut s, json!({}));
        let id = s.doc.welds[0].id;
        let short = beads(&s);
        assert!((short.0 - 240.0).abs() < 1e-6, "{}", short.0);
        weld(&mut s, json!({"replace":id,"tangent_chain":true}));
        let chained = beads(&s);
        assert!((chained.0 - whole).abs() < 1e-6, "{} for {whole}", chained.0);
        assert_eq!(s.doc.welds[0].settings.picks["line"].len(), 8, "four sides and four rounds");
        // its colour alone: the same beads
        weld(&mut s, json!({"replace":id,"tangent_chain":true,"bead_colour":[200, 30, 30]}));
        assert_eq!(beads(&s).1, chained.1, "not built again");
        assert!(s.doc.welds[0].settings.bead_colour.is_some());

        // forty edits of 0.00009 mm are one of 0.0036 mm
        for n in 1..=40 {
            weld(&mut s, json!({"replace":id,"tangent_chain":true,"size":{"z":4.0 + 0.00009 * f64::from(n)}}));
        }
        let saved = s.doc.welds[0].settings.size["z"];
        assert!((saved - 4.0036).abs() <= 1e-4, "{saved}");
        let mut again = post();
        weld(&mut again, json!({"tangent_chain":true,"size":{"z":saved}}));
        let (edited, new) = (beads(&s).0, beads(&again).0);
        assert!((edited - new).abs() < 1e-6 && edited > chained.0, "{edited} for {new}");
    }

    /// FP06, FP30: Tangent Chain on a floating weld given by command, one curve named: a line 40
    /// long, a quarter arc of radius 40 turning left and a line 40 long, tangent end to end. From
    /// the arc or from a line the fillet of legs 6 takes all three, 18 · (80 + 38 π / 2); without
    /// Tangent Chain the arc alone, 18 · 38 π / 2. Its path saves the one curve named.
    #[test]
    fn weld_floating_tangentchain_takes_the_curves_running_on() {
        // each weld on a fresh design, so two on one curve are not refused as one place
        let volume = |pick: usize, chain: bool| -> f64 {
            let mut s = Session::default();
            let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
            let first = |v: serde_json::Value| v["created"]["curves"].as_array().or(v["curves"].as_array()).and_then(|c| c.first().cloned()).unwrap();
            let l1 = first(s.execute("sketch.line", &json!({"points":[[0, 0], [40, 0]]})).unwrap());
            let arc = first(s.execute("sketch.arc.center_point", &json!({"center":[40, 40],"start":[40, 0],"end":[80, 40]})).unwrap());
            first(s.execute("sketch.line", &json!({"points":[[80, 40], [80, 80]]})).unwrap());
            s.execute("sketch.finish", &json!({})).unwrap();
            let curve = if pick == 0 { l1 } else { arc };
            let weld = json!({"weld_type":"fillet","size":{"z":6},"face":"flat","tangent_chain":chain,"path":{"sketch":sketch,"curves":[curve]}});
            let id = s.execute("weld.create", &weld).unwrap_or_else(|e| panic!("{weld}: {e}"))["id"].as_u64().unwrap();
            let number = s.doc.welds.iter().find(|w| w.id == id).unwrap().number;
            assert_eq!(s.doc.welds.last().and_then(|w| w.settings.path.as_ref()).map(|p| p.curves.len()), Some(1), "saved as named");
            let shown = s.with_weld_beads(s.world_state().unwrap());
            shown.bodies.iter().filter(|b| b.name.starts_with(&format!("W{number} "))).map(|b| b.body.volume_at(1e-9).unwrap()).sum()
        };
        let quarter = 18.0 * 38.0 * std::f64::consts::FRAC_PI_2;
        let whole = 18.0 * 80.0 + quarter;
        // the curves: 0 the first line, 1 the arc (FP06's)
        for (pick, chain, want) in [(1, true, whole), (0, true, whole), (1, false, quarter)] {
            let got = volume(pick, chain);
            assert!((got - want).abs() <= 1e-6 * want, "curve {pick} chain {chain}: {got} against {want}");
        }
    }

    /// W124: one weld's bead is hidden by its own key, its symbol and the other weld left alone: one
    /// undo step, saved with the design, and gone from the hidden list with its weld.
    #[test]
    fn weld_bead_visibility() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let weld = |s: &mut Session, n: u32| {
            let p = crate::tests::tee_weld(s, n, json!({}));
            s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap()
        };
        let (a, b) = (weld(&mut s, 0), weld(&mut s, 1));
        let drawn = |s: &Session| {
            let beads = s.weld_beads();
            [a, b].map(|id| s.weld_bead_names(&[id]).iter().any(|name| beads.iter().any(|bead| bead.name == *name)))
        };
        assert_eq!(drawn(&s), [true, true]);
        let undo_depth = s.undo.len();
        let hide = json!({"tree_folders":[Session::weld_bead_key(b)],"visible":false});
        assert_eq!(s.execute("browser.visibility", &hide).unwrap()["changed"], json!(1));
        assert_eq!(drawn(&s), [true, false], "only that weld's bead hides");
        assert_eq!(s.visibility.hidden_weld_symbols, Vec::<u64>::new(), "its symbol stays");
        assert!(crate::as_saved(&s.doc, &s.visibility, &s.dimension_values).to_json().contains(&Session::weld_bead_key(b)), "saved");
        assert_eq!(s.undo.len(), undo_depth + 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(drawn(&s), [true, true], "one undo step");
        s.execute("browser.visibility", &hide).unwrap();
        s.execute("weld.delete", &json!({"id":b})).unwrap();
        assert!(s.visibility.hidden_folders.is_empty(), "a deleted weld leaves the hidden list");
    }

    /// W926: the Welds folder's own eye hides every bead, one undo step, saved with the design. A weld hidden by its own
    /// eye stays hidden when the folder is shown; Show All shows both; the folder's key goes with the last weld.
    #[test]
    fn welds_folder_visibility_w926() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let weld = |s: &mut Session, n: u32| {
            let p = crate::tests::tee_weld(s, n, json!({}));
            s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap()
        };
        let (a, b) = (weld(&mut s, 0), weld(&mut s, 1));
        let drawn = |s: &Session| {
            let beads = s.weld_beads();
            [a, b].map(|id| s.weld_bead_names(&[id]).iter().any(|name| beads.iter().any(|bead| bead.name == *name)))
        };
        let eye = |s: &mut Session, key: &str, visible: bool| {
            s.execute("browser.visibility", &json!({"tree_folders":[key],"visible":visible})).unwrap();
        };
        assert_eq!(drawn(&s), [true, true]);
        let steps = s.undo.len();
        eye(&mut s, Session::WELDS_FOLDER, false);
        assert_eq!((drawn(&s), s.undo.len()), ([false, false], steps + 1), "every bead hides in one step");
        assert!(crate::as_saved(&s.doc, &s.visibility, &s.dimension_values).to_json().contains("\"c0/welds\""), "saved");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(drawn(&s), [true, true], "one undo step");
        eye(&mut s, &Session::weld_bead_key(b), false);
        eye(&mut s, Session::WELDS_FOLDER, false);
        eye(&mut s, Session::WELDS_FOLDER, true);
        assert_eq!(drawn(&s), [true, false], "the weld's own eye is left as it was");
        eye(&mut s, Session::WELDS_FOLDER, false);
        s.execute("browser.visibility", &json!({"folder":"all","visible":true})).unwrap();
        assert_eq!(drawn(&s), [true, true], "Show All");
        eye(&mut s, Session::WELDS_FOLDER, false);
        s.execute("weld.delete", &json!({"id":a})).unwrap();
        assert!(s.welds_folder_hidden(), "a weld is left");
        s.execute("weld.delete", &json!({"id":b})).unwrap();
        assert!(!s.welds_folder_hidden() && s.visibility.hidden_folders.is_empty(), "no folder is left to show");
    }

    /// Up to 0.77.0 the browser's eye hid one weld's symbol by the folder key `c0/annotations/welds/<weld id>`. A design
    /// saved so opens with that symbol hidden and the key gone, unchanged since it was saved; a script with the key runs.
    #[test]
    fn a_weld_symbol_hidden_by_its_old_folder_key_stays_hidden() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let params = crate::tests::tee_weld(&mut s, 0, json!({}));
        let id = s.execute("weld.create", &params).unwrap()["id"].as_u64().unwrap();
        let key = format!("c0/annotations/welds/{id}");
        let view = crate::Visibility { hidden_folders: vec![key.clone(), "c0/sketches".into()], ..Default::default() };
        let mut opened = Session::new(crate::as_saved(&s.doc, &view, &s.dimension_values).into_owned());
        let hidden = |s: &Session| (s.visibility.hidden_weld_symbols.clone(), s.visibility.hidden_folders.clone());
        assert_eq!(hidden(&opened), (vec![id], vec!["c0/sketches".to_string()]));
        assert!(!opened.visibility_differs(), "opening it is no change to save");
        opened.execute("weld.symbol.visibility", &json!({"ids":[id],"visible":true})).unwrap();
        assert_eq!(hidden(&opened).0, Vec::<u64>::new(), "its eye shows it again");
        for (visible, now) in [(false, vec![id]), (true, vec![])] {
            let reply = s.execute("browser.visibility", &json!({"tree_folders":[&key],"visible":visible})).unwrap();
            assert_eq!((hidden(&s), &reply["changed"]), ((now, vec![]), &json!(1)));
        }
    }

    /// W18: one weld's symbol is hidden and shown again on its own, one undo step each; asking for
    /// what is already so adds none; hidden ids save in the design's visibility list only while it
    /// is not empty; bad lists are refused.
    #[test]
    fn weld_symbol_visibility() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        // each on a T joint of its own (a weld needs picks it can be built on, 18 Dec)
        let weld = |s: &mut Session, n: u32| {
            let p = crate::tests::tee_weld(s, n, json!({}));
            s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap()
        };
        let (a, b) = (weld(&mut s, 0), weld(&mut s, 1));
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
use super::types::{Direction3, LengthExpr, NumberExpr, Point3};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Save one weld graphic, without adding timeline features or bodies.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldCreateParams {
    /// Type id: fillet, butt, edge, plug, spot, seam, stud, surfacing, tack or interface.
    pub weld_type: String,
    /// The weld this one replaces (Edit Weld), keeping its identity and number, and as saved what
    /// is left out here of treatment, nugget_depth, merge_crossing, penetration_shown, add_fillet, root_gap, joint's
    /// tolerances and details' fusion_depth, fusion_shape and seam_pitch (null resets one).
    pub replace: Option<u64>,
    /// Symbol convention: iso2553_2019_a (default), iso2553_2019_b or aws_a2_4_2020.
    /// Also jis_z_3021_2016: JIS Z 3021:2016; what it has no sign for is told in the notes.
    /// And gb_t_324_2008: GB/T 324-2008, in the proportions of GB/T 12212-2012; told likewise.
    /// Also gost_2_312_72, which writes the symbol as text and needs details' joint_standard and weld_code.
    pub symbol_standard: Option<String>,
    /// Butt groove: square, v (default), bevel, u, j, y, hy, x, k, uu (double-U), jj (double-J),
    /// flare_bevel or flare_v.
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
    /// Pick groups: line, groove, point, hole, ring, area, backing (the face of a butt weld's
    /// backing strip, with a backing root) or start (with surfacing rows, size w: the one straight
    /// edge of the part they run along; without it the longest edge of the face). Default: empty.
    #[serde(default)]
    pub picks: Option<BTreeMap<String, Vec<WeldPickParams>>>,
    /// Type-specific positive sizes: a,z,z1,z2,h,h2,s,d,w,t,l,e,o (length expressions), n (unitless positive integer).
    /// A spot weld with the inset `o`, an edge of its top sheet in `line` and a click on the face
    /// beside it in `point` lays a row of spots along the edge, `o` in from it: one every `e`, or
    /// `n` (at most 10000) spread evenly (#24180 W48); without `o` it lays its clicked spots.
    /// h2: a fillet's second half's face height, with different_halves. A butt weld's t only with
    /// path (a floating groove's plate thickness). An edge weld's s is the thickness of its weld metal, the number
    /// on its symbol; its width w is not on it. Omitted: the type's basic sizes; a fillet picked on sheet has the
    /// thinnest sheet's thickness as its leg z.
    #[serde(default)]
    pub size: Option<BTreeMap<String, LengthExpr>>,
    /// Face: standard (no surface finish given), flat, convex or concave. Default: flat for
    /// butt/plug, convex otherwise.
    #[serde(default)]
    pub face: Option<String>,
    /// A fillet's second half's face, with different_halves: flat, convex or concave. Default: face.
    #[serde(default)]
    pub face2: Option<String>,
    /// Which of a fillet's sizes counts where both are given: true the leg z, false the throat a.
    /// Default: false; with one of them given, that one.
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
    /// From/To: [start, length] (mm), the start from the path's start. Fillet, butt, edge and seam
    /// welds along one run. Omitted: the whole path.
    #[serde(default)]
    pub extent: Option<[LengthExpr; 2]>,
    /// Lengths of the intermittent row (spans) set on their own or left out, each by its number
    /// in the row (1 the first from the weld's start). Omitted: the row as laid.
    #[serde(default)]
    pub sections: Option<Vec<WeldSectionParams>>,
    /// A floating weld (fillet, butt, edge, tack or surfacing; spot, seam, plug and stud welds
    /// need their parts): sketch curves it runs along, in place of picks. A floating groove takes
    /// its plates' thickness as size t (s with partial penetration; a flare groove's rounds'
    /// diameter), an edge weld its width w, a surfacing weld a closed profile. Omitted: the weld
    /// is placed by its picks.
    #[serde(default)]
    pub path: Option<WeldPathParams>,
    /// With path: a fillet's angle between its legs, or a groove's opening α (V, Y) or bevel β
    /// (bevel, half-Y, U, J), in degrees over 0 and under 180. Omitted: 90 for a fillet, ISO
    /// 9692-1 Table 1's for a groove.
    #[serde(default)]
    pub angle: Option<f64>,
    /// With path: a groove's root face c, and the radius R at a U's or J's root (mm). Omitted: ISO
    /// 9692-1's.
    #[serde(default)]
    pub root_face: Option<LengthExpr>,
    #[serde(default)]
    pub root_radius: Option<LengthExpr>,
    /// With path: the second leg, or the groove, below the sketch's plane. Default: false.
    #[serde(default)]
    pub flip_up: Option<bool>,
    /// both sides. weld.create refuses it for a fillet, butt, edge, tack or surfacing weld with path,
    /// except a groove x, k, uu or jj with no other_side. Default: false.
    #[serde(default)]
    pub both_sides: Option<bool>,
    /// With both_sides: the other side's own weld where it differs from the arrow side's (its
    /// type, groove, penetration, face, sizes and spans). Omitted: the same weld on both sides; on a T
    /// bevelled from one face, a fillet a 3 mm behind the stem.
    /// weld.create refuses it without both_sides, and for a weld with path.
    #[serde(default)]
    pub other_side: Option<WeldOtherSideParams>,
    /// staggered: the same weld on both sides, without other_side. Default: false.
    #[serde(default)]
    pub staggered: Option<bool>,
    /// sharp mitre. Default: false.
    #[serde(default)]
    pub sharp_mitre: Option<bool>,
    /// wrap corners (an edge weld's cap round its path's corners, not following the material).
    /// Default: false.
    #[serde(default)]
    pub wrap_corners: Option<bool>,
    /// How the bead turns its path's corners, for edge welds and fillets alike: mitred, rounded
    /// or wrapped. Omitted: the type's own (an edge weld's wrap_corners). An edge weld's corner sharper
    /// than 60 degrees between its lines is wrapped, not mitred; name it in corners_at to mitre it.
    #[serde(default)]
    pub corners: Option<String>,
    /// Corners turned on their own, each by its point. Omitted: every corner as `corners`.
    #[serde(default)]
    pub corners_at: Option<Vec<WeldCornerAtParams>>,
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
    /// Passes per layer, root first, shown with passes_shown. Default: one pass.
    #[serde(default)]
    pub passes: Option<Vec<u32>>,
    /// The height of each layer of passes (length expression), which sets how many layers the
    /// weld is laid in. Omitted: from the standard where the weld is taller than one pass lays.
    #[serde(default)]
    pub pass_height: Option<LengthExpr>,
    /// The layers stand side by side (a weld built up sideways) instead of stacked. Default: false.
    #[serde(default)]
    pub passes_vertical: Option<bool>,
    /// penetration shown. Default: false.
    #[serde(default)]
    pub penetration_shown: Option<bool>,
    /// Semantic side: arrow (default) or other.
    #[serde(default)]
    pub side: Option<String>,
    /// End treatment: square (default), tapered or rounded; the start's, and the last end's too
    /// unless last_end is given.
    #[serde(default)]
    pub ends: Option<String>,
    /// The last end's treatment where it differs from the start's: square, tapered or rounded.
    #[serde(default)]
    pub last_end: Option<String>,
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
    /// Spots evenly spaced in a row drawn as one symbol, d ○ n (e) (ISO 2553:2019 5.8). Default:
    /// false, one symbol per spot. A stud's or plug weld's: their number and spacing on its symbol (5.6, 5.11).
    #[serde(default)]
    pub spots_grouped: Option<bool>,
    /// A seam weld's nugget depth: the fraction, over 0 and under 1, of each sheet it reaches
    /// into. Omitted: half. Drawn when spot_look is ball (the nugget alone) or marks_ball.
    #[serde(default)]
    pub nugget_depth: Option<f64>,
    /// Reference plane: sketch.
    #[serde(default)]
    pub reference_plane: Option<String>,
    /// Material density in kg/m³, as a number or unitless expression. The bead itself adds no
    /// mass; the bodies weld.to_bodies makes of it have this density. Omitted: they are given no
    /// material.
    #[serde(default)]
    pub density: Option<NumberExpr>,
    /// Optional overlap (mm): of neighbouring rows of a surfacing layer (0: they only touch; omitted: half a
    /// row), or of blended toes over the parts (omitted: 2).
    #[serde(default)]
    pub overlap: Option<LengthExpr>,
    /// What the symbol says whatever the weld is: `by_hand`, values set on the symbol alone, the rest
    /// following the weld as it is built; or a whole symbol, kept where it differs from the weld's
    /// own. The bead is the same either way, and the reply's notes tell where symbol and weld differ.
    /// Omitted: the weld's own symbol (with `replace`, what the weld replaced had set by hand stays);
    /// null: the weld's own.
    #[serde(default)]
    #[schemars(with = "Option<SymbolGiven>")]
    pub symbol: Option<serde_json::Value>,
    /// How its symbol looks in the 3D view; a part left out takes the design's default.
    #[serde(default)]
    #[schemars(with = "Option<SymbolLookSchema>")]
    pub symbol_look: Option<solidcraft_doc::weld_symbol_place::Look>,
    /// The colour of its beads, sRGB, each 0 to 255. Omitted: weld blue with the process's tints.
    #[serde(default)]
    pub bead_colour: Option<[u8; 3]>,
    /// The beads without their process's texture. Default: false.
    #[serde(default)]
    pub plain_texture: Option<bool>,
    /// More of how the joint is prepared and what of it is welded.
    #[serde(default)]
    pub joint: Option<WeldJointParams>,
    /// More of the weld metal and of what its symbol says.
    #[serde(default)]
    pub details: Option<WeldDetailParams>,
}

/// `joint` of `weld.create`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldJointParams {
    /// With replace: the other welds it takes in (Fuse), removed in the same undo step. Every pick of
    /// theirs must be among picks, and a From/To (extent) must cover all they weld.
    #[serde(default)]
    pub fuse: Option<Vec<u64>>,
    /// With root backing_run: the run is welded after the groove (a back run), which its symbol
    /// shows. Default: false, before it (a backing weld).
    #[serde(default)]
    pub back_run_after: Option<bool>,
    /// With root melt_through: how high its root reinforcement is asked (length expression), which the symbol
    /// then gives (ISO 2553:2019 4.5.5). Omitted: a bead 1 mm high, and no number on the symbol.
    #[serde(default)]
    pub root_height: Option<LengthExpr>,
    /// What lies in a butt weld's root before welding: spacer (a weld on both sides) or consumable (an insert that
    /// melts into the root bead of a weld on one side). On the symbol only, never drawn in 3D. Default: none.
    #[serde(default)]
    pub root_insert: Option<String>,
    /// With root_insert: its material and dimensions, for the symbol's tail; at most 128 bytes.
    #[serde(default)]
    pub root_insert_note: Option<String>,
    /// What the weld runs from: a face, a corner of a part or a plane, which it follows. It takes the place
    /// of extent's start. On its own, with no extent, the weld runs on to its path's end.
    #[serde(default)]
    pub from: Option<WeldLimitParams>,
    /// What the weld runs to, alike: it takes the place of extent's length. With from, the weld lies between
    /// the two in either order; round a closed path it runs from the first on to the second.
    #[serde(default)]
    pub to: Option<WeldLimitParams>,
    /// A partial penetration butt weld's depth at two or more places along a straight joint between two
    /// plates, straight from one to the next over at least four times the change; the first is size s too.
    /// Omitted: one depth, s.
    #[serde(default)]
    pub depths: Option<Vec<WeldDepthParams>>,
    /// With path, in place of angle: the plane or direction the fillet's second leg or the groove's
    /// flank lies on. The angle is read from it once, at the path's start, and saved as angle.
    #[serde(default)]
    pub angle_from: Option<WeldAngleFromParams>,
    /// A butt weld in the cutout of a corner between bends: the side of the sheet that partial penetration lies
    /// on, inside or outside, for each pick (the groups in alphabetical order; "" for a pick on no corner; the first of a
    /// corner's picks counts), or one for all of them. (middle: as a pick that tells neither, the inside.) Omitted: the
    /// side clicked, with replace as saved until clicked anew. `side` other lays it on the other one. Not read under an
    /// open seam between the walls: there the corner is filled from its root, the inside.
    #[serde(default)]
    pub corner_sides: Option<Vec<String>>,
    /// The weld's own tolerance values in place of its standard's, up to which nothing is told: gap,
    /// overlap, drift, toe, misalignment, convexity and concavity (length expressions), tilt (degrees).
    /// Given with replace they are all of them.
    #[serde(default)]
    pub tolerances: Option<BTreeMap<String, LengthExpr>>,
}

/// `details` of `weld.create`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldDetailParams {
    /// How the face is finished after welding: chipping, grinding, machining or polishing. Its letter (C, G, M
    /// or P) stands by the contour sign in JIS Z 3021; no other standard here has letters for it.
    #[serde(default)]
    pub finishing: Option<String>,
    /// The weld runs round three sides of a part: a mark on a fillet, butt or edge weld's symbol in
    /// gb_t_324_2008 and gost_2_312_72, not beside all_around; no other standard here has a sign for it. Default: false.
    #[serde(default)]
    pub three_sides: Option<bool>,
    /// For symbol_standard gost_2_312_72: the number of the standard the joint is made to, "ГОСТ 5264-80" or
    /// "5264-80", one line of at most 64 bytes. There is no symbol without it and weld_code; the reply's notes say so.
    #[serde(default)]
    pub joint_standard: Option<String>,
    /// With joint_standard: the weld's code in that standard, the process code after it if wanted ("Т3-РИНп"), one line
    /// of at most 64 bytes. Not checked against the weld.
    #[serde(default)]
    pub weld_code: Option<String>,
    /// The projections of a projection weld (a spot weld with process 23). Omitted: round ones of diameter d; with
    /// replace, as saved.
    #[serde(default)]
    pub projection: Option<WeldProjectionParams>,
    /// How deep a fusion spot or seam (an arc, friction stir, electron beam or laser process) reaches into
    /// the last of its sheets: a fraction of that sheet, over 0 and at most 1, where it melts through and
    /// its root stands off the far side. Omitted: half. A stake weld's depth is size s.
    #[serde(default)]
    pub fusion_depth: Option<f64>,
    /// The shape of its melted zone: straight (as wide all the way down) or tapered (narrowing with depth).
    /// Omitted: by its process, tapered for a beam or friction stir, straight for an arc.
    #[serde(default)]
    pub fusion_shape: Option<String>,
    /// A resistance seam (process 22) laid as single spots, one every so far along it (length expression):
    /// overlapping where that is under its width w, apart where it is over. Omitted: one band.
    #[serde(default)]
    pub seam_pitch: Option<LengthExpr>,
    /// How a smooth surfacing layer (no size w) ends at its edges: square, run_out (45 degrees) or rounded, as wide as
    /// one layer is thick. Omitted: rounded on a part, square on a sketch.
    #[serde(default)]
    pub smooth_edges: Option<String>,
}

/// The groups of `weld.create`'s settings and the keys in each: a call may have 64 keys, and the settings are
/// more than that.
const GROUPS: &[(&str, &[&str])] = &[
    (
        "joint",
        &[
            "fuse",
            "back_run_after",
            "root_height",
            "root_insert",
            "root_insert_note",
            "from",
            "to",
            "depths",
            "angle_from",
            "corner_sides",
            "tolerances",
        ],
    ),
    (
        "details",
        &["finishing", "three_sides", "joint_standard", "weld_code", "projection", "fusion_depth", "fusion_shape", "seam_pitch", "smooth_edges"],
    ),
];

/// The settings of `weld.create` with those in a group taken out of it, as the weld saves them. A call without groups is
/// as it was.
///
/// # Errors
/// A group that is no object, a key it does not have, and one given beside it too.
pub(crate) fn ungrouped(p: &serde_json::Value) -> Result<std::borrow::Cow<'_, serde_json::Value>, String> {
    if !GROUPS.iter().any(|(group, _)| p.get(group).is_some()) {
        return Ok(std::borrow::Cow::Borrowed(p));
    }
    let mut flat = p.clone();
    let Some(raw) = flat.as_object_mut() else { return Ok(std::borrow::Cow::Borrowed(p)) };
    for &(group, keys) in GROUPS {
        let inside = match raw.remove(group) {
            None | Some(serde_json::Value::Null) => continue,
            Some(serde_json::Value::Object(inside)) => inside,
            Some(_) => return Err(format!("`{group}` must be an object")),
        };
        for (key, value) in inside {
            if !keys.contains(&key.as_str()) {
                return Err(format!("`{group}` has no `{key}` (it takes {})", keys.join(", ")));
            }
            if raw.contains_key(&key) {
                return Err(format!("`{key}` is given twice, in `{group}` and beside it"));
            }
            raw.insert(key, value);
        }
    }
    Ok(std::borrow::Cow::Owned(flat))
}

/// `p`, the settings of `weld.create`, with each in its group, as the command's schema has them.
pub fn grouped(mut p: serde_json::Value) -> serde_json::Value {
    let Some(raw) = p.as_object_mut() else { return p };
    for &(group, keys) in GROUPS {
        let inside: serde_json::Map<String, serde_json::Value> =
            keys.iter().filter_map(|key| raw.remove(*key).map(|value| ((*key).to_owned(), value))).collect();
        if inside.is_empty() {
            continue;
        }
        match raw.get_mut(group).and_then(serde_json::Value::as_object_mut) {
            Some(there) => there.extend(inside),
            None => drop(raw.insert(group.into(), inside.into())),
        }
    }
    p
}

/// How a weld symbol looks in the 3D view (W79); a part left out takes the design's default, then
/// the view's own.
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SymbolLookSchema {
    // a part left unset is left out of a reply, as the saved look writes it
    /// sRGB, each 0 to 255.
    #[schemars(skip_serializing_if = "Option::is_none")]
    pub colour: Option<[u8; 3]>,
    /// Every line's width, screen points, 0.1 to 10.
    #[schemars(skip_serializing_if = "Option::is_none")]
    pub line_width: Option<f64>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    pub font: Option<SymbolFont>,
    /// The lettering's height, screen points, 4 to 72; the whole symbol scales with it.
    #[schemars(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    /// The tail's items below one another, a line each. Default: on one line.
    #[schemars(skip_serializing_if = "Option::is_none")]
    pub tail_lines: Option<bool>,
    /// The arrow line with one bend. A groove cut on one plate of a butt joint is pointed at by it (ISO 2553:2019
    /// 4.6.3); on any other groove the line stays straight. Default: straight.
    #[schemars(skip_serializing_if = "Option::is_none")]
    pub jogged: Option<bool>,
}
#[derive(JsonSchema)]
#[schemars(rename_all = "snake_case")]
pub enum SymbolFont {
    Proportional,
    Monospace,
    /// An installed font by its family name; a computer without it draws the proportional one.
    Named(String),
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

/// The other side's own weld, on a weld on both sides (ISO 2553:2019 5.4.2: each side dimensioned
/// on its own). The picks and everything else are the arrow side's.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldOtherSideParams {
    /// Type id, as weld_type.
    pub weld_type: String,
    /// Butt groove, as groove. Default: v.
    #[serde(default)]
    pub groove: Option<String>,
    /// Butt penetration, as penetration. Default: full.
    #[serde(default)]
    pub penetration: Option<String>,
    /// blend toes, on this side alone. Default: false.
    #[serde(default)]
    pub blend_toes: Option<bool>,
    /// Face, as face. Default: convex.
    #[serde(default)]
    pub face: Option<String>,
    /// Leg or throat, as size_by_leg.
    #[serde(default)]
    pub size_by_leg: Option<bool>,
    /// Sizes, as size. Omitted: the type's basic sizes.
    #[serde(default)]
    pub size: Option<BTreeMap<String, LengthExpr>>,
    /// This side's own intermittent elements, as spans. null: continuous, beside an intermittent
    /// arrow side. Omitted: laid as the arrow side.
    #[serde(default)]
    pub spans: Option<WeldSpansParams>,
    /// A fillet's second half's face on this side: flat, convex or concave, its height the size h2. Omitted: one face.
    #[serde(default)]
    pub face2: Option<String>,
}

/// A projection weld's projections by their shape; size d is a round one's diameter, a long one's width or a ring's
/// outer diameter.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldProjectionParams {
    /// round, long or ring.
    pub shape: String,
    /// A long one's length over all. Omitted: the least ISO 8167:2021 Table 3 gives its width (twice it), where it
    /// lists that width.
    #[serde(default)]
    pub length: Option<LengthExpr>,
    /// A long one's direction in degrees, 0 to 180, turned from along the edge of the clicked face nearest the first
    /// projection. Default: 0.
    #[serde(default)]
    pub angle: Option<f64>,
    /// A ring's inner diameter. Omitted: ISO 8167:2021 Table 2's for d 3, 4 or 4.5 mm.
    #[serde(default)]
    pub inner: Option<LengthExpr>,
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

/// The depth of a partial penetration butt weld at one place along its joint.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldDepthParams {
    /// Where, from the weld's start (length expression).
    pub at: LengthExpr,
    /// How deep the weld is there (length expression).
    pub depth: LengthExpr,
}
/// One length of an intermittent row set on its own; start and length accept length expressions
/// in mm, the start from the path's start.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldSectionParams {
    pub number: u32,
    /// A length of the other side's row (a fillet on both sides). Default: false.
    #[serde(default)]
    pub other_side: Option<bool>,
    #[serde(default)]
    pub start: Option<LengthExpr>,
    #[serde(default)]
    pub length: Option<LengthExpr>,
    /// This length's start end: square, tapered or rounded. Omitted: the weld's. Its last end is
    /// `last_end`'s alone (FO32: give both to shape both ends).
    #[serde(default)]
    pub ends: Option<String>,
    /// This length's last end: square, tapered or rounded. Omitted: the weld's last end.
    #[serde(default)]
    pub last_end: Option<String>,
    /// Left out. Default: false.
    #[serde(default)]
    pub skip: Option<bool>,
}

/// What a weld runs from or to: one of a face (with body and index), a point (a corner of a part) and a
/// plane. A flat face limits by its whole plane, a curved one where the path meets it, a corner at the
/// place of the path nearest it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldLimitParams {
    /// Point on the face in mm; requires body and index. Of several places the path crosses the face, the
    /// one nearest this point is meant.
    #[serde(default)]
    pub face: Option<Point3>,
    /// A corner of a part in mm; body names the part where several meet there.
    #[serde(default)]
    pub point: Option<Point3>,
    /// The part's name.
    #[serde(default)]
    pub body: Option<String>,
    /// Zero-based exact face index.
    #[serde(default)]
    pub index: Option<usize>,
    /// XY, XZ, YZ or a construction plane, by name.
    #[serde(default)]
    pub plane: Option<String>,
    /// The construction plane's feature id, where several have its name.
    #[serde(default)]
    pub feature: Option<u64>,
    /// How much is left unwelded between the limit and the weld, along the path; below 0 the weld goes past
    /// it (Extrude's To offset is the other way round). Default: 0.
    #[serde(default)]
    pub offset: Option<LengthExpr>,
}

/// One corner of the weld's path turned on its own, against `corners` (clicked in the Weld
/// panel's preview).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldCornerAtParams {
    /// The corner's point in mm, as the weld's build reads it.
    pub at: [f64; 3],
    /// mitred, rounded or wrapped.
    pub corners: String,
}

/// What a floating weld's angle is read from: one of the two.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldAngleFromParams {
    /// A plane: XY, XZ, YZ, a construction plane's name or id, {"face": [x,y,z]} (a point on a flat
    /// face) or {"origin": [x,y,z], "normal": [x,y,z]}.
    #[serde(default)]
    pub plane: Option<serde_json::Value>,
    /// A direction: X, -X, Y, -Y, Z, -Z, a construction axis's name or id, {"edge": [x,y,z]} (a point
    /// on a straight edge), {"vector": [x,y,z]} or {"from": [x,y,z], "to": [x,y,z]}.
    #[serde(default)]
    pub direction: Option<serde_json::Value>,
}

/// A floating weld's path: the sketch (its feature id) and its curves' ids, chained end to end
/// from the first curve's start, or closed contours of it, welded round (a surfacing weld fills
/// them, holes left out); the second leg stands on the sketch's normal side. A surfacing weld with
/// flat faces in `picks.area` too lies on those faces, only inside the contours.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldPathParams {
    pub sketch: u64,
    #[serde(default)]
    pub curves: Vec<String>,
    /// Contours by their index in the sketch's closed profiles.
    #[serde(default)]
    pub profiles: Option<Vec<usize>>,
    /// Contours, each by the ids of the curves round it.
    #[serde(default)]
    pub contours: Option<Vec<Vec<String>>>,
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

/// A weld's symbol as weld.create takes it.
#[derive(JsonSchema)]
#[schemars(untagged)]
pub enum SymbolGiven {
    ByHand(SymbolValues),
    Whole(solidcraft_feature_weld::symbol_drawing::Weld),
}
/// Values set on the symbol alone.
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SymbolValues {
    /// The values set; {} clears them all.
    pub by_hand: SymbolByHandParams,
}
/// What is left out follows the weld as it is built.
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SymbolByHandParams {
    pub arrow_side: Option<SymbolSideByHand>,
    pub other_side: Option<SymbolSideByHand>,
    /// The all-around circle is there or not.
    pub all_round: Option<bool>,
    /// The lengths on one side opposite the spaces on the other, or not; both sides need a pitch.
    pub staggered: Option<bool>,
    /// The field weld flag is there or not.
    pub field: Option<bool>,
    /// The whole tail; null: none.
    pub tail: Option<String>,
}
/// One side of the symbol. Each value: left out, as the weld is built; null, left off the symbol.
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SymbolSideByHand {
    /// fillet, square_butt, single_v_butt, single_bevel_butt, v_broad_root_butt,
    /// bevel_broad_root_butt, single_u_butt, single_j_butt, flare_v_butt, flare_bevel_butt, edge, plug,
    /// spot, resistance_spot, seam, resistance_seam, stake, stud, surfacing, backing_run,
    /// backing_strip or melt_through; null: no sign on this side.
    pub sign: Option<String>,
    pub size: Option<solidcraft_feature_weld::symbol_drawing::Size>,
    /// The length, or each length's, mm.
    pub length_mm: Option<f64>,
    /// How many lengths, or spots, studs or round plugs in a row, 2 or more; beside a pitch.
    pub count: Option<u16>,
    /// Centre to centre, mm; null: continuous.
    pub pitch_mm: Option<f64>,
    pub contour: Option<solidcraft_feature_weld::symbol_drawing::Contour>,
    /// A groove's root gap, mm.
    pub gap_mm: Option<f64>,
    /// A groove's included angle, degrees.
    pub angle_deg: Option<f64>,
}

/// Identity assigned to the new weld graphic.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldCreated {
    /// Shared document identity; of several welds the first one's.
    pub id: u64,
    /// Visible weld number, W1, W2, etc.
    pub number: String,
    /// Every weld made, when there were several: picks, or sketch curves, on joints that do not
    /// connect are a weld each, and so is each part of a fillet's joint where a plate steps back at an end of it
    /// and the size asked does not fit there. Each note on one of them then starts with its weld's number.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub all: Vec<u64>,
    /// What the Weld panel tells of the weld built here, in its builder's words (a size made
    /// smaller, a step filled, a stretch left out); none for a weld whose previewed bead was
    /// placed (the panel told them already) or one still being worked out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Parameter diagnostics in warn mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Save a new weld on another joint with the settings of an existing one.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldLikeParams {
    /// The weld whose settings are taken.
    pub id: u64,
    /// The new weld's joint, as weld.create's picks.
    #[serde(default)]
    pub picks: Option<BTreeMap<String, Vec<WeldPickParams>>>,
    /// The new floating weld's path, as weld.create's.
    #[serde(default)]
    pub path: Option<WeldPathParams>,
}
/// Remove one saved weld graphic.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldDeleteParams {
    /// Weld identity returned by weld.create.
    pub id: Option<u64>,
    /// Several welds removed in one undo step (the Welds folder's picked rows), with `id` if given.
    #[serde(default)]
    pub ids: Vec<u64>,
}
/// Identity of the removed graphic.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldDeleted {
    /// The first weld removed.
    pub deleted: u64,
    /// Every weld removed, when there were several.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub all: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Set, clear or read the design's weld symbol standard (#24180 W42).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldDesignStandardParams {
    /// iso2553_2019_a, iso2553_2019_b, aws_a2_4_2020, jis_z_3021_2016, gb_t_324_2008 or gost_2_312_72: the standard to set.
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
    /// Welds whose symbol the new standard cannot draw, each named with the reason (JIS, GB/T and GOST).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Copy a weld moved by an offset or mirrored about a plane, onto the same or other parts
/// (#24180 W59): each of its picks found again where its point lands.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldCopyParams {
    /// The weld to copy.
    pub id: u64,
    /// Part names to put in place of the weld's own, `{"Web": "Web 2"}`; a part not named stays.
    #[serde(default)]
    pub parts: BTreeMap<String, String>,
    /// [x, y, z] mm: the copy moved by this.
    #[serde(default)]
    pub offset: Option<Point3>,
    /// The copy mirrored about this plane.
    #[serde(default)]
    pub mirror: Option<WeldMirrorPlane>,
}
/// A plane to mirror a weld about: through `point`, square to `normal`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldMirrorPlane {
    pub point: Point3,
    pub normal: Direction3,
}
/// The copy made.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldCopied {
    pub id: u64,
    pub number: String,
    /// What the builder tells of the copy's bead, as weld.create's `notes`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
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
    /// tail_text, ndt, treatment (as a whole), density. A null removes the field.
    /// Also `size` (an object of the sizes to change, each one the weld has: its others stay; `a` or `z` sizes a fillet by
    /// that one), `face`, and `spans` (`count`, `length_mm`, `pitch_mm`: what is left out stays; null: continuous). They are
    /// the weld's own: an other side with a weld of its own keeps its sizes.
    #[serde(default)]
    pub set: Option<serde_json::Map<String, serde_json::Value>>,
    /// Names of those fields to remove, not of the last three.
    #[serde(default)]
    #[schemars(length(max = 9))]
    pub clear: Vec<String>,
    /// Each weld takes over the size that fits, where it is drawn smaller than asked, has joints left out for its size or
    /// its face laid lower (weld.status says so in `notices`). The others keep theirs, and so does a weld that does not build.
    #[serde(default)]
    pub fit: bool,
}
/// The welds edited.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldEdited {
    pub edited: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Give a weld another number, or a label shown in place of it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldRenameParams {
    /// The weld, by the identity weld.create returned.
    pub id: u64,
    /// W12 or 12: its number, W1 to W1000000, that no other weld has; a label it had goes. Anything else: a label no
    /// other weld has, one plain line of at most 16 bytes. Empty: the number is shown again.
    pub name: String,
}
/// How the weld is numbered and called now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldRenamed {
    pub id: u64,
    /// Its number, W1, W2, etc.
    pub number: String,
    /// The label shown in place of the number, where it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// `weld.renumber` takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldRenumberParams {}
/// A weld whose number changed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldRenumbered {
    pub id: u64,
    /// The number it had, W1, W2, etc.
    pub was: String,
    /// The number it has now.
    pub number: String,
}
/// The welds that got another number, in the design's order; none when they were W1 to Wn already.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldsRenumbered {
    pub renumbered: Vec<WeldRenumbered>,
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
    /// The weld as weld.create takes it; its line picks name the joint. Of its sizes only
    /// a concave face's depth h is read, its symbol not at all.
    pub weld: WeldToMeasure,
    /// The size measured: z, a, z1 or z2 (fillet welds).
    pub size: String,
    /// The edge, face or fixed point (a vertex) the size goes up to.
    pub target: WeldPickParams,
    /// Measure the other side's own weld (the weld's other_side) instead of the arrow side's. Default: false.
    #[serde(default)]
    pub other_side: Option<bool>,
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
                properties.insert(key.into(), serde_json::json!({"description": "Any value: never refused when the size is measured."}));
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
#[serde(deny_unknown_fields)]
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
    /// Welds with the same symbol whose arrows start from this one's symbol instead of having their own; this weld's own
    /// identity among them: one symbol with an arrow to each of its spots. Empty: each its own symbol again.
    pub with: Option<Vec<u64>>,
}
/// Suppress welds or bring them back (W87): a suppressed weld keeps its settings, but no bead is
/// built or drawn and its symbol is not shown.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldSuppressParams {
    /// Weld identities returned by weld.create.
    pub ids: Vec<u64>,
    /// True: suppress them; false: build and show them again.
    pub suppressed: bool,
}
/// The welds now suppressed or not.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldSuppressed {
    pub ids: Vec<u64>,
    pub suppressed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Keep the results of tests on welds (W71), as the user enters them. The app judges nothing, and changes none when a weld
/// changes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldTestsParams {
    /// Weld identities returned by weld.create.
    pub ids: Vec<u64>,
    /// The result to add to each, or to put in place of the one at `at`.
    pub test: Option<WeldTestEntry>,
    /// The place of a result of one weld, from 0; it is taken away where `test` is not given.
    pub at: Option<usize>,
}
/// One test of a weld. Who tested is not kept in the design: name nobody in `report` or `remark` either.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldTestEntry {
    /// VT, PT, MT, UT or RT.
    pub method: String,
    pub result: TestResultEntry,
    /// The day of the test, `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// The number or file of its report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    /// What was found, such as the imperfections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remark: Option<String>,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TestResultEntry {
    Accepted,
    Rejected,
    Repaired,
}
impl From<WeldTestEntry> for solidcraft_doc::weld::WeldTest {
    fn from(own: WeldTestEntry) -> Self {
        use solidcraft_doc::weld::TestResult;
        let result = match own.result {
            TestResultEntry::Accepted => TestResult::Accepted,
            TestResultEntry::Rejected => TestResult::Rejected,
            TestResultEntry::Repaired => TestResult::Repaired,
        };
        Self { method: own.method, result, date: own.date, report: own.report, remark: own.remark, of: None }
    }
}
impl From<solidcraft_doc::weld::WeldTest> for WeldTestEntry {
    fn from(own: solidcraft_doc::weld::WeldTest) -> Self {
        use solidcraft_doc::weld::TestResult;
        let result = match own.result {
            TestResult::Accepted => TestResultEntry::Accepted,
            TestResult::Rejected => TestResultEntry::Rejected,
            TestResult::Repaired => TestResultEntry::Repaired,
        };
        Self { method: own.method, result, date: own.date, report: own.report, remark: own.remark }
    }
}
/// A weld and the results kept on it, in the order they were entered.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TestedWeld {
    pub id: u64,
    pub tests: Vec<WeldTestEntry>,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldTestsReply {
    pub welds: Vec<TestedWeld>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Mark how far the review of welds is (T283). The app never changes a mark, nor when the weld changes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldReviewParams {
    /// Weld identities returned by weld.create.
    pub ids: Vec<u64>,
    pub review: ReviewMark,
}
/// How far a weld's review is; `none` takes the mark away.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewMark {
    None,
    Draft,
    Checked,
    Approved,
}
impl ReviewMark {
    pub(crate) fn mark(self) -> Option<solidcraft_doc::weld::WeldReview> {
        use solidcraft_doc::weld::WeldReview;
        match self {
            Self::None => None,
            Self::Draft => Some(WeldReview::Draft),
            Self::Checked => Some(WeldReview::Checked),
            Self::Approved => Some(WeldReview::Approved),
        }
    }
}
/// The welds marked, and their mark now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldReviewed {
    pub ids: Vec<u64>,
    pub review: ReviewMark,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Convert welds to bodies (W78): each bead copied into a body of its own, as any other.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldToBodiesParams {
    /// Weld identities returned by weld.create; none: every weld.
    #[serde(default)]
    pub ids: Vec<u64>,
}
/// A bead that is a body now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldBodyMade {
    /// The weld's identity.
    pub weld: u64,
    /// The base feature that holds the body.
    pub feature: u64,
    /// The body's name.
    pub body: String,
    /// The design material the body is made of, which has the weld's density. Left out for a weld
    /// with no density: its bodies are given no material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
}
/// A weld left as it is.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldNotConverted {
    pub id: u64,
    pub name: String,
    pub why: String,
}
/// The welds converted to bodies, and those that could not be.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldsToBodies {
    pub converted: Vec<WeldBodyMade>,
    pub skipped: Vec<WeldNotConverted>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Delete welds' symbols from the model, or bring them back (W87): the beads stay.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldSymbolDeleteParams {
    /// Weld identities returned by weld.create.
    pub ids: Vec<u64>,
    /// True: the symbols come back instead.
    pub restore: Option<bool>,
}
/// The welds whose symbols are now deleted or back.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldSymbolDeleted {
    pub ids: Vec<u64>,
    pub deleted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Where the symbol now sits; a field left out is at its default.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldSymbolPlaced {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub along: Option<f64>,
    /// The welds whose arrows start from this symbol, beside its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub with: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Set how weld symbols look in the 3D view (W79): one weld's own look, or with no id the design's
/// default, which every symbol takes where its own leaves a part unset.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldSymbolLookParams {
    /// One weld, by the identity weld.create returned; left out: the design's default.
    pub id: Option<u64>,
    /// The whole look, replacing the one there; left out or empty: back to the default.
    #[serde(default)]
    #[schemars(with = "Option<SymbolLookSchema>")]
    pub look: Option<solidcraft_doc::weld_symbol_place::Look>,
}
/// The look now set; left out: the default.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldSymbolLooked {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<SymbolLookSchema>")]
    pub look: Option<solidcraft_doc::weld_symbol_place::Look>,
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
/// Step to the next or previous weld (W66).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldStepParams {
    /// The weld to step from, by the identity weld.create returned; left out: the first weld for
    /// weld.next, the last for weld.previous.
    pub id: Option<u64>,
}
/// The weld stepped to.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldStepped {
    /// Weld identity.
    pub id: u64,
    /// Visible weld number, W1, W2, etc.
    pub number: String,
    /// The label shown in place of the number, where the weld has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Its place among the design's welds, from 1.
    pub place: usize,
    /// How many welds the design has.
    pub count: usize,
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
    /// The label shown in place of the number, where the weld has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub status: WeldStatusKind,
    /// How it stands in the model: the worst of its notices, fault where it is not built. Left out for a suppressed
    /// weld and one that is a body now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<super::weld_check::WeldGrade>,
    /// Why, in the builder's words: for every status but built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Built: the parts the weld joins, the picked ones first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<WeldMember>,
    /// Built: what the weld's builder had to say about it, in the builder's words (a gap bridged,
    /// a leg cut short), and that its quality level is lower than the design's execution class asks for; empty when
    /// there is nothing to say.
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
    /// joints_lost: `count` of its joints are gone with their part, face or edge, `why` the first,
    /// and the rest is built; click_cut_off: `count` of the places it was clicked at are no longer on their part, cut or in
    /// another shape now, the nearest place on it is used; angle_outside_standard / angle_outside_preparation: joint `joint`'s
    /// faces meet at `degrees`, outside `least` to `most` of `source`, built all the same;
    /// row_past_joint: `built` of the `saved` intermittent lengths fit on joint `joint`, `length`
    /// mm long; extent_past_end: From/To runs past the end of its path, `length` mm long, and the
    /// weld ends there; around_ends_flush: all around a foot flush with its part's ends, a bead along each
    /// side only; around_sides_flush: all around a foot with `sides` sides that have no corner, the
    /// bead round the others; around_not_built: the bead all around does not build (`why`), beads on
    /// the sides that do; convex_built_flat: a convex face the kernel cannot prove on the joint, built flat;
    /// stops_past_fillet_angle: round a tube on a tube joint `joint`'s bead stops where the faces
    /// open past `degrees`, per `source`, and a groove weld is needed beyond;
    /// stops_where_leg_leaves_face: round a tube on a tube joint `joint`'s bead stops where a leg
    /// runs off its face, the faces meeting at `degrees`; clash: a bead runs into the part `part`,
    /// which the weld does not join, sharing `volume` mm³ of material around `x`, `y`, `z`;
    /// stack_differs: spot `spot` goes through `count` sheets, spot `first_spot`,
    /// the first that joins a stack, through `first_count`, 2T or 3T, #24180 W49).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<WeldStatusNote>,
    /// For every status but built: true when its bead on show is its last good shape (drawn in the theme's error colour),
    /// kept from when it last built in this session; left out when it shows none.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub last_good_shape: bool,
}
/// A part a weld joins.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldMember {
    /// The part, by body name.
    pub part: String,
    /// Not picked: the weld's bead lies on it.
    pub found: bool,
}
/// A note on a built weld: its code, the numbers its words take, and its words, by name.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldStatusNote {
    pub code: String,
    pub values: std::collections::BTreeMap<String, f64>,
    /// Words the note names (hole_under_toe: `part`, the part the hole is in;
    /// concavity_past_standard: `source`, the standard's rows; joints_lost: `why`, the first lost
    /// joint's reason; clash: `part`, the part the bead runs into;
    /// stack_differs: `sheets` and `first`, the parts of that spot's stack and of
    /// spot `first_spot`'s, top sheet first).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub words: std::collections::BTreeMap<String, String>,
}
/// Built: where its picks' names are now. no_longer_fits: its picks are found but a size no longer
/// fits. lost: a part, face or edge it was picked on is gone. ambiguous: a face it was picked on is
/// split into pieces. failed: its picks are found but it does not build there. suppressed: a part,
/// face or edge it was picked on is made by a suppressed or rolled back feature. converted: it is a
/// body now (weld.to_bodies, SY17); deleting that body lays it again. weld.status only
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
    Converted,
}
/// The file a weld export writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeldExportFormat {
    Csv,
    Json,
}
/// What a weld export lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeldReport {
    /// Everything the welds hold, for quality assurance: csv one row a side.
    #[default]
    Qa,
    /// A sheet to inspect by, one row a weld: what is planned for it, its parts' material and
    /// thickness where known, and empty fields for the record of its visual test (ISO 17637 clause 5).
    Inspection,
    /// Weld length and mass together, one row a process and filler; suppressed welds are left out.
    Filler,
    /// The welds of each WPS as one inspection lot, one row a WPS: their length, and how much of it the
    /// tests planned on them cover, by method; suppressed welds are left out.
    NdtLots,
    /// The weld table: one row a weld with its size, length, count, process, filler, quality and mass, and in json the
    /// totals per type and filler and what the parts and the weld metal weigh together; suppressed welds are left out.
    Table,
}
/// The design's saved welds as a list for quality assurance: what each weld's record holds, and the
/// length of its joint, its passes and its mass as its beads lie now (built where they are not at
/// hand). Read only.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldExportParams {
    /// csv or json; left out: by the path's ending, else json.
    pub format: Option<WeldExportFormat>,
    /// qa (left out: this one), inspection, filler, ndt_lots or table; one call writes one of them.
    #[serde(default)]
    pub report: WeldReport,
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
    /// Only welds of these types (fillet, butt, edge, plug, spot, seam, stud, surfacing, tack, interface).
    pub weld_type: Option<Vec<String>>,
    /// Only welds on a body in one of these components, or in a component inside one, by name or id: a weldment
    /// drawn as a component. One that does not exist is refused.
    pub components: Option<Vec<String>>,
    /// Fill each weld's `status` and `status_reason` as weld.status gives them: each weld is found
    /// again on its parts as they are now and built on a copy of the design, which takes longer.
    /// Left out: those columns stay empty.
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
    /// How many rows the csv holds beside its header: one for each side of each weld; in the
    /// inspection sheet one a weld, in the filler list one a process and filler.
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
