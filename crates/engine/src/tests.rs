use cad_geom::det::DetMath;
use solidcraft_geom::MeshGeom;
use std::f64::consts::PI;

use serde_json::Value;
use solidcraft_derive::json;

use crate::*;
#[cfg(test)]
mod weld_tests {
    use super::*;
    /// A spot weld's point keeps its source id through weld.create, a save and an undo (#24180); a
    /// second weld with that id is refused and the design's welds stay as they were.
    #[test]
    fn weld_create_keeps_a_point_s_source_id_and_refuses_it_twice() {
        let mut s = Session::default();
        // two lapped 1 mm sheets, top face at z 2: a spot needs a part under its point
        for (name, z) in [("Lower", 0), ("Upper", 1)] {
            s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 1, "corner": [-10, -30, z], "body_name": name})).unwrap();
        }
        let spot = |id: &str, system: Option<&str>, x: f64| {
            let mut source = json!({"id": id});
            if let Some(system) = system {
                source["system"] = json!(system);
            }
            json!({"weld_type":"spot","process":"21","size":{"d":5},"picks":{"point":[{"point":[x,0,2],"source":source}]}})
        };
        s.execute("weld.create", &spot("SP001", Some("BIW"), 0.)).unwrap();
        s.execute("weld.create", &spot("SP001", None, 20.)).unwrap();
        s.execute("weld.create", &spot("SP001", Some("Fixture"), 40.)).unwrap();
        let ids = |s: &Session| s.doc.welds.iter().flat_map(|w| w.settings.sources().map(ToString::to_string)).collect::<Vec<_>>();
        assert_eq!(ids(&s), ["`SP001` of `BIW`", "`SP001`", "`SP001` of `Fixture`"]);
        let back = solidcraft_doc::format::read(&serde_json::to_string(&s.doc).unwrap()).unwrap();
        assert_eq!(back.welds, s.doc.welds);
        let before = s.doc.welds.clone();
        for (again, why) in [
            (spot("SP001", Some("BIW"), 60.), "`SP001` of `BIW` is already on a point of weld W1"),
            (spot("SP001", None, 60.), "`SP001` is already on a point of weld W2"),
        ] {
            let error = s.execute("weld.create", &again).unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
            assert_eq!(s.doc.welds, before);
        }
        for invalid in [
            json!({"weld_type":"spot","picks":{"point":[{"point":[0,0,0],"source":{"id":""}}]}}),
            json!({"weld_type":"spot","picks":{"point":[{"point":[0,0,0],"source":{"id":"A","path":"C:/x.csv"}}]}}),
            json!({"weld_type":"spot","picks":{"point":[{"point":[0,0,0],"source":{"id":"A"}},{"point":[9,0,0],"source":{"id":"A"}}]}}),
            json!({"weld_type":"stud","picks":{"point":[{"point":[0,0,0],"source":{"id":"A"}}]}}),
        ] {
            assert!(s.execute("weld.create", &invalid).is_err(), "{invalid}");
            assert_eq!(s.doc.welds, before);
        }
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(ids(&s), ["`SP001` of `BIW`", "`SP001`"]);
        s.execute("weld.create", &spot("SP001", Some("Fixture"), 40.)).unwrap();
        assert_eq!(s.doc.welds.len(), 3, "an id is free again once its weld is gone");
    }
    #[test]
    fn weld_review_choices_evaluate_and_reject_hostile_values_atomically() {
        // the settings weld.create saves (a weld needs picks to be saved: these check the values)
        let s = Session::default();
        let settings = |p: Value| crate::cmd::weld::settings_of(&s, &p);
        let mut saved = Vec::new();
        for groove in solidcraft_doc::weld::GROOVES {
            let settings = settings(json!({"weld_type":"butt", "groove":groove, "penetration":"partial", "size":{"h":"1 mm","s":"2 mm"}, "root":"backing_run", "root_gap":"0 mm", "add_fillet":true, "symbol_standard":"iso2553_2019_b"})).unwrap();
            assert_eq!(settings.groove, *groove);
            assert_eq!(settings.size["s"], 2.);
            assert_eq!(settings.root_gap, Some(0.));
            assert!(settings.add_fillet);
            saved.push(settings);
        }
        for root in solidcraft_doc::weld::ROOTS {
            saved.push(settings(json!({"weld_type":"butt", "root":root})).unwrap());
            assert_eq!(saved.last().unwrap().root, *root);
        }
        saved.push(settings(json!({"weld_type":"fillet", "size":{"a":3,"z1":4,"z2":6,"s":5}})).unwrap());
        assert_eq!(saved.last().unwrap().size["z2"], 6.);
        for mode in ["pitch", "count", "points"] {
            saved.push(settings(json!({"weld_type":"tack", "tack_mode":mode})).unwrap());
            assert_eq!(saved.last().unwrap().tack_mode, mode);
        }
        saved.push(settings(json!({"weld_type":"tack","tack_mode":"count","size":{"l":"5 mm","n":"2+3"}})).unwrap());
        assert_eq!(saved.last().unwrap().size["n"], 5.);
        let back: Vec<solidcraft_doc::weld::WeldSettings> = serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
        assert_eq!(back, saved, "read back as saved");
        for invalid in [
            json!({"weld_type":"butt","groove":"unknown"}),
            json!({"weld_type":"butt","penetration":"partial"}),
            json!({"weld_type":"butt","size":{"h":1,"s":2}}),
            json!({"weld_type":"butt","root":"unknown"}),
            json!({"weld_type":"butt","root":"as_welded","picks":{"backing":[{"point":[0,0,0]}]}}),
            json!({"weld_type":"butt","root_gap":-1}),
            json!({"weld_type":"butt","root_gap":"1/0"}),
            json!({"weld_type":"fillet","symbol_standard":"jis"}),
            json!({"weld_type":"fillet","symbol_standard":4}),
            json!({"weld_type":"tack","tack_mode":"unknown"}),
            json!({"weld_type":"tack","tack_mode":"count","size":{"l":5,"n":1.5}}),
            json!({"weld_type":"tack","tack_mode":"count","size":{"l":5,"n":0}}),
            json!({"weld_type":"tack","tack_mode":"count","size":{"l":5,"n":"2 mm"}}),
            json!({"weld_type":"tack","tack_mode":"points","size":{"l":5,"e":40}}),
            json!({"weld_type":"plug","size":{"fill":20}}),
        ] {
            assert!(matches!(settings(invalid.clone()), Err(EngineError::BadParams { .. })), "{invalid}");
        }
    }
    /// The joints found among every part of the design `JOINTS_DESIGN` names, written for a
    /// picture to `JOINTS_OUT` (JSON: each part's edges as polylines, each found run with its
    /// parts and kind). For looking at joint finding on a real design (T352: Test_Frame.sc).
    #[test]
    #[ignore = "writes a picture's data for a design named in JOINTS_DESIGN"]
    fn found_joints_of_a_design_for_a_picture() {
        let (Ok(path), Ok(out)) = (std::env::var("JOINTS_DESIGN"), std::env::var("JOINTS_OUT")) else {
            panic!("set JOINTS_DESIGN and JOINTS_OUT");
        };
        let (doc, saved) = crate::io::read_design_file(&path, None::<fn(crate::io::DesignPreview)>).unwrap();
        let s = Session::opened(doc, saved.as_ref());
        let state = s.model.state();
        let parts: Vec<&solidcraft_kernel::Body> = state.bodies.iter().map(|b| &b.body).collect();
        use solidcraft_doc::weld_joints::{DEFAULT_REACH_MM, FoundJoint, PickedJoint, find_joints, find_joints_among};
        // Where finding among all parts fails, each pair on its own (no third part cutting a
        // run), the pairs that fail named, so the picture shows what is found.
        let joints = find_joints_among(&parts, DEFAULT_REACH_MM).unwrap_or_else(|e| {
            println!("among all parts: {e}; pair by pair");
            let mut out = Vec::new();
            for i in 0..parts.len() {
                for j in i + 1..parts.len() {
                    match find_joints([parts[i], parts[j]], DEFAULT_REACH_MM) {
                        Ok(found) => {
                            out.extend(found.into_iter().map(|joint: FoundJoint| PickedJoint { parts: [i, j], joint, stretch: None, contact: None }))
                        }
                        Err(e) => println!("pair {} / {}: {e}", state.bodies[i].name, state.bodies[j].name),
                    }
                }
            }
            out
        });
        let bodies: Vec<Value> = state
            .bodies
            .iter()
            .map(|b| {
                let edges: Vec<Vec<[f64; 3]>> =
                    b.body.edge_polylines(0.05).unwrap().iter().map(|e| e.iter().map(|p| [p.x, p.y, p.z]).collect()).collect();
                serde_json::json!({"name": b.name, "edges": edges})
            })
            .collect();
        // A run round a bend carries its arc (T347), so the picture draws it round.
        let runs: Vec<Value> = joints
            .iter()
            .map(|j| {
                let arc = j.joint.arc.as_ref().map(|a| serde_json::json!({"centre": a.centre, "axis": a.axis, "radius": a.radius, "sweep": a.sweep}));
                serde_json::json!({"parts": j.parts, "kind": format!("{:?}", j.joint.kind), "path": j.joint.path, "arc": arc})
            })
            .collect();
        println!("{} parts, {} joints", bodies.len(), runs.len());
        std::fs::write(&out, serde_json::json!({"design": path, "parts": bodies, "joints": runs}).to_string()).unwrap();
    }
    #[test]
    fn weld_create_is_a_graphic_and_undoable() {
        let mut s = Session::default();
        let first = crate::tests::tee_weld(&mut s, 0, json!({"size":{"a":"0.25 in"}}));
        let second = crate::tests::tee_weld(&mut s, 1, json!({}));
        let (features, bodies) = (s.doc.features.len(), s.model.state().bodies.len());
        let reply = s.execute("weld.create", &first).unwrap();
        assert_eq!(reply["number"], "W1");
        assert_eq!(s.doc.welds.len(), 1);
        assert_eq!(s.doc.welds[0].settings.size["a"], 6.35);
        assert_eq!(
            s.doc.welds[0].symbol.as_ref().unwrap().arrow_side.as_ref().unwrap().size,
            Some(solidcraft_feature_weld::symbol_drawing::Size::Throat(6.35))
        );
        assert_eq!((s.doc.features.len(), s.model.state().bodies.len()), (features, bodies), "a graphic: no feature, no body");
        assert_eq!(s.execute("weld.create", &second).unwrap()["number"], "W2");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.welds.len(), 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc.welds.is_empty());
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc.welds.len(), 1);
    }
    #[test]
    fn weld_create_hostile_params_leave_document_unchanged() {
        let mut s = Session::default();
        let before = s.doc.clone();
        let cases = [
            json!(null),
            json!([]),
            json!({}),
            json!({"weld_type":7}),
            json!({"weld_type":"unknown"}),
            json!({"weld_type":"fillet","size":{"a":0}}),
            json!({"weld_type":"fillet","size":{"a":-1}}),
            json!({"weld_type":"fillet","size":{"a":100001}}),
            json!({"weld_type":"fillet","size":{"a":"NaN"}}),
            json!({"weld_type":"fillet","size":{"a":"1 / 0"}}),
            json!({"weld_type":"fillet","size":{"a":"2 deg"}}),
            json!({"weld_type":"fillet","size":{"a":[]}}),
            json!({"weld_type":"fillet","size":{"nope":3}}),
            json!({"weld_type":"fillet","size":{}}),
            json!({"weld_type":"fillet","face":"inward"}),
            json!({"weld_type":"fillet","process":7}),
            json!({"weld_type":"fillet","root_side":2}),
            json!({"weld_type":"fillet","ends":3}),
            json!({"weld_type":"fillet","reference_plane":1}),
            json!({"weld_type":"fillet","tack":"yes"}),
            json!({"weld_type":"fillet","pattern_count":1.5}),
            json!({"weld_type":"fillet","pattern_count":10001}),
            json!({"weld_type":"fillet","pattern_pitch":0}),
            json!({"weld_type":"fillet","density":-1}),
            json!({"weld_type":"fillet","picks":{"line":["Edge 1"]}}),
            json!({"weld_type":"fillet","picks":{"unknown":[]}}),
            json!({"weld_type":"fillet","picks":{"line":[{"edge":[0,0,0]}]}}),
            json!({"weld_type":"fillet","picks":{"line":[{"edge":[0,0,0],"body":"missing","index":0}]}}),
            json!({"weld_type":"fillet","picks":{"point":[{"point":[1e10,0,0]}]}}),
            json!({"weld_type":"fillet","symbol":{"arrow_side":null,"other_side":null,"field":false,"all_round":false,"tail":""}}),
        ];
        for p in cases {
            assert!(matches!(s.execute("weld.create", &p), Err(EngineError::BadParams { .. })), "{p}");
            assert_eq!(s.doc, before, "{p}");
        }
    }
    #[test]
    fn weld_all_panel_type_ids_and_delete() {
        let mut s = Session::default();
        for id in solidcraft_doc::weld::TYPES {
            crate::cmd::weld::settings_of(&s, &json!({"weld_type":id})).unwrap();
        }
        for n in 0..2 {
            let weld = crate::tests::tee_weld(&mut s, n, json!({}));
            s.execute("weld.create", &weld).unwrap();
        }
        let id = s.doc.welds[0].id;
        assert_eq!(s.execute("weld.delete", &json!({"id":id})).unwrap()["deleted"], id);
        assert_eq!(s.doc.welds.len(), 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.welds.len(), 2);
        assert_eq!(s.doc.welds[0].id, id);
    }
    #[test]
    fn weld_topology_picks_validate_exact_indices() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
        let body = s.model.state().bodies[0].name.clone();
        // A valid index passes the index check; a lone box's edge is then refused by the build.
        let refused = s.execute("weld.create", &json!({"weld_type":"fillet","picks":{"line":[{"edge":[0,0,0],"body":body,"index":0}]}})).unwrap_err();
        assert!(!refused.to_string().contains("index does not exist"), "{refused}");
        let before = s.doc.clone();
        assert!(s.execute("weld.create", &json!({"weld_type":"fillet","picks":{"line":[{"edge":[0,0,0],"body":body,"index":999999}]}})).is_err());
        assert_eq!(s.doc, before);
    }
    #[test]
    fn weld_whose_bead_cannot_be_built_is_refused_and_not_saved() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
        let body = s.model.state().bodies[0].name.clone();
        let before = s.doc.clone();
        // A lone box's outside edge is no joint: there is nothing to weld.
        let refused = s.execute("weld.create", &json!({"weld_type":"fillet","picks":{"line":[{"edge":[10,10,10],"body":body,"index":0}]}}));
        assert!(matches!(refused, Err(EngineError::BadParams { .. })), "{refused:?}");
        assert_eq!(s.doc, before);
        // A weld with neither picks nor a path would be a symbol only: refused, in words, also as
        // an edit of a saved weld (18 Dec); nothing saved.
        for bare in [json!({"weld_type":"fillet"}), json!({"weld_type":"spot","size":{"d":5}})] {
            let refused = s.execute("weld.create", &bare).unwrap_err().to_string();
            assert!(refused.contains(crate::cmd::weld::NO_PLACE), "{bare}: {refused}");
            assert_eq!(s.doc, before, "{bare}");
        }
        let weld = crate::tests::tee_weld(&mut s, 1, json!({}));
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let saved = s.doc.clone();
        let refused = s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":5},"replace":id})).unwrap_err().to_string();
        assert!(refused.contains(crate::cmd::weld::NO_PLACE), "{refused}");
        assert_eq!(s.doc, saved, "the weld it would replace stays as it was");
        // a long pick list along the web's side running past its end (part 35, 200 points): the
        // first point off the face is refused by number, nothing saved (was saved, then "lost")
        let mut long = crate::tests::tee_weld(&mut s, 2, json!({}));
        let saved = s.doc.clone();
        let side = long["picks"]["line"][0].clone();
        let line = long["picks"]["line"].as_array_mut().unwrap();
        for k in 0..40 {
            let mut p = side.clone();
            p["face"][1] = json!(200.0 + f64::from(k));
            line.push(p);
        }
        let refused = s.execute("weld.create", &long).unwrap_err().to_string();
        assert!(refused.contains("pick 24 in `line` is not on face"), "{refused}");
        assert_eq!(s.doc, saved);
    }
    /// SY20, SY21 (weld test guide): a weld picked by one edge, as weld.create takes it with no
    /// name, is saved named, so a move of its part finds it again (it was "lost": "edge 9 is not
    /// where it was picked"). A weld that does not build any more keeps its last bead drawn (Q24),
    /// but Convert to Bodies refuses it with why instead of converting that old bead.
    #[test]
    fn a_weld_picked_by_an_edge_follows_its_moved_part_and_a_lost_one_is_not_converted() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":200,"width":60,"height":8,"corner":[-100,-30,-8],"operation":"new","body_name":"Plate"})).unwrap();
        s.execute("solid.box", &json!({"length":100,"width":8,"height":40,"corner":[-50,-4,0],"operation":"new","body_name":"Stem","name":"stem"}))
            .unwrap();
        let stem = s.world_state().unwrap().body("Stem").unwrap().body.clone();
        let (edge, _) = stem.nearest_edge([0.0, -4.0, 0.0].into(), 1e-6).unwrap().unwrap();
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":{"line":[{"body":"Stem","index":edge,"edge":[0,-4,0]}]}}))
            .unwrap();
        let pick = &s.doc.welds[0].settings.picks["line"][0];
        assert!(pick.name.as_deref().is_some_and(|n| !n.is_empty()), "saved named: {pick:?}");
        let status = |s: &mut Session| s.execute("weld.status", &json!({})).unwrap()["welds"][0]["status"].as_str().unwrap().to_string();

        // slid 10 mm along the joint: found by its name, built where the stem is now
        s.execute("solid.move", &json!({"bodies":["Stem"],"translate":[10,0,0]})).unwrap();
        assert_eq!(status(&mut s), "built");
        let world = s.world_state().unwrap();
        let shown = s.with_weld_beads(world.clone());
        let bead = shown.bodies[world.bodies.len()..].first().map(|b| b.body.exact_bounds().unwrap()).expect("a bead");
        assert!((bead.min.x - -40.0).abs() < 1e-6 && (bead.max.x - 60.0).abs() < 1e-6, "{bead:?}");

        // made 10 mm higher up, off the plate: its bead is not carried up with it (the pick names
        // the stem only), the weld says how far apart the parts are, and it is not converted. (An
        // edit of its box, not a move: the weld ties the plate its bead touches, 18 Dec, so a move
        // of the stem takes the plate along.)
        s.execute("timeline.edit", &json!({"feature":"stem","set":{"corner":[-50,-4,10]}})).unwrap();
        let r = s.execute("weld.status", &json!({})).unwrap();
        let why = r["welds"][0]["why"].as_str().unwrap_or_default().to_string();
        assert!(why.contains("10.0 mm apart"), "{r}");
        let refused = s.execute("weld.to_bodies", &json!({}));
        assert!(matches!(refused, Err(EngineError::BadParams { .. })), "{refused:?}");
        assert!(s.doc.weld_bodies.is_empty());
        // set down again: built
        s.execute("timeline.edit", &json!({"feature":"stem","set":{"corner":[-50,-4,0]}})).unwrap();
        assert_eq!(status(&mut s), "built");

        // the plate gone: no weld; its last bead stays drawn, but is not converted
        s.execute("selection.delete", &json!({"items":[{"type":"body","name":"Plate"}]})).unwrap();
        assert_ne!(status(&mut s), "built");
        let refused = s.execute("weld.to_bodies", &json!({}));
        assert!(matches!(refused, Err(EngineError::BadParams { .. })), "{refused:?}");
        assert!(s.doc.weld_bodies.is_empty());
    }
    /// F11 (19 Dec): a click on a curved edge lands on its drawn line, up to the display chord off
    /// the exact edge (a fillet round a tube was refused "pick 1 … is not on edge"): taken onto
    /// the edge and placed; a pick farther off is still refused, nothing saved.
    #[test]
    fn a_weld_picked_on_a_curved_edge_off_by_the_drawn_chord_is_placed() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":100,"width":100,"height":8,"corner":[-50,-50,-8],"operation":"new","body_name":"Plate"})).unwrap();
        // a metre long, as Test_Frame's tubes: a chord of about 1 mm, 20 times what the builder takes as on it
        s.execute("solid.cylinder", &json!({"base":[0,0,0],"radius":20,"height":1000,"operation":"new"})).unwrap();
        let world = s.world_state().unwrap();
        let rod = world.bodies.iter().find(|b| b.name != "Plate").expect("the rod");
        let (name, chord) = (rod.name.clone(), rod.display_tol());
        let (c, n) = (30f64.to_radians().det_cos(), 30f64.to_radians().det_sin());
        let (rim, _) = rod.body.nearest_edge([20.0 * c, 20.0 * n, 0.0].into(), 1e-6).unwrap().unwrap();
        let weld = |r: f64| json!({"weld_type":"fillet","size":{"a":4},"picks":{"line":[{"body":name,"index":rim,"edge":[r * c, r * n, 0.0]}]}});
        let before = s.doc.clone();
        let refused = s.execute("weld.create", &weld(25.0)).unwrap_err().to_string();
        assert!(refused.contains("is not on edge"), "{refused}");
        assert_eq!(s.doc, before);
        s.execute("weld.create", &weld(20.0 + solidcraft_doc::weld_build::TOUCH + chord / 2.0)).unwrap();
        let pick = &s.doc.welds[0].settings.picks["line"][0];
        let at = pick.edge.expect("an edge pick");
        assert!(((at[0] * at[0] + at[1] * at[1]).sqrt() - 20.0).abs() < 1e-6 && at[2].abs() < 1e-6, "on the rim: {at:?}");
        assert!(pick.name.as_deref().is_some_and(|n| !n.is_empty()), "saved named: {pick:?}");
    }
    /// WS1 (weld test guide; Alexander 18 Dec): a weld on a sheet is hidden while the sheet is
    /// unfolded flat, says so (not "lost"), is not converted to a body then, and is back after the
    /// refold (weldflathidden).
    #[test]
    fn a_weld_on_a_sheet_unfolded_flat_is_hidden_until_it_is_refolded_weldflathidden() {
        let mut s = Session::default();
        s.execute("sheet.manage_rules", &json!({"name":"S2","thickness":"2 mm","k_factor":0.5,"bend_radius":"2 mm","active":true})).unwrap();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "Base"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [120, 90]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("sheet.flange", &json!({"sketch": "Base"})).unwrap();
        s.execute("sheet.flange", &json!({"edges":[[60,0,2]],"height":"30 mm","angle":"90 deg"})).unwrap();
        let sheet = s.model.state().bodies[0].name.clone();
        let pick = solidcraft_doc::weld::WeldPick {
            point: None,
            edge: None,
            face: Some([60.0, 45.0, 2.0]),
            body: Some(sheet.clone()),
            index: Some(0),
            name: None,
            from_edges: None,
            source: None,
        };
        let mut settings = solidcraft_doc::weld::WeldSettings::default();
        settings.picks.insert("line".into(), vec![pick]);
        s.doc_mut().welds.push(solidcraft_doc::weld::WeldRecord {
            id: 900,
            number: 1,
            label: None,
            settings,
            symbol: None,
            symbol_place: None,
            suppressed: false,
            symbol_deleted: false,
        });
        s.execute("sheet.unfold", &json!({"body": sheet})).unwrap();
        let r = s.execute("weld.status", &json!({})).unwrap();
        let why = r["welds"][0]["why"].as_str().unwrap_or_default().to_string();
        assert!(r["welds"][0]["status"] == "suppressed" && why.contains("unfolded flat"), "{r}");
        let refused = s.execute("weld.to_bodies", &json!({})).map(|_| ()).unwrap_err().to_string();
        assert!(refused.contains("unfolded flat"), "{refused}");
        assert!(s.doc.weld_bodies.is_empty());
        s.execute("sheet.refold", &json!({"body": sheet})).unwrap();
        let r = s.execute("weld.status", &json!({})).unwrap();
        assert!(!r["welds"][0]["why"].as_str().unwrap_or_default().contains("unfolded"), "{r}");
    }
    /// A plate and a stem standing on it (x -50..50, foot edge on y = -4), a fillet picked by that
    /// edge, as weld.create takes it.
    fn stem_on_plate_welded() -> Session {
        let mut s = Session::default();
        s.execute(
            "solid.box",
            &json!({"length":200,"width":60,"height":8,"corner":[-100,-30,-8],"operation":"new","name":"plate","body_name":"Plate"}),
        )
        .unwrap();
        s.execute("solid.box", &json!({"length":100,"width":8,"height":40,"corner":[-50,-4,0],"operation":"new","name":"stem","body_name":"Stem"}))
            .unwrap();
        let stem = s.world_state().unwrap().body("Stem").unwrap().body.clone();
        let (edge, _) = stem.nearest_edge([0.0, -4.0, 0.0].into(), 1e-6).unwrap().unwrap();
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":{"line":[{"body":"Stem","index":edge,"edge":[0,-4,0]}]}}))
            .unwrap();
        s
    }
    /// The low and high corners of the one bead the design's one weld draws now.
    fn one_bead(s: &Session) -> ([f64; 3], [f64; 3]) {
        let world = s.world_state().unwrap();
        let shown = s.with_weld_beads(world.clone());
        let [bead] = &shown.bodies[world.bodies.len()..] else { panic!("{} beads", shown.bodies.len() - world.bodies.len()) };
        let b = bead.body.exact_bounds().unwrap();
        ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z])
    }
    /// Item 20 (weld test guide, workflows): ordinary edits no longer lose a weld. Its part renamed:
    /// the pick follows the new name (all 9 types were "part is gone"); a butt between square plates
    /// keeps its arrow side when a far edge of a plate is chamfered (the smaller top face was read
    /// as no side any more, the bottom taken: "outer face 0 is not on the arrow side")
    /// (weldfollowsedits).
    #[test]
    fn a_weld_follows_a_renamed_part_and_a_butt_a_chamfered_plate_weldfollowsedits() {
        let mut s = stem_on_plate_welded();
        s.execute("body.rename", &json!({"body":"Stem","name":"Rib"})).unwrap();
        assert_eq!(s.doc.welds[0].settings.picks["line"][0].body.as_deref(), Some("Rib"));
        let r = s.execute("weld.status", &json!({})).unwrap();
        assert_eq!(r["welds"][0]["status"], "built", "{r}");

        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":200,"width":100,"height":10,"corner":[0,0,0],"operation":"new","body_name":"PlateA"})).unwrap();
        s.execute("solid.box", &json!({"length":200,"width":100,"height":10,"corner":[0,102,0],"operation":"new","body_name":"PlateB"})).unwrap();
        let a = s.world_state().unwrap().body("PlateA").unwrap().body.clone();
        let (_, end) = a.nearest_face([100.0, 100.0, 5.0].into()).unwrap();
        s.execute("weld.create", &json!({"weld_type":"butt","groove":"v","picks":{"groove":[{"body":"PlateA","index":end,"face":[100,100,5]}]}}))
            .unwrap();
        s.execute("solid.chamfer", &json!({"body":"PlateA","edges":[[100,0,10]],"distance":2})).unwrap();
        let r = s.execute("weld.status", &json!({})).unwrap();
        assert_eq!(r["welds"][0]["status"], "built", "{r}");
    }
    /// BF03 (weld test guide): a butt weld with no groove named takes the groove its plates are
    /// cut to, as the Weld panel reads it: square plates 6 thick and 6 apart build as a square
    /// butt (up to 8 mm), not refused at a single-V's 4 mm (buttgrooveread).
    #[test]
    fn a_butt_weld_with_no_groove_named_takes_the_square_its_plates_are_cut_to_buttgrooveread() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":97,"width":60,"height":6,"corner":[-100,-30,0],"operation":"new","body_name":"PlateA"})).unwrap();
        s.execute("solid.box", &json!({"length":97,"width":60,"height":6,"corner":[3,-30,0],"operation":"new","body_name":"PlateB"})).unwrap();
        let a = s.world_state().unwrap().body("PlateA").unwrap().body.clone();
        let (_, end) = a.nearest_face([-3.0, 0.0, 3.0].into()).unwrap();
        s.execute("weld.create", &json!({"weld_type":"butt","picks":{"groove":[{"body":"PlateA","index":end,"face":[-3,0,3]}]}})).unwrap();
        assert_eq!(s.doc.welds[0].settings.groove, "square");
        let r = s.execute("weld.status", &json!({})).unwrap();
        assert_eq!(r["welds"][0]["status"], "built", "{r}");
        // a V named by hand on the same plates keeps the V's limit
        let refused =
            s.execute("weld.create", &json!({"weld_type":"butt","groove":"v","picks":{"groove":[{"body":"PlateA","index":end,"face":[-3,0,3]}]}}));
        assert!(refused.is_err_and(|e| e.to_string().contains("at most 4.0 mm")), "a V on 6 mm gap is refused at 4 mm");
        // the Weld panel's kept preview of the square butt is not taken for the V asked at OK: the
        // groove sets the gap limit, so the V is still refused, and nothing is saved
        let square = json!({"weld_type":"butt","groove":"square","picks":{"groove":[{"body":"PlateA","index":end,"face":[-3,0,3]}]}});
        let (settings, world) = s.weld_preview_plan(&square).unwrap().expect("a place");
        let beads = s.weld_preview(&square).unwrap();
        assert!(!beads.is_empty());
        s.keep_weld_preview(settings, &world, beads, Vec::new().into());
        let before = s.doc.clone();
        let refused =
            s.execute("weld.create", &json!({"weld_type":"butt","groove":"v","picks":{"groove":[{"body":"PlateA","index":end,"face":[-3,0,3]}]}}));
        assert!(refused.is_err_and(|e| e.to_string().contains("at most 4.0 mm")), "the square's preview is not the V's bead");
        assert_eq!(s.doc, before);
    }
    /// WW1 (weld test guide, workflows): one fillet along two stems' feet; one stem deleted, the
    /// other joint is still built and the weld says which joint went, instead of the whole weld
    /// lost with no word (weldjointslost).
    #[test]
    fn a_weld_keeps_its_other_joints_when_one_part_is_deleted_weldjointslost() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":200,"width":60,"height":8,"corner":[-100,-30,-8],"operation":"new","body_name":"Plate"})).unwrap();
        s.execute("solid.box", &json!({"length":40,"width":8,"height":40,"corner":[-80,-4,0],"operation":"new","body_name":"Left"})).unwrap();
        s.execute("solid.box", &json!({"length":40,"width":8,"height":40,"corner":[40,-4,0],"operation":"new","body_name":"Right"})).unwrap();
        let world = s.world_state().unwrap();
        let edge = |name: &str, x: f64| world.body(name).unwrap().body.nearest_edge([x, -4.0, 0.0].into(), 1e-6).unwrap().unwrap().0;
        let picks =
            json!([{"body":"Left","index":edge("Left", -60.0),"edge":[-60,-4,0]},{"body":"Right","index":edge("Right", 60.0),"edge":[60,-4,0]}]);
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":{"line":picks}})).unwrap();
        s.execute("selection.delete", &json!({"items":[{"type":"body","name":"Right"}]})).unwrap();
        let r = s.execute("weld.status", &json!({})).unwrap();
        assert_eq!(r["welds"][0]["status"], "built", "{r}");
        assert!(r["welds"][0]["notes"].as_array().is_some_and(|n| n.iter().any(|n| n["code"] == "joints_lost")), "{r}");
        let (_, high) = one_bead(&s);
        assert!(high[0] < 0.0, "only the left stem's joint: {high:?}");
        assert_eq!(s.doc.welds[0].settings.picks["line"].len(), 2, "the lost joint's pick stays for its part's return");
    }
    /// WW6 (weld test guide, workflows): a notch cut through the plate under the bead's end (x 30
    /// to 50, beside the stem): the fillet is built on the rest of the joint, x -50 to 30, not
    /// refused whole as "legs up to 0.00 mm fit" (weldnotchend).
    #[test]
    fn a_fillet_over_a_notch_under_its_end_is_built_on_the_rest_weldnotchend() {
        let mut s = stem_on_plate_welded();
        s.execute("solid.box", &json!({"length":20,"width":26,"height":8,"corner":[30,-30,-8],"operation":"cut","name":"notch"})).unwrap();
        let r = s.execute("weld.status", &json!({})).unwrap();
        assert_eq!(r["welds"][0]["status"], "built", "{r}");
        let (low, high) = one_bead(&s);
        assert!((low[0] - -50.0).abs() < 1e-3 && (high[0] - 30.0).abs() < 1e-3, "{low:?} {high:?}");
    }
    /// SY21 (weld test guide; his ruling, 18 Dec): the plate made 4 mm thicker under the stem, which
    /// is left sunk into it: the fillet is built where the stem comes out of the plate's new top
    /// (z 4), the overlap told, not refused as parts "4.0 mm apart" (weldsunkweb).
    #[test]
    fn a_fillet_on_a_stem_sunk_into_its_thickened_plate_is_built_at_the_new_top_weldsunkweb() {
        let mut s = stem_on_plate_welded();
        s.execute("timeline.edit", &json!({"feature":"plate","set":{"height":12}})).unwrap();
        let r = s.execute("weld.status", &json!({})).unwrap();
        assert_eq!(r["welds"][0]["status"], "built", "{r}");
        let (low, high) = one_bead(&s);
        assert!((low[2] - 4.0).abs() < 1e-3 && high[1] <= -4.0 + 1e-6, "{low:?} {high:?}");
    }
    /// W78: a weld converted to a body: the bead's own shape in the weld's colour, listed with the
    /// design's bodies; the weld stays and draws no bead of its own beside it. The body keeps the
    /// process's look until a feature changes its shape. Deleting the body, or undo, brings the
    /// bead back. A suppressed weld is left out and named; a weld converted twice is refused.
    #[test]
    fn a_weld_converted_to_a_body_keeps_its_look_until_it_is_changed() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":100,"width":60,"height":8,"corner":[-50,-30,-8],"operation":"new","body_name":"Plate"})).unwrap();
        s.execute("solid.box", &json!({"length":100,"width":8,"height":40,"corner":[-50,-4,0],"operation":"new","body_name":"Stem"})).unwrap();
        let state = s.world_state().unwrap();
        let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
            let body = &state.body(name).unwrap().body;
            let index = (0..body.face_count())
                .find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
                .unwrap();
            json!({"face":p,"body":name,"index":index})
        };
        let line = [face("Plate", [0.0, 0.0, 1.0], [0.0, -20.0, 0.0]), face("Stem", [0.0, -1.0, 0.0], [0.0, -4.0, 20.0])];
        s.execute("weld.create", &json!({"weld_type":"fillet","process":"135","size":{"a":4},"picks":{"line":line}})).unwrap();
        let far = [face("Plate", [0.0, 0.0, 1.0], [0.0, 20.0, 0.0]), face("Stem", [0.0, 1.0, 0.0], [0.0, 4.0, 20.0])];
        s.execute("weld.create", &json!({"weld_type":"fillet","picks":{"line":far}})).unwrap();
        let (id, other) = (s.doc.welds[0].id, s.doc.welds[1].id);
        s.execute("weld.suppress", &json!({"ids":[other],"suppressed":true})).unwrap();
        s.doc_mut().welds[0].settings.bead_colour = Some([200, 30, 30]);
        let beads = |s: &Session| {
            let world = s.world_state().unwrap();
            let bodies = world.bodies.len();
            s.with_weld_beads(world).bodies.len() - bodies
        };
        let volume = s.with_weld_beads(s.world_state().unwrap()).bodies[2].body.volume_at(1e-9).unwrap();
        assert_eq!(beads(&s), 1);

        let made = s.execute("weld.to_bodies", &json!({})).unwrap();
        assert_eq!(made["skipped"][0]["id"], other, "{made}");
        let name = made["converted"][0]["body"].as_str().unwrap().to_string();
        assert_eq!((s.doc.welds.len(), beads(&s)), (2, 0), "the weld stays, its bead is the body now");
        assert!(s.converted_welds().contains(&id));
        let world = s.world_state().unwrap();
        assert_eq!(world.bodies.len(), 3);
        let body = &world.body(&name).unwrap().body;
        assert!((body.volume_at(1e-9).unwrap() - volume).abs() <= 1e-6 * volume);
        assert_eq!(body.color().map(|c| c.map(|v| (v * 255.0).round() as u8)), Some([200, 30, 30]));
        assert_eq!(s.weld_bead_looks().get(&name).map(|l| l.1), Some(Some([200, 30, 30])), "its process's look");
        assert!(s.execute("weld.to_bodies", &json!({"ids":[id]})).is_err(), "it is a body already");

        // a cut through it changes its shape: the look goes, the body and the converted weld stay
        s.execute("solid.box", &json!({"length":10,"width":60,"height":60,"corner":[-5,-60,-10],"operation":"cut","targets":[name]})).unwrap();
        assert!(s.world_state().unwrap().body(&name).is_some());
        assert!(!s.weld_bead_looks().contains_key(&name));
        assert_eq!(beads(&s), 0);
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.weld_bead_looks().contains_key(&name));

        // the body deleted: the weld draws its bead again, and converts again
        s.execute("selection.delete", &json!({"items":[{"type":"body","name":name}]})).unwrap();
        assert_eq!((s.world_state().unwrap().bodies.len(), beads(&s)), (2, 1));
        s.execute("weld.to_bodies", &json!({"ids":[id]})).unwrap();
        assert_eq!((s.world_state().unwrap().bodies.len(), beads(&s)), (3, 0));
        for _ in 0..3 {
            s.execute("edit.undo", &json!({})).unwrap();
        }
        assert_eq!((s.world_state().unwrap().bodies.len(), beads(&s)), (2, 1), "one undo step each");
        assert!(s.doc.weld_bodies.is_empty());
    }
    #[test]
    fn weld_beads_are_drawn_weld_blue_hidden_by_their_eyes_and_never_bodies() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":100,"width":60,"height":8,"corner":[-50,-30,-8],"operation":"new","body_name":"Plate"})).unwrap();
        s.execute("solid.box", &json!({"length":100,"width":8,"height":40,"corner":[-50,-4,0],"operation":"new","body_name":"Stem"})).unwrap();
        let state = s.world_state().unwrap();
        let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
            let body = &state.body(name).unwrap().body;
            let index = (0..body.face_count())
                .find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
                .unwrap();
            json!({"face":p,"body":name,"index":index})
        };
        let line = [face("Plate", [0.0, 0.0, 1.0], [0.0, -20.0, 0.0]), face("Stem", [0.0, -1.0, 0.0], [0.0, -4.0, 20.0])];
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":{"line":line}})).unwrap();
        let id = s.doc.welds[0].id;
        assert_eq!(s.doc.features.len(), 2, "a weld adds no feature");
        let world = s.world_state().unwrap();
        assert_eq!(world.bodies.len(), 2, "a bead is no body of the design");
        let shown = s.with_weld_beads(world.clone());
        let beads: Vec<_> = shown.bodies.iter().skip(2).collect();
        assert!(!beads.is_empty(), "the fillet draws its bead: {:?}", s.weld_problem(id));
        for bead in &beads {
            assert_eq!(s.weld_of_body(&bead.name), Some(id));
            let [r, g, b] = solidcraft_doc::weld_process::BLUE.map(|c| f32::from(c) / 255.0);
            assert_eq!(bead.body.color(), Some([r, g, b]));
        }
        assert!(Arc::ptr_eq(&s.with_weld_beads(world.clone()), &shown), "unchanged welds draw the same world");
        // W68: another colour recolours the beads as they are, with no build; none is weld blue again
        for (colour, seen) in [(Some([200u8, 30, 30]), [200u8, 30, 30]), (None, solidcraft_doc::weld_process::BLUE)] {
            s.doc_mut().welds[0].settings.bead_colour = colour;
            let recoloured = s.with_weld_beads(world.clone());
            for (bead, was) in recoloured.bodies.iter().skip(2).zip(&beads) {
                assert_eq!(bead.body.color(), Some(seen.map(|c| f32::from(c) / 255.0)));
                assert!(bead.body.same_shape(&was.body), "the same bead, not built again");
            }
        }
        // W73: its process's look, for the view; none with the texture off
        assert!(s.weld_bead_looks().is_empty(), "no process, no look");
        s.doc_mut().welds[0].settings.process = Some("135".into());
        let _ = s.with_weld_beads(world.clone());
        assert_eq!(s.weld_bead_looks().len(), beads.len());
        s.doc_mut().welds[0].settings.plain_texture = true;
        let _ = s.with_weld_beads(world.clone());
        assert!(s.weld_bead_looks().is_empty());
        s.set_weld_hidden(id, true);
        assert!(Arc::ptr_eq(&s.with_weld_beads(world.clone()), &world));
        s.set_weld_hidden(id, false);
        s.set_welds_folder_hidden(true);
        assert!(Arc::ptr_eq(&s.with_weld_beads(world.clone()), &world));
        s.set_welds_folder_hidden(false);
        assert_eq!(s.with_weld_beads(world).bodies.len(), shown.bodies.len());
        // The panel's preview builds the same bead and saves nothing; a butt on a T is refused.
        let before = s.doc.clone();
        let preview = s.weld_preview(&json!({"weld_type":"fillet","size":{"a":4},"picks":{"line":line}})).unwrap();
        assert_eq!(preview.len(), beads.len());
        assert_eq!(s.doc, before);
        assert!(s.weld_preview(&json!({"weld_type":"butt","picks":{"groove":line}})).is_err());
        assert!(s.weld_preview(&json!({"weld_type":"fillet"})).unwrap().is_empty(), "no picks: no preview");
    }
    #[test]
    fn moving_a_part_builds_again_only_the_welds_near_it() {
        let mut s = Session::default();
        // two T joints 500 mm apart, a fillet in each
        let tees = [(0.0, "Plate A", "Stem A"), (500.0, "Plate B", "Stem B")];
        for (x, plate, stem) in tees {
            s.execute("solid.box", &json!({"length":100,"width":60,"height":8,"corner":[x - 50.0,-30,-8],"operation":"new","body_name":plate}))
                .unwrap();
            s.execute("solid.box", &json!({"length":100,"width":8,"height":40,"corner":[x - 50.0,-4,0],"operation":"new","body_name":stem})).unwrap();
        }
        let state = s.world_state().unwrap();
        let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
            let body = &state.body(name).unwrap().body;
            let index = (0..body.face_count())
                .find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
                .unwrap();
            json!({"face":p,"body":name,"index":index})
        };
        for (x, plate, stem) in tees {
            let line = [face(plate, [0.0, 0.0, 1.0], [x, -20.0, 0.0]), face(stem, [0.0, -1.0, 0.0], [x, -4.0, 20.0])];
            s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":{"line":line}})).unwrap();
        }
        let beads = |s: &Session| {
            let world = s.world_state().unwrap();
            let shown = s.with_weld_beads(world.clone());
            shown.bodies[world.bodies.len()..].to_vec()
        };
        let before = beads(&s);
        assert_eq!(before.len(), 2, "{:?}", before.iter().map(|b| &b.name).collect::<Vec<_>>());
        s.execute("solid.move", &json!({"bodies":["Stem A"],"translate":[5,0,0]})).unwrap();
        let after = beads(&s);
        assert_eq!(after.len(), 2);
        assert!(!after[0].body.same_shape(&before[0].body), "the weld on the moved stem moves with it (its plate goes too: welded)");
        assert!(after[1].body.same_shape(&before[1].body), "the weld 500 mm from it is kept as it was");
    }
    #[test]
    fn a_moved_parts_welds_are_carried_and_stop_fitting_past_the_gap_tolerance() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":200,"width":60,"height":8,"corner":[-100,-30,-8],"operation":"new","body_name":"Plate"})).unwrap();
        s.execute("solid.box", &json!({"length":100,"width":8,"height":40,"corner":[-50,-4,0],"operation":"new","body_name":"Stem"})).unwrap();
        let state = s.world_state().unwrap();
        let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
            let body = &state.body(name).unwrap().body;
            let index = (0..body.face_count())
                .find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
                .unwrap();
            json!({"face":p,"body":name,"index":index})
        };
        let line = [face("Plate", [0.0, 0.0, 1.0], [0.0, -20.0, 0.0]), face("Stem", [0.0, -1.0, 0.0], [0.0, -4.0, 20.0])];
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":{"line":line}})).unwrap();
        let world = s.world_state().unwrap();
        let _ = s.with_weld_beads(world.clone());
        let shift = |x: f64, y: f64, z: f64| {
            let mut m = solidcraft_doc::IDENTITY;
            m[3] = [x, y, z, 1.0];
            m
        };
        let carried = s.welds_carried_by(&world, &["Stem".to_string()]);
        assert_eq!(carried.len(), 1, "the stem's fillet goes with it");
        let weld = &carried[0];
        assert!(!weld.beads.is_empty());
        assert!(weld.fits(&solidcraft_doc::IDENTITY), "where it was built");
        assert!(weld.fits(&shift(10.0, 0.0, 0.0)), "slid along the joint, on the longer plate still");
        assert!(weld.fits(&shift(0.0, 0.0, 0.2)), "a gap within ISO 5817 level C");
        assert!(!weld.fits(&shift(0.0, 0.0, 5.0)), "lifted 5 mm off the plate");
        assert!(weld.fits(&shift(0.0, 10.0, 0.0)), "pushed across the plate, on it still");
        assert!(!weld.fits(&shift(0.0, 0.0, -3.0)), "pushed 3 mm into the plate");
        let both = s.welds_carried_by(&world, &["Plate".to_string(), "Stem".to_string()]);
        assert!(both.len() == 1 && both[0].fits(&shift(0.0, 0.0, 50.0)), "both parts moved: the weld moves whole");
        s.set_weld_hidden(s.doc.welds[0].id, true);
        assert!(s.welds_carried_by(&world, &["Stem".to_string()]).is_empty(), "a hidden weld is not drawn");
    }
    /// A part whose face changed shape while its vertices stayed (a stem's arc side bent further,
    /// its ends kept) is no weldment moved as one: its weld's beads are built again, not carried
    /// over by the identity motion its unchanged vertices give.
    #[test]
    fn a_part_whose_face_changed_shape_with_its_vertices_kept_does_not_carry_its_beads() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":200,"width":60,"height":8,"corner":[-100,-30,-8],"operation":"new","body_name":"Plate"})).unwrap();
        s.execute("sketch.create", &json!({"plane":"XY","name":"Foot"})).unwrap();
        s.execute("sketch.line", &json!({"points":[[50,0],[50,-4],[-50,-4],[-50,0]]})).unwrap();
        s.execute("sketch.arc.three_point", &json!({"start":[-50,0],"end":[50,0],"through":[0,5],"id":"a1"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance":40})).unwrap();
        let stem = s.model.state().bodies.iter().find(|b| b.name != "Plate").expect("the stem").name.clone();
        let pick = |body: &str| solidcraft_doc::weld::WeldPick {
            point: None,
            edge: None,
            face: Some([0.0, 0.0, 0.0]),
            body: Some(body.into()),
            index: Some(0),
            name: None,
            from_edges: None,
            source: None,
        };
        let mut settings = solidcraft_doc::weld::WeldSettings::default();
        settings.picks.insert("line".into(), vec![pick("Plate"), pick(&stem)]);
        let was = s.world_state().unwrap();
        s.execute("sketch.edit", &json!({"sketch":"Foot"})).unwrap();
        s.execute("sketch.delete", &json!({"entities":["a1"]})).unwrap();
        s.execute("sketch.arc.three_point", &json!({"start":[-50,0],"end":[50,0],"through":[0,12]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let now = s.world_state().unwrap();
        let (a, b) = (&was.body(&stem).unwrap().body, &now.body(&stem).unwrap().body);
        assert_eq!((a.vertex_count(), a.face_count()), (b.vertex_count(), b.face_count()), "the same vertices and faces");
        assert!(solidcraft_doc::weld_beads::carried_motion(&settings, &was, &now).is_none(), "the beads are built again");
        // the same parts moved as one are carried
        s.execute("solid.move", &json!({"bodies":["Plate", stem],"translate":[5,0,0]})).unwrap();
        assert!(solidcraft_doc::weld_beads::carried_motion(&settings, &now, &s.world_state().unwrap()).is_some());
    }
    /// Welded parts act as one fixed joint (#24180): moving or aligning one moves the parts welded
    /// to it in the same feature, and its beads are carried by the move, not built again. A copy
    /// takes only what it names; a target on a welded part is refused.
    #[test]
    fn welded_parts_move_as_one_and_carry_their_beads() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":100,"width":60,"height":8,"corner":[-50,-30,-8],"operation":"new","body_name":"Plate"})).unwrap();
        s.execute("solid.box", &json!({"length":100,"width":8,"height":40,"corner":[-50,-4,0],"operation":"new","body_name":"Stem"})).unwrap();
        s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"corner":[200,0,0],"operation":"new","body_name":"Block"})).unwrap();
        let state = s.world_state().unwrap();
        let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
            let body = &state.body(name).unwrap().body;
            let index = (0..body.face_count())
                .find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
                .unwrap();
            json!({"face":p,"body":name,"index":index})
        };
        let line = [face("Plate", [0.0, 0.0, 1.0], [0.0, -20.0, 0.0]), face("Stem", [0.0, -1.0, 0.0], [0.0, -4.0, 20.0])];
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":{"line":line}})).unwrap();
        let beads = |s: &Session| {
            let world = s.world_state().unwrap();
            let shown = s.with_weld_beads(world.clone());
            (world.clone(), shown.bodies[world.bodies.len()..].to_vec())
        };
        let min_x = |w: &Arc<solidcraft_doc::ModelState>, name: &str| w.body(name).unwrap().body.exact_bounds().unwrap().min.x;
        let (was, before) = beads(&s);
        assert!(!before.is_empty());

        let r = s.execute("solid.move", &json!({"bodies":["Stem"],"translate":[5,0,0]})).unwrap();
        assert!(r["note"].as_str().is_some_and(|n| n.contains("`Plate` (W1)")), "{r}");
        let (now, after) = beads(&s);
        for (name, x) in [("Plate", -45.0), ("Stem", -45.0), ("Block", 200.0)] {
            assert!((min_x(&now, name) - x).abs() < 1e-9, "{name} at {}", min_x(&now, name));
        }
        let m = solidcraft_doc::weld_beads::carried_motion(&s.doc.welds[0].settings, &was, &now).expect("the parts moved as one");
        assert!(m[3].iter().zip([5.0, 0.0, 0.0, 1.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{m:?}");
        assert_eq!(after.len(), before.len());
        for (a, b) in after.iter().zip(&before) {
            let (a, b) = (a.body.exact_bounds().unwrap(), b.body.exact_bounds().unwrap());
            assert!((a.min.x - b.min.x - 5.0).abs() < 1e-9 && (a.max.z - b.max.z).abs() < 1e-9, "{a:?} from {b:?}");
        }

        // A copy takes only what it names.
        let r = s.execute("solid.move", &json!({"bodies":["Stem"],"translate":[0,0,100],"copy":true})).unwrap();
        assert!(r["note"].as_str().is_none_or(|n| !n.contains("W1")), "{r}");
        assert!((min_x(&s.world_state().unwrap(), "Plate") + 45.0).abs() < 1e-9);

        // Aligning the stem onto the block takes the plate along; onto the plate it is refused.
        let before = s.doc.clone();
        let err = s.execute("solid.align", &json!({"bodies":["Stem"],"from_face":[5,-4,20],"to_face":[0,-20,0]})).unwrap_err().to_string();
        assert!(err.contains("`Plate`, which W1 welds"), "{err}");
        assert_eq!(s.doc, before);
        let r = s.execute("solid.align", &json!({"bodies":["Stem"],"from_face":[5,-4,20],"to_face":[200,10,10]})).unwrap();
        assert!(r["note"].as_str().is_some_and(|n| n.contains("`Plate` (W1)")), "{r}");
    }
    #[test]
    fn weld_edit_replaces_the_weld_keeping_its_identity_and_number() {
        let mut s = Session::default();
        let first = crate::tests::tee_weld(&mut s, 0, json!({"size":{"a":3}}));
        s.execute("weld.create", &first).unwrap();
        let second = crate::tests::tee_weld(&mut s, 1, json!({}));
        s.execute("weld.create", &second).unwrap();
        let (id, number) = (s.doc.welds[0].id, s.doc.welds[0].number);
        let mut edited = first.clone();
        edited["size"] = json!({"a":5});
        edited["replace"] = json!(id);
        let reply = s.execute("weld.create", &edited).unwrap();
        assert_eq!(reply["id"], id);
        assert_eq!(reply["number"], format!("W{number}"));
        assert_eq!(s.doc.welds.len(), 2);
        assert_eq!(s.doc.welds[0].settings.size["a"], 5.);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.welds[0].settings.size["a"], 3.);
        let before = s.doc.clone();
        edited["replace"] = json!(999_999);
        assert!(s.execute("weld.create", &edited).is_err());
        assert_eq!(s.doc, before);
    }
    #[test]
    fn a_background_tab_lets_go_of_its_weld_beads_kernel_forms() {
        // CodeRabbit on #29046: the beads are not in the model's state, so a tab sent to the
        // background let go of its parts' kernel forms but kept the beads'. They go too, and come
        // back when the bead is used again
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":100,"width":100,"height":10,"corner":[0,0,0],"body_name":"Base"})).unwrap();
        s.execute("solid.box", &json!({"length":100,"width":10,"height":60,"corner":[0,45,10],"operation":"new","body_name":"Stem"})).unwrap();
        let picks = json!({"line":[{"face":[50,30,10],"body":"Base","index":0},{"face":[50,45,40],"body":"Stem","index":3}]});
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":"4 mm"},"face":"flat","picks":picks})).unwrap();
        let bead = s.weld_beads()[0].clone();
        let volume = bead.body.volume_at(1e-6).unwrap();
        assert!(bead.body.holds_kernel_form(), "measuring the bead builds its kernel form");
        let forms = s.release_background_forms();
        assert!(!forms.is_empty());
        assert!(!bead.body.holds_kernel_form(), "the bead's kernel form is let go with the tab's");
        assert!(!s.weld_beads()[0].body.holds_kernel_form());
        // built again on use, the same bead
        assert!(s.weld_beads()[0].body.reads_back().is_ok());
        assert!(s.weld_beads()[0].body.holds_kernel_form(), "using the bead builds its kernel form again");
        assert!((s.weld_beads()[0].body.volume_at(1e-6).unwrap() - volume).abs() < 1e-9 * volume);
    }
    #[test]
    fn a_built_weld_s_bead_is_drawn_in_a_design_with_components() {
        // #24180 W77: with a component placed, the weld's bead is drawn as before, where its
        // parts are (a weld is no component's, so the root's place, the identity), and is still
        // no body of the world
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":100,"width":100,"height":10,"corner":[0,0,0],"body_name":"Base"})).unwrap();
        s.execute("solid.box", &json!({"length":100,"width":10,"height":60,"corner":[0,45,10],"operation":"new","body_name":"Stem"})).unwrap();
        let c = s.execute("component.create", &json!({"name": "Bracket", "grounded": false})).unwrap();
        let occ = c["occurrence"].as_u64().unwrap();
        s.execute("solid.box", &json!({"corner":[200,0,0],"length":10,"width":10,"height":10,"body_name":"Lug"})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": occ, "translate": [0, 50, 0]})).unwrap();
        assert!(!s.doc.occurrences.is_empty());
        let picks = json!({"line":[{"face":[50,30,10],"body":"Base","index":0},{"face":[50,45,40],"body":"Stem","index":3}]});
        let id =
            s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":"4 mm"},"face":"flat","picks":picks})).unwrap()["id"].as_u64().unwrap();
        let names = |st: &solidcraft_doc::ModelState| st.bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        let world = s.world_state().unwrap();
        assert!(!names(&world).iter().any(|n| n.contains("W1")), "{:?}", names(&world));
        let drawn = s.drawn_world_state().unwrap();
        assert_eq!(names(&drawn), [names(&world), vec!["W1 fillet 1".to_owned()]].concat());
        // where the builder made it, along the joint between the root's parts
        let bead = drawn.body("W1 fillet 1").unwrap().mesh().bounds();
        let built = s.weld_beads()[0].mesh().bounds();
        assert_eq!((bead.min, bead.max), (built.min, built.max));
        assert!(bead.min.y > 39.0 && bead.max.y <= 45.0 + 1e-6 && bead.min.z >= 10.0 - 1e-6, "{bead:?}");
        // the Lug is placed by its occurrence as before
        assert!((drawn.body("Lug").unwrap().mesh().bounds().min.y - 50.0).abs() < 1e-9);
        // the same picture until the world or the beads change: meshed once
        assert!(std::sync::Arc::ptr_eq(&drawn, &s.drawn_world_state().unwrap()));
        s.execute("weld.delete", &json!({"id": id})).unwrap();
        assert!(std::sync::Arc::ptr_eq(&s.drawn_world_state().unwrap(), &s.world_state().unwrap()));
    }
    #[test]
    fn a_built_weld_s_bead_is_shown_but_not_measured_or_exported() {
        // #15131: a fillet weld in a tee's corner builds its bead for the Welds folder, display
        // only: not a body of the design, not in the volume, the STEP file or the STL file;
        // gone with an undo or a delete
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":100,"width":100,"height":10,"corner":[0,0,0],"body_name":"Base"})).unwrap();
        s.execute("solid.box", &json!({"length":100,"width":10,"height":60,"corner":[0,45,10],"operation":"new","body_name":"Stem"})).unwrap();
        let volume = |s: &mut Session| s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
        let parts = volume(&mut s);
        let dir = super::Folder::new("weld-bead-export");
        let stl = |s: &mut Session, name: &str| {
            let path = dir.0.join(name);
            s.execute("file.export_stl", &json!({"path": path.to_string_lossy(), "ascii": true})).unwrap();
            // the facets, without the `solid`/`endsolid` lines that carry the file's name
            std::fs::read_to_string(&path)
                .unwrap()
                .lines()
                .filter(|l| !l.starts_with("solid") && !l.starts_with("endsolid"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let parts_stl = stl(&mut s, "parts.stl");
        let picks = json!({"line":[{"face":[50,30,10],"body":"Base","index":0},{"face":[50,45,40],"body":"Stem","index":3}]});
        let id =
            s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":"4 mm"},"face":"flat","picks":picks})).unwrap()["id"].as_u64().unwrap();
        let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names, ["Base", "Stem"]);
        let beads = s.weld_beads();
        assert_eq!(beads.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["W1 fillet 1"]);
        // drawn (the viewport, snapshots, MCP screenshots) after the bodies
        let drawn: Vec<String> = s.drawn_world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(drawn, ["Base", "Stem", "W1 fillet 1"]);
        // a flat 4 mm throat: legs of 4√2, a triangle of 16 mm² along the 100 mm joint
        let bead = beads[0].body.volume_at(1e-6).unwrap();
        assert!((bead - 1600.0).abs() < 1.0, "{bead}");
        assert!((volume(&mut s) - parts).abs() < 1e-6);
        let path = dir.0.join("tee.step");
        s.execute("file.export_step", &json!({"path": path.to_string_lossy()})).unwrap();
        let step = std::fs::read_to_string(&path).unwrap();
        assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), 2);
        assert_eq!(stl(&mut s, "welded.stl"), parts_stl);
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.weld_beads().is_empty());
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.weld_beads().len(), 1);
        s.execute("weld.delete", &json!({"id":id})).unwrap();
        assert!(s.weld_beads().is_empty());
    }

    /// Item 12 (18 Dec): a setting the weld cannot build as asked is refused, naming its key, and
    /// nothing is saved; the old sharp_mitre turns a fillet's corners mitred.
    #[test]
    fn a_setting_the_weld_does_not_build_is_refused_naming_its_key() {
        let mut s = Session::default();
        for (n, (extra, key)) in [
            (json!({"weld_type":"butt","ends":"tapered"}), "`ends`: a butt weld keeps its full throat"),
            (json!({"weld_type":"butt","last_end":"rounded"}), "`last_end`: a butt weld"),
            (json!({"weld_type":"surfacing","ends":"rounded"}), "`ends`: a surfacing layer"),
            (json!({"weld_type":"butt","root":"backing_permanent"}), "`root` backing_permanent: backing strips are not modelled"),
            (json!({"weld_type":"spot","root":"melt_through"}), "`root` melt_through: a spot or seam weld"),
            (json!({"weld_type":"seam","root":"melt_through"}), "`root` melt_through: a spot or seam weld"),
            (json!({"weld_type":"seam","overlap":2}), "`overlap`: a seam weld is given by its width c"),
            (json!({"weld_type":"plug","blend_toes":true}), "`blend_toes`"),
            (json!({"weld_type":"fillet","penetration_shown":true}), "`penetration_shown`"),
            (json!({"weld_type":"spot","sharp_mitre":true}), "`sharp_mitre`"),
            (json!({"weld_type":"fillet","root_gap":2}), "`root_gap`: a root gap belongs to a butt weld"),
            (json!({"weld_type":"edge","blend_toes":true}), "`blend_toes`: toes are blended on fillet and butt welds"),
            (json!({"weld_type":"fillet","overlap":2}), "`overlap`: an overlap is a surfacing layer's"),
        ]
        .into_iter()
        .enumerate()
        {
            let weld = crate::tests::tee_weld(&mut s, u32::try_from(n).unwrap(), extra.clone());
            let before = s.doc.welds.clone();
            let error = s.execute("weld.create", &weld).unwrap_err().to_string();
            assert!(error.contains(key), "{extra}: {error}");
            assert_eq!(s.doc.welds, before);
        }
        let mitred = crate::tests::tee_weld(&mut s, 20, json!({"size":{"a":3},"sharp_mitre":true}));
        assert_eq!(crate::cmd::weld::settings_of(&s, &mitred).unwrap().corners, "mitred");
        let named = crate::tests::tee_weld(&mut s, 21, json!({"size":{"a":3},"sharp_mitre":true,"corners":"wrapped"}));
        assert_eq!(crate::cmd::weld::settings_of(&s, &named).unwrap().corners, "wrapped");
        // a fillet's blended toes build (ISO 2553:2019 Table 3 No. 4): its toes run out 2 mm over
        // the base and the web
        let beads = s.weld_beads().len();
        let blended = crate::tests::tee_weld(&mut s, 22, json!({"size":{"a":3},"face":"convex","blend_toes":true,"overlap":2}));
        s.execute("weld.create", &blended).unwrap();
        assert_eq!(s.weld_beads().len(), beads + 1);
    }

    /// Item 18 (ruling of 18 Dec): a bare weld size is in the design's unit, inches in an inch
    /// design, saved in mm; a unit typed wins; the defaults stay mm; spans' `_mm` keys stay mm.
    #[test]
    fn weld_sizes_are_read_in_the_design_unit() {
        let mut s = Session::default();
        s.doc_mut().units = "in".into();
        let settings = |s: &Session, p: Value| crate::cmd::weld::settings_of(s, &p).unwrap();
        let fillet = settings(
            &s,
            json!({"weld_type":"fillet","size":{"a":0.125,"s":"2 mm"},"overlap":"0.1","spans":{"count":2,"length_mm":50,"pitch_mm":"100"}}),
        );
        assert!((fillet.size["a"] - 3.175).abs() < 1e-9 && (fillet.size["s"] - 2.0).abs() < 1e-9, "{:?}", fillet.size);
        assert!(fillet.overlap.is_some_and(|o| (o - 2.54).abs() < 1e-9), "{:?}", fillet.overlap);
        let spans = fillet.spans.unwrap();
        assert!((spans.length_mm - 50.0).abs() < 1e-9 && (spans.pitch_mm - 100.0).abs() < 1e-9);
        let butt = settings(&s, json!({"weld_type":"butt","root_gap":0.1}));
        assert!(butt.root_gap.is_some_and(|g| (g - 2.54).abs() < 1e-9) && (butt.size["h"] - 1.0).abs() < 1e-9, "{:?} {:?}", butt.root_gap, butt.size);
        assert!((settings(&s, json!({"weld_type":"fillet"})).size["a"] - 3.0).abs() < 1e-9);
    }
}

// The helpers other modules' tests use: one file, also built by tests/integration.rs.
#[path = "test_helpers.rs"]
mod helpers;
pub(crate) use helpers::*;

/// weld.create's parameters for a fillet on a T joint of its own: a base plate and a web standing
/// on it, made here `n` x 100 mm along y from the others, the web's +x side and the base's top
/// picked; `extra` keys are added. A weld needs picks or a path (no symbol-only welds, 18 Dec),
/// so a test that needs a saved weld places it here.
pub(crate) fn tee_weld(s: &mut Session, n: u32, extra: Value) -> Value {
    let (base, web, y) = (format!("Base{n}"), format!("Web{n}"), f64::from(n) * 100.0);
    let corner = y - 20.0;
    s.execute("solid.box", &json!({"length":42,"width":40,"height":8,"corner":[-30,corner,0],"operation":"new","body_name":&base})).unwrap();
    s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,corner,8],"operation":"new","body_name":&web})).unwrap();
    let state = s.model.state();
    // the face hit on the plane `axis` = `at`
    let hit = |name: &str, from: [f64; 3], dir: [f64; 3], axis: usize, at: f64| {
        state.body(name).unwrap().body.face_hits_by_ray(from, dir).unwrap().into_iter().find(|h| (h.point[axis] - at).abs() < 1e-6).unwrap()
    };
    let side = hit(&web, [20.0, y, 20.0], [-1.0, 0.0, 0.0], 0, 4.0);
    let top = hit(&base, [8.0, y, 50.0], [0.0, 0.0, -1.0], 2, 8.0);
    let mut weld = json!({"weld_type":"fillet","picks":{"line":[
        {"face":side.point,"body":web,"index":side.face},
        {"face":top.point,"body":base,"index":top.face}
    ]}});
    if let (Some(weld), Some(extra)) = (weld.as_object_mut(), extra.as_object()) {
        weld.extend(extra.clone());
    }
    weld
}

pub(crate) mod mesh_convert;

/// Counts the copies `Session::doc_mut` makes of a shared document.
pub(crate) mod doc_copies {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<usize> = const { Cell::new(0) };
    }

    pub fn record() {
        COUNT.with(|c| c.set(c.get() + 1));
    }

    /// The count since the last call.
    pub fn take() -> usize {
        COUNT.with(|c| c.replace(0))
    }
}

/// How many times this thread worked out a drawing view's hardware holes rather than reusing the list
/// (`drawing_hardware_callout::holes`), for the perf tests.
pub(crate) mod hardware_holes_read {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<usize> = const { Cell::new(0) };
    }

    pub fn record() {
        COUNT.with(|c| c.set(c.get() + 1));
    }

    /// The count since the last call.
    pub fn take() -> usize {
        COUNT.with(|c| c.replace(0))
    }
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    m["total"]["volume_mm3"].as_f64().unwrap()
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

#[test]
fn round_as_tall_as_a_disc_uses_up_its_wall() {
    // #190: a disc 13 in radius and 2 high, its top edge rounded by 2.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 13, "height": 2}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 13, 2], [0, -13, 2]], "radius": "2 mm"}));
    let (a, c) = ((1.0 - PI / 4.0) * 4.0, 2.0 * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI)));
    let expect = PI * 169.0 * 2.0 - a * 2.0 * PI * (13.0 - c);
    assert!(rel(volume(&mut s), expect) < 2e-4, "{} vs {expect}", volume(&mut s));
}

/// #783: an edge pick far from every edge (beside the body, above it, inside it, or on another
/// body than the one named) is refused and adds nothing, instead of rounding the nearest edge;
/// a pick on an edge, or a little off it as a click lands, still works.
#[test]
fn edge_picks_far_from_every_edge_are_refused() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 40), ("C", 80), ("D", 120)] {
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": name}));
    }
    run(&mut s, "solid.fillet", json!({"body": "A", "edges": [[10, 0, 10]], "radius": 1}));
    run(&mut s, "solid.fillet", json!({"body": "B", "edges": [[50, 0.4, 10.3]], "radius": 1}));
    let features = s.doc.features.len();
    for (id, p, far) in [
        ("solid.fillet", json!({"body": "B", "edges": [[50, -15, 10]], "radius": 1}), "15.0"),
        ("solid.chamfer", json!({"body": "C", "edges": [[90, 10, 40]], "distance": 1}), "31.623 mm"),
        ("solid.fillet", json!({"edges": [[130, 10, 5]], "radius": 1}), "11.180 mm"),
        ("solid.fillet", json!({"body": "C", "edges": [[10, 20, 10]], "radius": 1}), "mm away"),
        ("solid.press_pull", json!({"edges": [[50, -15, 10]], "distance": 1}), "15.0"),
    ] {
        let err = s.execute(id, &p).expect_err(&format!("{id} {p}")).to_string();
        assert!(err.contains("no edge at") && err.contains(far), "{id} {p}: {err}");
    }
    assert_eq!(s.doc.features.len(), features);
}

/// #31962: inside that reach a pick still takes the nearest edge, so a point written for an edge
/// an earlier feature removed lands on a neighbour. A new fillet or chamfer says in its reply
/// which edge each pick took and how far the pick was from it, and warns of a pick that is not
/// on its edge. Here a notch 0.6 mm into the front and 0.9 mm down from the top removes the top
/// front edge; the pick written for it takes the notch's top edge, 0.6 mm away.
#[test]
fn a_fillet_or_chamfer_says_which_edge_each_pick_took_and_warns_of_a_pick_off_its_edge() {
    for (id, size) in [("solid.fillet", "radius"), ("solid.chamfer", "distance")] {
        let mut s = Session::default();
        let made = run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "center": [0, 0, 5]}));
        assert!(made.get("picks").is_none(), "{made}");
        run(&mut s, "solid.box", json!({"length": 30, "width": 1.2, "height": 1.8, "center": [0, -10, 10], "operation": "cut"}));

        let off = run(&mut s, id, json!({"edges": [[0, -10, 10]], size: 0.25}));
        let [pick] = off["picks"].as_array().map(Vec::as_slice).unwrap_or_default() else { panic!("{id}: {off}") };
        assert_eq!(pick["pick"], json!([0.0, -10.0, 10.0]), "{id}: {off}");
        assert_eq!(pick["body"], json!("Body1"), "{id}: {off}");
        let distance = pick["distance"].as_f64().unwrap_or(f64::NAN);
        assert!((distance - 0.6).abs() < 1e-9, "{id}: {off}");
        let edge = pick["edge"].as_str().unwrap_or_default();
        // The issue's edge: the notch's top edge, at the place `model.edges` lists it.
        assert_eq!(edge, "F1:+z|F2:+y", "{id}: {off}");
        run(&mut s, "edit.undo", json!({}));
        let edges = run(&mut s, "model.edges", json!({"body": "Body1"}));
        let at = edges["edges"].as_array().and_then(|l| l.iter().position(|e| e["name"] == json!(edge)));
        assert_eq!(pick["index"].as_u64(), at.map(|i| i as u64), "{id}: {off} in {edges}");
        run(&mut s, "edit.redo", json!({}));
        let warning = off["warning"].as_str().unwrap_or_default();
        assert!(warning.contains("[0, -10, 10] is 0.6 mm from the edge it took") && warning.contains(edge), "{id}: {off}");

        // A pick on its edge: the entry, no warning.
        let on = run(&mut s, id, json!({"edges": [[0, 10, 10], [10, 0, 10]], size: 0.25}));
        let picks = on["picks"].as_array().cloned().unwrap_or_default();
        assert_eq!(picks.len(), 2, "{id}: {on}");
        assert!(picks.iter().all(|p| p["distance"].as_f64().is_some_and(|d| d < 1e-9)), "{id}: {on}");
        assert_ne!(picks[0]["index"], picks[1]["index"], "{id}: {on}");
        assert!(on["warning"].is_null(), "{id}: {on}");

        // In a component moved 100 mm in X, the pick reported is the world point the call gave,
        // not the point in the component's frame the feature keeps ([0, -10, 10]).
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "center": [100, 0, 5]}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 1.2, "height": 1.8, "center": [100, -10, 10], "operation": "cut"}));
        let moved = run(&mut s, id, json!({"edges": [[100, -10, 10]], size: 0.25}));
        let [pick] = moved["picks"].as_array().map(Vec::as_slice).unwrap_or_default() else { panic!("{id}: {moved}") };
        assert_eq!(pick["pick"], json!([100.0, -10.0, 10.0]), "{id}: {moved}");
        assert!((pick["distance"].as_f64().unwrap_or(f64::NAN) - 0.6).abs() < 1e-9, "{id}: {moved}");
        let warning = moved["warning"].as_str().unwrap_or_default();
        assert!(warning.contains("[100, -10, 10] is 0.6 mm from the edge it took"), "{id}: {moved}");
    }
}

#[test]
fn edge_picks_at_a_corner_are_refused() {
    for (id, size) in [("solid.chamfer", "distance"), ("solid.fillet", "radius")] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20}));
        let features = s.doc.features.len();
        for edge in [json!([20, 20, 20]), json!({"point": [20, 20, 20]})] {
            let err = s.execute(id, &json!({"edges": [edge], size: 2})).unwrap_err().to_string();
            assert!(err.contains("[20, 20, 20]") && err.contains("3 edges") && err.contains("midpoint"), "{id}: {err}");
            assert_eq!(s.doc.features.len(), features);
            assert!((volume(&mut s) - 8000.0).abs() < 1e-6);
        }
        // 1 mm from the corner along one edge: near the other two, but on just that one.
        run(&mut s, id, json!({"edges": [[19, 20, 20]], size: 2}));
        assert_eq!(s.doc.features.len(), features + 1);
        let removed = if id == "solid.chamfer" { 40.0 } else { (4.0 - PI) * 20.0 };
        assert!(rel(volume(&mut s), 8000.0 - removed) < 2e-4);
    }
}

/// Edge picks on bodies apart: one pick keeps its body on the feature (the model has two), and
/// picks on both keep none, each found where it lies.
#[test]
fn edge_picks_on_bodies_apart_keep_the_body_they_lie_on() {
    let boxes = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Low"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 50], "operation": "new", "body_name": "High"}));
        s
    };
    let kept = |s: &Session| match &s.doc.features.last().unwrap().kind {
        solidcraft_doc::FeatureKind::Chamfer { body, .. } => body.as_ref().map(|b| b.0.clone()),
        k => panic!("{k:?}"),
    };
    let each = |s: &Session| ["Low", "High"].map(|b| s.model.state().body(b).unwrap().measure().unwrap().volume);
    let mut s = boxes();
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 0]], "distance": 1}));
    assert_eq!(kept(&s).as_deref(), Some("Low"));
    let [low, high] = each(&s);
    assert!((low - 11980.0).abs() < 0.02 && high == 12000.0, "{low} {high}");
    let mut s = boxes();
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 0], [20, 0, 60]], "distance": 1}));
    assert_eq!(kept(&s), None);
    let [low, high] = each(&s);
    assert!((low - 11980.0).abs() < 0.02 && (high - 11980.0).abs() < 0.02, "{low} {high}");
}

/// The halves of a split box share the edges along the cut: a pick on one is refused naming both
/// halves, and `body` cuts the half named.
#[test]
fn edge_picks_on_the_cut_of_a_split_body_name_both_halves() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Box"}));
    run(&mut s, "solid.split_body", json!({"body": "Box", "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}}));
    let features = s.doc.features.len();
    let err = s.execute("solid.chamfer", &json!({"edges": [[20, 15, 10]], "distance": 1})).unwrap_err().to_string();
    assert!(err.contains("[20, 15, 10] lies on edges of 2 bodies, Box and Box (1)") && err.contains("with `body`"), "{err}");
    assert_eq!(s.doc.features.len(), features);
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 15, 10]], "distance": 1, "body": "Box (1)"}));
    let half = |s: &Session, b: &str| s.model.state().body(b).unwrap().measure().unwrap().volume;
    assert!((half(&s, "Box (1)") - 5985.0).abs() < 0.02 && (half(&s, "Box") - 6000.0).abs() < 1e-6, "{} {}", half(&s, "Box"), half(&s, "Box (1)"));
}

/// #31340: the halves of a split box both have a cut face named `F2:section`. A midplane between
/// one half's cut face and its outer face was refused as a face that "no longer exists as it was
/// picked". The face picked on a body is the face of that half, and it stays so after a rebuild,
/// a reopen and a change that moves the cut.
#[test]
fn a_construction_plane_on_the_cut_face_of_a_split_body_finds_its_half() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 40, "height": 10, "operation": "new", "body_name": "Body1"}));
    run(&mut s, "parameters.add", json!({"name": "cut", "expression": "10 mm"}));
    run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": ["cut", 0, 0], "normal": [1, 0, 0]}}));
    let halves: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(halves.len(), 2, "{halves:?}");
    // the half from x = 0 to the cut, 10 x 40 x 10
    let state = s.model.state();
    let body = halves.iter().find(|n| (state.body(n).unwrap().measure().unwrap().volume - 4000.0).abs() < 1e-6).unwrap().clone();
    drop(state);
    let mid = run(
        &mut s,
        "construct.plane.midplane",
        json!({"a": {"body": body, "face": [10, 20, 5]}, "b": {"body": body, "face": [0, 20, 5]}, "name": "Mid"}),
    )["feature"]
        .as_u64()
        .unwrap();
    let x = |s: &Session| {
        let state = s.model.state();
        let plane = state.construct.iter().find(|c| c.feature == mid).unwrap();
        let solidcraft_doc::construct::ConstructGeom::Plane(plane) = &plane.geom else { panic!("construction plane") };
        assert!(plane.normal().cross(cad_values::Vec3::new(1.0, 0.0, 0.0)).len() < 1e-9, "{plane:?}");
        plane.origin.x
    };
    assert!((x(&s) - 5.0).abs() < 1e-9, "{}", x(&s));
    // Saved, the cut face keeps the half it was picked on; the outer face's name needs none.
    let solidcraft_doc::FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::Midplane { a, b, .. } } = &s.doc.feature(mid).unwrap().kind
    else {
        panic!("a midplane")
    };
    assert!(matches!(&**a, solidcraft_doc::construct::GeoRef::Face { body: Some(on), .. } if *on == body), "{a:?}");
    assert!(matches!(&**b, solidcraft_doc::construct::GeoRef::Face { body: None, name: Some(_), .. }), "{b:?}");
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert!((x(&reopened) - 5.0).abs() < 1e-9, "{}", x(&reopened));
    run(&mut s, "parameters.change", json!({"name": "cut", "expression": "16 mm"}));
    assert!((x(&s) - 8.0).abs() < 1e-9, "{}", x(&s));
    // A pick on the cut face (now at x = 16) given no body: both halves hold that face there, so
    // it is refused naming them, not guessed: by an Offset Plane, and by a plane read from two
    // picks.
    let err = s.execute("construct.plane.offset", &json!({"base": {"face": [16, 20, 5]}, "offset": 5, "name": "Off"})).unwrap_err().to_string();
    assert!(err.contains("is ambiguous") && halves.iter().all(|h| err.contains(h.as_str())), "{err}");
    let err = s
        .execute("construct.plane.midplane", &json!({"a": {"face": [16, 20, 5]}, "b": {"face": [0, 20, 5]}, "name": "Mid2"}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("faces of several bodies meet at") && err.contains("name one with `body`"), "{err}");
    assert!(halves.iter().all(|h| err.contains(h.as_str())), "{err}");
    // With each half's body the plane goes out of that half: 5 past the cut on the side away from it.
    let other = halves.iter().find(|h| **h != body).unwrap().clone();
    for (half, want) in [(&body, 21.0), (&other, 11.0)] {
        let name = format!("Off {half}");
        // An Offset Plane's exact pick gives the body and its face's index.
        let index = s.model.state().body(half).unwrap().body.face_at_point(cad_values::Vec3::new(16.0, 20.0, 5.0)).unwrap().unwrap();
        let base = json!({"face": [16, 20, 5], "body": half, "index": index});
        let f = run(&mut s, "construct.plane.offset", json!({"base": base, "offset": 5, "name": name}))["feature"].as_u64().unwrap();
        let state = s.model.state();
        let plane = state.construct.iter().find(|c| c.feature == f).unwrap();
        let solidcraft_doc::construct::ConstructGeom::Plane(plane) = &plane.geom else { panic!("construction plane") };
        assert!(plane.normal().cross(cad_values::Vec3::new(1.0, 0.0, 0.0)).len() < 1e-9, "{half}: {plane:?}");
        assert!((plane.origin.x - want).abs() < 1e-9, "{half}: {plane:?}");
    }
}

/// A box touching a cylinder along the cylinder's seam: the seam is not an edge to blend, so the
/// box's edge there is cut.
#[test]
fn an_edge_along_another_bodys_seam_is_picked() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 10, "body_name": "Rod"}));
    let rod = s.model.state().body("Rod").unwrap().body.clone();
    let mesh = rod.mesh(&solidcraft_kernel::MeshTolerance::chord(0.06)).unwrap();
    let seam = mesh.edges.iter().zip(&mesh.seams).find(|(_, seam)| **seam).unwrap().0[0];
    // The box's quarter past the seam's line is outside the cylinder: they touch along it.
    run(
        &mut s,
        "solid.box",
        json!({"length": 20, "width": 20, "height": 10, "corner": [seam.x, seam.y, 0], "operation": "new", "body_name": "Block"}),
    );
    run(&mut s, "solid.chamfer", json!({"edges": [[seam.x, seam.y, 5]], "distance": 1}));
    let kept = match &s.doc.features.last().unwrap().kind {
        solidcraft_doc::FeatureKind::Chamfer { body, .. } => body.as_ref().map(|b| b.0.clone()),
        k => panic!("{k:?}"),
    };
    assert_eq!(kept.as_deref(), Some("Block"));
    let v = |b: &str| s.model.state().body(b).unwrap().measure().unwrap().volume;
    assert!((v("Block") - 3995.0).abs() < 0.02 && (v("Rod") - PI * 1000.0).abs() < 1.0, "{} {}", v("Block"), v("Rod"));
}

#[test]
fn fillet_as_wide_as_a_face_rounds_it_off() {
    // #199: 14 x 6 x 10 box, the four vertical edges at r = 3 (half the 6 mm end faces).
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 14, "width": 6, "height": 10, "corner": [14, 0, 0]}));
    run(&mut s, "solid.fillet", json!({"edges": [[14, 0, 5], [28, 0, 5], [14, 6, 5], [28, 6, 5]], "radius": "3"}));
    let expect = 840.0 - (4.0 - PI) * 9.0 * 10.0;
    assert!(rel(volume(&mut s), expect) < 2e-4, "{} vs {expect}", volume(&mut s));
    assert!(s.execute("solid.fillet", &json!({"edges": [[21, 0, 10]], "radius": 3.5})).is_err());
}

/// The owner's ruling of 2026-10-30: two edges of a 20 mm box rounded r2 in one fillet (they
/// meet in a mitre at the corner (20, 0, 20), the upright edge there sharp), then the upright edge
/// r3 in a second fillet, whose tangent chain takes the mitre's seam with it. The corner is
/// solidcore's two-pass exact ring torus for three rounds with two equal radii (r=2 on the top
/// pair, R=3 upright): 10 faces (6 planes, 3 cylindrical rounds, 1 ring torus of major radius
/// R - r = 1 and minor radius r = 2), exact Pappus volume 7928.743041406826 mm³. The r2 rounds
/// keep their names, and the r3 round and the corner's torus face are the second fillet's.
#[test]
fn a_later_round_at_a_mitred_corner_is_blended_with_the_rounds_there() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Box"}));
    let first = run(&mut s, "solid.fillet", json!({"edges": [[20, 10, 20], [10, 0, 20]], "radius": 2}))["feature"].as_u64().unwrap();
    // A point halfway along each r2 round, at 45° between its faces.
    let k = 2.0 - 2.0_f64.sqrt();
    let rounds = [cad_values::Vec3::new(20.0 - k, 10.0, 20.0 - k), cad_values::Vec3::new(10.0, k, 20.0 - k)];
    let named = |s: &mut Session, at: cad_values::Vec3| {
        let st = s.model.state();
        let (d, index) = solidcraft_doc::appearance::nearest_face(st.body("Box").unwrap(), at).unwrap();
        // Found on the display mesh, whose facets lie within its chord of the faces.
        assert!(d < 0.05, "{at:?} is {d} off the nearest face");
        let faces = run(s, "model.faces", json!({"body": "Box"}))["faces"].as_array().cloned().unwrap_or_default();
        faces.iter().find(|f| f["index"].as_u64() == Some(index as u64)).and_then(|f| f["name"].as_str()).unwrap_or_default().to_string()
    };
    let before: Vec<String> = rounds.iter().map(|p| named(&mut s, *p)).collect();
    assert!(before.iter().all(|n| n.starts_with(&format!("F{first}:blend("))), "{before:?}");
    let second = run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 3}))["feature"].as_u64().unwrap();
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let v = volume(&mut s);
    let (small_r, big_r) = (2.0_f64, 3.0_f64);
    let spandrel = 1.0 - 0.25 * PI;
    let want = 8000.0
        - 20.0 * big_r * big_r * spandrel
        - 2.0 * (20.0 - big_r) * small_r * small_r * spandrel
        - 0.5 * PI * (big_r * small_r * small_r * spandrel - small_r.det_powi(3) * (5.0 / 6.0 - 0.25 * PI));
    assert!((v - want).abs() < 1e-6, "{v} vs {want}");
    let faces = run(&mut s, "model.faces", json!({"body": "Box"}))["faces"].as_array().cloned().unwrap_or_default();
    assert_eq!(faces.len(), 10);
    let after: Vec<String> = rounds.iter().map(|p| named(&mut s, *p)).collect();
    assert_eq!(after, before);
    // The r3 round (halfway up, at 45°) and the corner's ring torus: the faces the second fillet made.
    let k3 = 3.0 - 4.5_f64.sqrt();
    assert!(named(&mut s, cad_values::Vec3::new(20.0 - k3, k3, 10.0)).starts_with(&format!("F{second}:blend(")));
    let made = faces.iter().filter(|f| f["name"].as_str().is_some_and(|n| n.starts_with(&format!("F{second}:")))).count();
    // the r3 round and the corner's ring torus
    assert_eq!(made, 2, "{faces:?}");
}

#[test]
fn legacy_certified_auto_projection_rebuilds_after_name_migration() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "solid.extrude", json!({"distance": 20}));
    let id = run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 20]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    saved["format"] = json!("solvecraft/13");
    saved.as_object_mut().unwrap().remove("format_pending");
    let loaded = solidcraft_doc::Document::from_json(&saved.to_string()).unwrap();
    let solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { anchor: Some(anchor), .. }, sketch } =
        &loaded.feature(id).unwrap().kind
    else {
        panic!("certified face sketch")
    };
    assert!(!sketch.links.is_empty());
    assert!(sketch.links.iter().all(|l| l.auto_face && l.face_name.as_deref() == Some(anchor.target.name.as_str())));
    let mut reopened = Session::new(loaded);
    // The cap's automatic circle survives a cold rebuild and remains usable as a profile.
    run(&mut reopened, "solid.extrude", json!({"sketch": id, "distance": 5, "operation": "join"}));
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{:?}", reopened.model.results);
    assert!(rel(volume(&mut reopened), PI * 100.0 * 25.0) < 5e-4);
    let again = solidcraft_doc::Document::from_json(&reopened.doc.to_json()).unwrap();
    assert!(rel(volume(&mut Session::new(again)), PI * 100.0 * 25.0) < 5e-4);
}

#[test]
fn join_extrude_from_a_chamfered_top_face() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"height","expression":"20 mm"}));
    run(&mut s, "parameters.add", json!({"name":"bevel","expression":"2 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    let source = run(&mut s, "solid.extrude", json!({"distance": "height","name":"Stem"}))["feature"].as_u64().unwrap();
    run(&mut s, "solid.chamfer", json!({"edges": [[10, 0, 20]], "distance": "bevel"}));
    let base = volume(&mut s);
    let id = run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 20]}}))["sketch"].as_u64().unwrap();
    let solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { anchor: Some(anchor), .. }, sketch } =
        &s.doc.feature(id).unwrap().kind
    else {
        panic!("the chamfered cap retains its exact original construction support");
    };
    assert_eq!(anchor.target.origin_feature, source);
    assert!(matches!(anchor.target.certificate, Some(solidcraft_doc::config::FaceCertificate::ExtrudeCap { high: true, .. })));
    assert!(!sketch.links.is_empty());
    assert!(sketch.links.iter().all(|link| link.auto_face && !link.lost));
    // The default linked cap outline is radius8; no explicit fixed plane or
    // duplicate manually drawn circle is required to join a pad to that face.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!(rel(volume(&mut s), base + PI * 64.0 * 5.0) < 5e-4);
    for (height, bevel) in [(20., 2.), (25., 3.)] {
        run(&mut s, "parameters.change", json!({"name":"height","expression":format!("{height} mm")}));
        run(&mut s, "parameters.change", json!({"name":"bevel","expression":format!("{bevel} mm")}));
        let expected = PI * (100. * height - (10. * bevel * bevel - bevel * bevel * bevel / 3.) + (10. - bevel) * (10. - bevel) * 5.);
        let loaded = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let mut cold = Session::new(loaded);
        let warm_volume = volume(&mut s);
        let cold_volume = volume(&mut cold);
        assert!(rel(warm_volume, expected) < 5e-4, "{warm_volume} vs {expected}");
        assert!((warm_volume - cold_volume).abs() < 1e-8);
        for current in [&s, &cold] {
            assert!(current.model.results.iter().all(|result| result.error.is_none() && result.warning.is_none()), "{:?}", current.model.results);
            let state = current.model.state();
            assert_eq!(state.bodies.len(), 1);
            let solved = state.sketch(id).unwrap();
            assert!((solved.plane.origin.z - height).abs() < 1e-8);
            assert!(solved.sketch.links.iter().all(|link| link.auto_face && !link.lost));
            let body = &state.bodies[0];
            assert_eq!(body.body.classify_point(cad_values::Vec3::new(0., 0., height + 4.)).unwrap(), solidcraft_kernel::PointClass::Inside);
            assert_eq!(body.body.classify_point(cad_values::Vec3::new(0., 0., height + 6.)).unwrap(), solidcraft_kernel::PointClass::Outside);
            assert_eq!(
                body.body.classify_point(cad_values::Vec3::new(10. - bevel - 0.5, 0., height + 4.)).unwrap(),
                solidcraft_kernel::PointClass::Inside
            );
            assert_eq!(
                body.body.classify_point(cad_values::Vec3::new(10. - bevel + 0.5, 0., height + 4.)).unwrap(),
                solidcraft_kernel::PointClass::Outside
            );
        }
    }
}

#[test]
fn a_body_cut_in_pieces_twice_gets_pieces_of_their_own_names() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 5, "height": 5, "body_name": "Bar"}));
    for x in [10, 25] {
        run(&mut s, "solid.box", json!({"corner": [x, -1, -1], "length": 2, "width": 7, "height": 7, "body_name": "Gap"}));
        run(&mut s, "solid.combine", json!({"target": "Bar", "tools": ["Gap"], "operation": "cut"}));
    }
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let unique: std::collections::BTreeSet<&String> = names.iter().collect();
    assert_eq!(unique.len(), 3, "{names:?}");
    assert!(names.contains(&"Bar (2)".to_string()), "{names:?}");
}

/// The pieces a cut leaves of a body are made of what the body was: each takes its physical
/// material and appearance. Before, a piece past the first came out with neither.
#[test]
fn pieces_cut_off_a_body_keep_its_material_and_appearance() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 5, "height": 5, "body_name": "Bar"}));
    run(&mut s, "material.assign", json!({"bodies": ["Bar"], "material": "Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Bar"], "color": "#d01c1c"}));
    run(&mut s, "solid.box", json!({"corner": [19, -1, -1], "length": 2, "width": 7, "height": 7, "body_name": "Gap"}));
    let r = run(&mut s, "solid.combine", json!({"target": "Bar", "tools": ["Gap"], "operation": "cut"}));
    let pieces: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(pieces.len(), 2, "{pieces:?} {r}");
    let look = s.doc.appearances.bodies.get("Bar").cloned();
    assert!(look.is_some());
    for piece in &pieces {
        assert_eq!(s.doc.materials.get(piece).map(String::as_str), Some("Steel"), "{piece}");
        assert_eq!(s.doc.appearances.bodies.get(piece), look.as_ref(), "{piece}");
    }
    // Undone, the cut takes the pieces' material and look with it.
    run(&mut s, "edit.undo", json!({}));
    assert!(pieces.iter().filter(|p| *p != "Bar").all(|p| !s.doc.materials.contains_key(p) && !s.doc.appearances.bodies.contains_key(p)));
}

/// #30359: Split Body's pieces are made of what the body was, as a cut's are: the second piece,
/// `blk (1)`, takes the body's physical material and appearance too. Before, it came out in the
/// default colour.
#[test]
fn pieces_of_a_split_body_keep_its_material_and_appearance() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"center": [0, 0, 0], "length": 40, "width": 20, "height": 10, "operation": "new", "body_name": "blk"}));
    run(&mut s, "material.assign", json!({"bodies": ["blk"], "material": "Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["blk"], "color": "#ffffff", "name": "white"}));
    let r = run(&mut s, "solid.split_body", json!({"body": "blk", "plane": "YZ"}));
    let pieces: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(pieces, ["blk", "blk (1)"], "{r}");
    let look = s.doc.appearances.bodies.get("blk").cloned();
    assert_eq!(look.as_ref().map(|l| l.name.as_str()), Some("white"));
    for piece in &pieces {
        assert_eq!(s.doc.materials.get(piece).map(String::as_str), Some("Steel"), "{piece}");
        assert_eq!(s.doc.appearances.bodies.get(piece), look.as_ref(), "{piece}");
    }
    // Undone, the split takes the new piece's material and look with it.
    run(&mut s, "edit.undo", json!({}));
    assert!(!s.doc.materials.contains_key("blk (1)") && !s.doc.appearances.bodies.contains_key("blk (1)"));
}

/// #29302: a cut that splits a body says so in its result, naming each piece with its volume, the
/// one that keeps the body's name first: the largest, at either end (the issue's bar and slot, here
/// notched: the 95 × 20 × 10 − 80 = 18,920 mm³ part and a 3 × 20 × 10 = 600 mm³ offcut). A cut that
/// splits nothing has no such note.
#[test]
fn a_cut_that_splits_a_body_says_so_in_its_result() {
    for slot_x in [45, -47] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-50, -10, 0], "length": 100, "width": 20, "height": 10, "name": "Bar", "body_name": "Bar"}));
        let notch =
            run(&mut s, "solid.box", json!({"corner": [-10, -15, 8], "length": 2, "width": 30, "height": 5, "operation": "cut", "targets": ["Bar"]}));
        assert!(notch.get("note").is_none(), "a notch splits nothing: {notch}");
        let r = run(
            &mut s,
            "solid.box",
            json!({"corner": [slot_x, -15, -5], "length": 2, "width": 30, "height": 20, "operation": "cut", "targets": ["Bar"], "name": "Slot"}),
        );
        let note = r["note"].as_str().unwrap_or_default().to_string();
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names, ["Bar", "Bar (1)"], "{r}");
        let mut volume = |name: &str| run(&mut s, "inspect.measure", json!({"bodies": [name]}))["total"]["volume_mm3"].as_f64().unwrap();
        let (bar, rest) = (volume("Bar"), volume("Bar (1)"));
        assert!((bar - (19_000.0 - 80.0)).abs() < 1e-6 && (rest - 600.0).abs() < 1e-6, "slot at {slot_x}: {bar} {rest}");
        assert_eq!(note, "`Bar` was split into 2 bodies: `Bar` (18,920 mm³) and `Bar (1)` (600 mm³).", "{r}");
    }
}

/// #29302, the issue's plate: a 20 × 20 × 2 plate with a 2 × 2 × 6 post joined at z 1, cut through
/// the post by a slab at z 2.5 to 3. The plate's piece (800 + 2 × 2 × 0.5 = 802 mm³) keeps the
/// name, not the post's top (2 × 2 × 4 = 16 mm³), and the reply and the timeline say so in that
/// order. The cut saves which piece it gave the name to.
#[test]
fn the_largest_piece_of_a_cut_body_keeps_its_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 2, "body_name": "Plate", "name": "Plate"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [9, 9, 1], "length": 2, "width": 2, "height": 6, "operation": "join", "targets": ["Plate"], "name": "Post"}),
    );
    let r = run(
        &mut s,
        "solid.box",
        json!({"corner": [-5, -5, 2.5], "length": 30, "width": 30, "height": 0.5, "operation": "cut", "targets": ["Plate"], "name": "Slab"}),
    );
    let mut volume = |name: &str| run(&mut s, "inspect.measure", json!({"bodies": [name]}))["total"]["volume_mm3"].as_f64().unwrap();
    let (plate, top) = (volume("Plate"), volume("Plate (1)"));
    assert!((plate - 802.0).abs() < 1e-6 && (top - 16.0).abs() < 1e-6, "{plate} {top}");
    assert_eq!(r["note"].as_str(), Some("`Plate` was split into 2 bodies: `Plate` (802 mm³) and `Plate (1)` (16 mm³)."), "{r}");
    let said = run(&mut s, "timeline.inspect", json!({"feature": "Slab"}))["note"].as_str().unwrap_or_default().to_string();
    let at = |what: &str| said.find(what).unwrap_or(usize::MAX);
    assert!(at("`Plate` (802 mm³)") < at("`Plate (1)`") && at("`Plate (1)`") < usize::MAX, "{said:?}");
    let saved = s.doc.features.iter().find(|f| f.name == "Slab").and_then(|f| f.name_kept_by.clone());
    assert_eq!(saved.map(|k| k.len()), Some(1), "the cut saves the piece that kept the name");
}

/// #29302: a component copied with Paste New copies its cut with an empty record, so the copy's
/// plate keeps its name on its own largest piece (802 mm³, the post's top 16 mm³ is the cut's), as
/// the original does, and its record names the copy's plate.
#[test]
fn a_copied_component_gives_its_cut_bodys_name_to_the_largest_piece() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let cid = c["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 2, "body_name": "Plate", "name": "Plate"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [9, 9, 1], "length": 2, "width": 2, "height": 6, "operation": "join", "targets": ["Plate"], "name": "Post"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-5, -5, 2.5], "length": 30, "width": 30, "height": 0.5, "operation": "cut", "targets": ["Plate"], "name": "Slab"}),
    );
    run(&mut s, "component.activate", json!({"component": 0}));
    let pn = run(&mut s, "component.paste_new", json!({"component": cid, "translate": [0, -40, 0]}));
    let copied = pn["component"].as_u64().unwrap();
    let state = s.model.state();
    let volumes = |feature: u64| -> Vec<f64> {
        state.bodies.iter().filter(|b| b.feature == feature).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect()
    };
    for component in [cid, copied] {
        let features: Vec<&solidcraft_doc::Feature> = s.doc.features.iter().filter(|f| f.component == component).collect();
        let (plate, slab) = (features.first().unwrap(), features.iter().find(|f| solidcraft_doc::names_pieces_by_size(f)).unwrap());
        let (kept, cut) = (volumes(plate.id), volumes(slab.id));
        assert!(kept.len() == 1 && (kept[0] - 802.0).abs() < 1e-6, "component {component}: {kept:?}");
        assert!(cut.len() == 1 && (cut[0] - 16.0).abs() < 1e-6, "component {component}: {cut:?}");
        let record: Vec<u64> = slab.name_kept_by.iter().flatten().map(|(id, _)| *id).collect();
        assert_eq!(record, [plate.id], "component {component}");
    }
}

/// #29393: an Extrude cut with `keep_removed` keeps the material it takes from the body as a new
/// body, named by `body_name`: the part of the target inside the tool, not the whole tool. A
/// 40 × 20 × 10 plate, a 10 × 10 square half over its end cut 10 deep: 5 × 10 × 10 = 500 mm³ is
/// kept, 8,000 − 500 = 7,500 mm³ is left of the plate. The choice is saved only when set, an edit
/// that leaves it out keeps it, and it is refused on anything but a cut.
#[test]
fn a_cut_can_keep_the_material_it_removes_as_a_new_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [35, 5], "p1": [45, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    let cut = json!({"sketch": "S", "distance": 10, "operation": "cut", "targets": ["Plate"], "name": "Pocket"});
    let e = s.execute("solid.extrude", &json!({"sketch": "S", "distance": 10, "operation": "join", "targets": ["Plate"], "keep_removed": true}));
    assert!(e.is_err_and(|e| e.to_string().contains("needs a cut")));
    let mut keep = cut.clone();
    keep["keep_removed"] = json!(true);
    keep["body_name"] = json!("Slug");
    run(&mut s, "solid.extrude", keep.clone());
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let volume_of = |s: &mut Session, name: &str| run(s, "inspect.measure", json!({"bodies": [name]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert_eq!(names(&s), ["Plate", "Slug"]);
    assert!((volume_of(&mut s, "Plate") - 7_500.0).abs() < 1e-6, "{}", volume_of(&mut s, "Plate"));
    assert!((volume_of(&mut s, "Slug") - 500.0).abs() < 1e-6, "{}", volume_of(&mut s, "Slug"));
    let saved = |s: &Session| serde_json::to_value(s.doc.features.iter().find(|f| f.name == "Pocket").unwrap()).unwrap();
    assert_eq!(saved(&s)["keep_removed"], json!(true));
    // A rename of the kept body holds through a rebuild of the cut, and an edit that leaves the
    // choice out keeps it.
    run(&mut s, "body.rename", json!({"body": "Slug", "name": "Offcut"}));
    let mut deeper = cut.clone();
    deeper["distance"] = json!(8);
    run(&mut s, "timeline.redefine", json!({"feature": "Pocket", "command": "solid.extrude", "params": deeper}));
    assert_eq!(names(&s), ["Plate", "Offcut"]);
    assert!((volume_of(&mut s, "Offcut") - 400.0).abs() < 1e-6, "{}", volume_of(&mut s, "Offcut"));
    // Turned off, the cut is as one without it, and saves nothing for it.
    let mut off = cut.clone();
    off["keep_removed"] = json!(false);
    run(&mut s, "timeline.redefine", json!({"feature": "Pocket", "command": "solid.extrude", "params": off}));
    assert_eq!(names(&s), ["Plate"]);
    assert!((volume_of(&mut s, "Plate") - 7_500.0).abs() < 1e-6, "{}", volume_of(&mut s, "Plate"));
    assert!(saved(&s).get("keep_removed").is_none(), "{}", saved(&s));
}

/// #29393: a cut that keeps what it removes and splits the body: the kept body comes right after
/// the body and takes the Body Name, the piece cut off after it. A 2 mm slot across the 40 × 20 ×
/// 10 plate at x 19..21 keeps 2 × 20 × 10 = 400 mm³ and leaves two halves of 3,800 mm³.
#[test]
fn a_cut_that_keeps_what_it_removes_and_splits_the_body_names_the_kept_body_first() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [19, -1], "p1": [21, 21]}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "S", "distance": 10, "operation": "cut", "targets": ["Plate"], "keep_removed": true, "body_name": "Slot"}),
    );
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["Plate", "Slot", "Plate (1)"], "{r}");
    for (name, expect) in [("Plate", 3_800.0), ("Slot", 400.0), ("Plate (1)", 3_800.0)] {
        let v = run(&mut s, "inspect.measure", json!({"bodies": [name]}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((v - expect).abs() < 1e-6, "{name}: {v}");
    }
    // The note names the plate's pieces, not the kept body.
    let note = r["note"].as_str().unwrap_or_default();
    assert!(note.contains("`Plate` was split into 2 bodies") && !note.contains("Slot"), "{r}");
}

/// #29393: every feature that cuts with a tool of its own can keep what the cut removes, not only
/// Extrude: the solid primitives, Pipe, Coil and Thicken. Each kept body is the part of the target
/// inside the tool, exactly the material the cut took. On a 40 × 20 × 10 plate: a 10 mm cube half
/// over its end keeps 5 × 10 × 10 = 500; an r 2 cylinder standing 20 high through it keeps only
/// the plate's 10, π × 4 × 10; a d 4 pipe along the bottom edge's line at y 10 keeps the half
/// inside, π × 2² / 2 × 40; a sheet across it at x 20, thickened 2 with half each side, keeps 2 × 20 × 10.
/// A coil cutting a 1 × 1 groove three turns round an r 20 shaft keeps 2π × 18.5 × 3.
#[test]
fn every_feature_that_cuts_with_its_own_tool_can_keep_what_it_removes() {
    use std::f64::consts::PI;
    let plate = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    };
    let volume_of = |s: &mut Session, names: &[String]| -> f64 {
        names.iter().map(|n| run(s, "inspect.measure", json!({"bodies": [n]}))["total"]["volume_mm3"].as_f64().unwrap()).sum()
    };
    // Runs the cut, then checks that the bodies it kept hold `expect` and that the targets lost
    // just that.
    let check = |s: &mut Session, what: &str, cmd: &str, p: Value, expect: f64| {
        let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        let before = names(s);
        let targets_before = volume_of(s, &before)
            - volume_of(s, &before.iter().filter(|n| s.model.state().body(n).is_some_and(|b| b.is_surface())).cloned().collect::<Vec<_>>());
        run(s, cmd, p);
        let state = s.model.state();
        let kept: Vec<String> = state.bodies.iter().filter(|b| !before.contains(&b.name) && b.split_from.is_none()).map(|b| b.name.clone()).collect();
        let rest: Vec<String> = state.bodies.iter().filter(|b| !kept.contains(&b.name) && !b.is_surface()).map(|b| b.name.clone()).collect();
        assert!(!kept.is_empty(), "{what}: {:?}", names(s));
        let (kept, rest) = (volume_of(s, &kept), volume_of(s, &rest));
        assert!((kept - expect).abs() < 1e-3 * expect, "{what}: kept {kept}, expected {expect}");
        assert!((targets_before - rest - kept).abs() < 1e-3 * expect, "{what}: {targets_before} − {rest} ≠ {kept}");
    };
    let keep = |mut p: Value| {
        p["operation"] = json!("cut");
        p["keep_removed"] = json!(true);
        p
    };
    let mut s = Session::default();
    plate(&mut s);
    check(&mut s, "box", "solid.box", keep(json!({"corner": [35, 5, 0], "length": 10, "width": 10, "height": 10, "targets": ["Plate"]})), 500.0);
    let mut s = Session::default();
    plate(&mut s);
    check(&mut s, "cylinder", "solid.cylinder", keep(json!({"base": [10, 10, -5], "radius": 2, "height": 20, "targets": ["Plate"]})), PI * 40.0);
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[-5, 10], [45, 10]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    check(&mut s, "pipe", "solid.pipe", keep(json!({"path_sketch": "Path", "path": ["l1"], "diameter": 4, "targets": ["Plate"]})), PI * 2.0 * 40.0);
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[20, -5], [20, 25]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": 10, "body_name": "Sheet"}));
    check(&mut s, "thicken", "surface.thicken", keep(json!({"bodies": ["Sheet"], "thickness": 2, "symmetric": true, "targets": ["Plate"]})), 400.0);
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Shaft"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Groove"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [18, 1], "p1": [19, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    check(&mut s, "coil", "solid.coil", keep(json!({"sketch": "Groove", "revolutions": 3, "pitch": 8, "targets": ["Shaft"]})), 2.0 * PI * 3.0 * 18.5);
}

/// #29393: the kept body's name is stored apart from the names of the pieces a cut splits a body
/// into, so turning Keep Removed Material on or off never hands a piece's name to another body.
/// A 2 mm slot across the 40 × 20 × 10 plate at x 19..21 splits it into halves of 3,800 mm³;
/// the half renamed RightHalf stays that half when the cut later keeps its 400 mm³ slab, and
/// when it stops keeping it again. A rename of the kept body holds through a rebuild too.
#[test]
fn turning_keep_removed_material_on_or_off_never_moves_a_split_pieces_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [19, -1], "p1": [21, 21]}));
    run(&mut s, "sketch.finish", json!({}));
    let cut = json!({"sketch": "S", "distance": 10, "operation": "cut", "targets": ["Plate"], "name": "Slot"});
    run(&mut s, "solid.extrude", cut.clone());
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&s), ["Plate", "Plate (1)"]);
    let bounds = |s: &Session, name: &str| {
        let b = s.world_state().unwrap().body(name).unwrap_or_else(|| panic!("no {name}: {:?}", names(s))).mesh().bounds();
        [b.min.x, b.max.x].map(|x| (x * 1e6).round() / 1e6)
    };
    let volume_of = |s: &mut Session, name: &str| run(s, "inspect.measure", json!({"bodies": [name]}))["total"]["volume_mm3"].as_f64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Plate (1)", "name": "RightHalf"}));
    let right = bounds(&s, "RightHalf");
    let left = bounds(&s, "Plate");
    let redefine = |s: &mut Session, keep: bool| {
        let mut p = cut.clone();
        p["keep_removed"] = json!(keep);
        run(s, "timeline.redefine", json!({"feature": "Slot", "command": "solid.extrude", "params": p}));
    };
    // Kept, the slab is a new body of its own name; the halves keep theirs.
    redefine(&mut s, true);
    let slab_name = |s: &Session| names(s).into_iter().find(|n| bounds(s, n) == [19.0, 21.0]).unwrap_or_else(|| panic!("{:?}", names(s)));
    let slab = slab_name(&s);
    assert_eq!(names(&s), ["Plate", slab.as_str(), "RightHalf"]);
    assert_eq!((bounds(&s, "RightHalf"), bounds(&s, "Plate"), bounds(&s, &slab)), (right, left, [19.0, 21.0]));
    assert!((volume_of(&mut s, "RightHalf") - 3_800.0).abs() < 1e-6);
    assert!((volume_of(&mut s, &slab) - 400.0).abs() < 1e-6);
    // Off again, the halves are as they were.
    redefine(&mut s, false);
    assert_eq!(names(&s), ["Plate", "RightHalf"]);
    assert_eq!((bounds(&s, "RightHalf"), bounds(&s, "Plate")), (right, left));
    // On again, the kept body renamed: both names hold through a rebuild and a reopen.
    redefine(&mut s, true);
    let slab = slab_name(&s);
    run(&mut s, "body.rename", json!({"body": slab, "name": "Slab"}));
    redefine(&mut s, true);
    assert_eq!(names(&s), ["Plate", "Slab", "RightHalf"]);
    assert_eq!((bounds(&s, "RightHalf"), bounds(&s, "Slab")), (right, [19.0, 21.0]));
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert_eq!(names(&reopened), ["Plate", "Slab", "RightHalf"]);
    assert_eq!((bounds(&reopened, "RightHalf"), bounds(&reopened, "Slab")), (right, [19.0, 21.0]));
    // The Body Name of an edit names the kept body, not a piece.
    let mut named = cut.clone();
    named["body_name"] = json!("Offcut");
    run(&mut s, "timeline.redefine", json!({"feature": "Slot", "command": "solid.extrude", "params": named}));
    assert_eq!(names(&s), ["Plate", "Offcut", "RightHalf"]);
    assert_eq!(bounds(&s, "Offcut"), [19.0, 21.0]);
}

/// #29393: 0.60.1 stored the kept body's name in `body_names`, ahead of the names of the pieces
/// the cut split the body into. A design it saved keeps every name on its body when it opens: the
/// 2 mm slab at x 19..21 stays Slab, and each half of the plate keeps its name.
#[test]
fn a_design_saved_with_kept_and_piece_names_in_one_list_keeps_every_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [19, -1], "p1": [21, 21]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "S", "distance": 10, "operation": "cut", "targets": ["Plate"], "name": "Slot", "keep_removed": true, "body_name": "Slab"}),
    );
    run(&mut s, "body.rename", json!({"body": "Plate (1)", "name": "Half"}));
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&s), ["Plate", "Slab", "Half"]);
    let bounds = |s: &Session| {
        let world = s.world_state().unwrap();
        ["Plate", "Slab", "Half"].map(|name| {
            let b = world.body(name).unwrap().mesh().bounds();
            [b.min.x, b.max.x].map(|x| (x * 1e6).round() / 1e6)
        })
    };
    let before = bounds(&s);
    assert_eq!(before[1], [19.0, 21.0]);
    // As 0.60.1 saved it: one list, the kept body's name first, and no list of the kept names.
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let slot = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Slot").unwrap();
    assert_eq!((&slot["kept_names"], &slot["body_names"]), (&json!(["Slab"]), &json!(["Half"])));
    let slot = slot.as_object_mut().unwrap();
    slot.remove("kept_names");
    slot.insert("body_names".into(), json!(["Slab", "Half"]));
    slot.insert("requested_body_names".into(), json!(["Slab", "Half"]));
    saved.as_object_mut().unwrap().remove("format_pending");
    saved["format"] = json!("solidcraft/86");
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&saved.to_string()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert_eq!(names(&reopened), ["Plate", "Slab", "Half"]);
    assert_eq!(bounds(&reopened), before);
    let f = reopened.doc.find_feature("Slot").unwrap();
    assert_eq!(f.kept_names, ["Slab"]);
    assert_eq!(f.body_names, ["Half"]);
    assert_eq!(f.requested_body_names, ["Half"]);
}

/// #29393: a cut 0.60.1 saved suppressed keeps its names as well: switched on again, the 2 mm slab
/// at x 19..21 is Slab and the half is Half, as before the save.
#[test]
fn a_suppressed_cut_saved_with_kept_and_piece_names_in_one_list_keeps_every_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [19, -1], "p1": [21, 21]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "S", "distance": 10, "operation": "cut", "targets": ["Plate"], "name": "Slot", "keep_removed": true, "body_name": "Slab"}),
    );
    run(&mut s, "body.rename", json!({"body": "Plate (1)", "name": "Half"}));
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let bounds = |s: &Session| {
        let world = s.world_state().unwrap();
        ["Plate", "Slab", "Half"].map(|name| {
            let b = world.body(name).unwrap_or_else(|| panic!("no {name}: {:?}", names(s))).mesh().bounds();
            [b.min.x, b.max.x].map(|x| (x * 1e6).round() / 1e6)
        })
    };
    let before = bounds(&s);
    // As 0.60.1 saved it, with the cut suppressed.
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let slot = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Slot").unwrap();
    let slot = slot.as_object_mut().unwrap();
    slot.remove("kept_names");
    slot.insert("body_names".into(), json!(["Slab", "Half"]));
    slot.insert("suppressed".into(), json!(true));
    saved.as_object_mut().unwrap().remove("format_pending");
    saved["format"] = json!("solidcraft/86");
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&saved.to_string()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert_eq!(names(&reopened), ["Plate"]);
    run(&mut reopened, "timeline.suppress", json!({"feature": "Slot", "suppressed": false}));
    assert_eq!(names(&reopened), ["Plate", "Slab", "Half"]);
    assert_eq!(bounds(&reopened), before);
}

/// #29393: an edit of a cut that keeps what it removes, which gives a Body Name and leaves Keep
/// Removed Material out, names only the kept body. A slot at x 19..21 across plates A (y 0..20)
/// and B (y 30..50) splits each in two and keeps a 400 mm³ slab of each; every half keeps its
/// name and A's slab is Offcut.
#[test]
fn a_body_name_edit_without_keep_removed_names_only_the_kept_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [0, 30, 0], "length": 40, "width": 20, "height": 10, "body_name": "B", "operation": "new"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [19, -1], "p1": [21, 51]}));
    run(&mut s, "sketch.finish", json!({}));
    let cut = json!({"sketch": "S", "distance": 10, "operation": "cut", "targets": ["A", "B"], "name": "Slot"});
    let mut keep = cut.clone();
    keep["keep_removed"] = json!(true);
    run(&mut s, "solid.extrude", keep);
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let at = |s: &Session, x: f64, y: f64| {
        let world = s.world_state().unwrap();
        world
            .bodies
            .iter()
            .find(|b| {
                let bb = b.mesh().bounds();
                ((bb.min.x + bb.max.x) / 2.0 - x).abs() < 1.0 && ((bb.min.y + bb.max.y) / 2.0 - y).abs() < 1.0
            })
            .map(|b| b.name.clone())
            .unwrap_or_else(|| panic!("nothing at {x}, {y}: {:?}", names(s)))
    };
    // The halves of A and B, left and right of the slot.
    let halves = |s: &Session| [(9.5, 10.0), (30.5, 10.0), (9.5, 40.0), (30.5, 40.0)].map(|(x, y)| at(s, x, y));
    let before = halves(&s);
    assert_eq!(names(&s).len(), 6, "{:?}", names(&s));
    let mut named = cut.clone();
    named["body_name"] = json!("Offcut");
    run(&mut s, "timeline.redefine", json!({"feature": "Slot", "command": "solid.extrude", "params": named}));
    assert!(s.doc.find_feature("Slot").unwrap().keep_removed);
    assert_eq!(at(&s, 20.0, 10.0), "Offcut");
    assert_eq!(halves(&s), before, "{:?}", names(&s));
    assert_eq!(s.doc.find_feature("Slot").unwrap().kept_names.first().map(String::as_str), Some("Offcut"));
}

/// A join that bridges two bodies makes them one body, not an overlap of the first and the second.
#[test]
fn extrude_a_face_where_another_body_lies_flush_on_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 4, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [10, 0, 4], "length": 10, "width": 20, "height": 1, "body_name": "B"}));
    // A's top and B's bottom both lie at the point: which one is meant has to be said.
    let e = s.execute("solid.extrude", &json!({"face": [15, 5, 4], "distance": "2 mm", "operation": "new"})).unwrap_err().to_string();
    assert!(e.contains("A") && e.contains("B") && e.contains("face_body"), "{e}");
    let r = run(&mut s, "solid.extrude", json!({"face": [15, 5, 4], "face_body": "A", "distance": "2 mm", "operation": "new", "body_name": "C"}));
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["C"]}));
    let v = m["total"]["volume_mm3"].as_f64().unwrap();
    assert!((v - 20.0 * 20.0 * 2.0).abs() < 1e-6, "{v} {r}");
    let e = s.execute("solid.extrude", &json!({"face": [15, 5, 4], "face_body": "Nope", "distance": "2 mm"})).unwrap_err().to_string();
    assert!(e.contains("Nope"), "{e}");
}

/// A face is an extrude's whole profile, so a sketch or profiles given beside it are refused
/// rather than dropped without a word, as Sweep refuses them; the face alone, or the sketch
/// alone, still extrudes (a 20 × 20 top face by 2: 800; the 10 × 10 square by 3: 300).
#[test]
fn extrude_refuses_a_face_with_a_sketch_or_profiles() {
    let mut s = Session::default();
    let help = run(&mut s, "engine.describe", json!({"command": "solid.extrude"}));
    for field in ["sketch", "profiles"] {
        let description = help["input"]["properties"][field]["description"].as_str().unwrap();
        assert!(description.contains("Must be omitted when `face` is given"), "{field}: {description}");
    }
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 4, "body_name": "A"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 0], "p1": [40, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let features = s.doc.features.len();
    for extra in [json!({"sketch": "S", "profiles": [0]}), json!({"sketch": "S"}), json!({"profiles": [0]})] {
        let mut p = json!({"face": [10, 10, 4], "face_body": "A", "distance": "2 mm", "operation": "new"});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        let e = s.execute("solid.extrude", &p).unwrap_err().to_string();
        assert!(e.contains("an extrude's profile is either a face or a sketch, not both"), "{extra}: {e}");
        assert_eq!(s.doc.features.len(), features, "{extra}: nothing is added");
    }
    let volume = |s: &mut Session, body: &str| run(s, "inspect.measure", json!({"bodies": [body]}))["total"]["volume_mm3"].as_f64().unwrap();
    run(&mut s, "solid.extrude", json!({"face": [10, 10, 4], "face_body": "A", "distance": "2 mm", "operation": "new", "body_name": "F"}));
    assert!((volume(&mut s, "F") - 800.0).abs() < 1e-6);
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": [0], "distance": "3 mm", "operation": "new", "body_name": "P"}));
    assert!((volume(&mut s, "P") - 300.0).abs() < 1e-6);
}

#[test]
fn join_bridging_two_bodies_merges_them() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new_body"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 4, "height": 4, "corner": [5, 3, 3], "operation": "join"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1, "both boxes and the bar are one body");
    assert_eq!(st.bodies[0].name, "Body1");
    assert_eq!(st.bodies[0].body.lumps().unwrap().len(), 1);
    // 2 boxes + the bar's 10 mm outside them.
    assert!(rel(volume(&mut s), 2000.0 + 10.0 * 16.0) < 1e-6);
}

/// A join touching only the second body merges into that body and leaves the first alone.
#[test]
fn join_merges_into_the_body_it_meets() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new_body"}));
    // Sits on Body2's top face: a face contact, no shared volume.
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [23, 3, 10], "operation": "join"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 2);
    let b1 = st.bodies.iter().find(|b| b.name == "Body1").unwrap();
    let b2 = st.bodies.iter().find(|b| b.name == "Body2").unwrap();
    assert_eq!(b1.body.face_count(), 6, "Body1 is untouched");
    assert_eq!(b2.body.lumps().unwrap().len(), 1);
    assert!(rel(volume(&mut s), 2064.0) < 1e-6);
}

/// A join that meets no body still joins the first body, as a separate lump, and says nothing:
/// pieces that touch nothing stay one body.
#[test]
fn join_meeting_nothing_keeps_the_first_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let r = run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [40, 0, 0], "operation": "join"}));
    assert!(r.get("notice").is_none(), "{r}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    assert_eq!(st.bodies[0].body.lumps().unwrap().len(), 2);
    assert!(rel(volume(&mut s), 1064.0) < 1e-6);
}

/// A join of a box touching the first only along an edge keeps it a body of its own and says
/// so, with the edit that makes them one body.
#[test]
fn join_touching_along_an_edge_keeps_a_separate_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let r = run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [10, 10, 0], "operation": "join"}));
    assert_eq!(r["notice"]["contact"], "along_edge", "{r}");
    assert_eq!(r["notice"]["message"], "These bodies only touch along an edge, so they were kept as separate bodies.", "{r}");
    assert_eq!(r["notice"]["action"]["params"]["set"], json!({"touching": "one_body"}), "{r}");
    assert_eq!(s.model.state().bodies.len(), 2);
}

/// #34911: two parallel cylinders overlapping by one tolerance (0.00001 mm) or tangent over a
/// shorter span meet along a line, not at a point; both the join result and `document.inspect`
/// (which `solidcraft-cli eval` reports) carry the line-contact notice, while a true point contact
/// between two spheres still says `at_point`.
#[test]
fn join_touching_along_a_line_reports_along_line_and_inspect_shows_notice() {
    let inv_sqrt2 = 1.0 / 2.0_f64.sqrt();
    let tilted_tan = 10.0 * inv_sqrt2;
    let tilted_ov = 9.99999 * inv_sqrt2;
    let axial_shift = 0.5 * inv_sqrt2;
    for (label, base1, height1, base2, height2, axis) in [
        ("origin 0.00001 mm overlap", [0.0, 0.0, -30.0], 60.0, [9.99999, 0.0, -30.0], 60.0, [0.0, 0.0, 1.0]),
        ("same height 0.00001 mm overlap", [26.0, 0.0, -30.0], 60.0, [35.99999, 0.0, -30.0], 60.0, [0.0, 0.0, 1.0]),
        ("shorter height 0.00001 mm overlap", [26.0, 0.0, -30.0], 60.0, [35.99999, 0.0, -10.0], 20.0, [0.0, 0.0, 1.0]),
        ("shorter height exact tangent", [26.0, 0.0, -30.0], 60.0, [36.0, 0.0, -10.0], 20.0, [0.0, 0.0, 1.0]),
        ("tilted short discs 0.00001 mm overlap (height < radius)", [0.0, 0.0, 0.0], 2.0, [tilted_ov, 0.0, -tilted_ov], 2.0, [1.0, 0.0, 1.0]),
        (
            "tilted short discs staggered exact tangent (height < radius)",
            [0.0, 0.0, 0.0],
            3.0,
            [tilted_tan + axial_shift, 0.0, -tilted_tan + axial_shift],
            2.0,
            [1.0, 0.0, 1.0],
        ),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": height1, "base": base1, "axis": axis, "operation": "new", "body_name": "Cyl"}));
        let r = run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 5, "height": height2, "base": base2, "axis": axis, "operation": "join", "targets": ["Cyl"]}),
        );
        assert_eq!(r["notice"]["contact"], "along_line", "{label}: {r}");
        assert_eq!(r["notice"]["message"], "These bodies only touch along a line, so they were kept as separate bodies.", "{label}: {r}");
        assert_eq!(r["notice"]["action"]["params"]["set"], json!({"touching": "one_body"}), "{label}: {r}");
        assert_eq!(s.model.state().bodies.len(), 2, "{label}");

        for detail in [json!({}), json!({"timeline": "summary"})] {
            let insp = run(&mut s, "document.inspect", detail);
            let row = &insp["timeline"][1];
            assert_eq!(row["notice"]["contact"], "along_line", "{label}: {row}");
            assert_eq!(row["notice"]["message"], "These bodies only touch along a line, so they were kept as separate bodies.", "{label}: {row}");
            assert_eq!(row["notice"]["action"]["params"]["set"], json!({"touching": "one_body"}), "{label}: {row}");
            assert!(insp["timeline"][0].get("notice").is_none(), "{label}: first feature has no notice");
        }
    }

    // Two spheres tangent at one point still report a point contact.
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 5, "center": [0, 0, 0], "operation": "new", "body_name": "S"}));
    let r = run(&mut s, "solid.sphere", json!({"radius": 5, "center": [10, 0, 0], "operation": "join", "targets": ["S"]}));
    assert_eq!(r["notice"]["contact"], "at_point", "{r}");
    let insp = run(&mut s, "document.inspect", json!({}));
    assert_eq!(insp["timeline"][1]["notice"]["contact"], "at_point", "{insp}");
}

/// A 1 mm floor extruded into a through hole, from the sketch the plate was extruded from: the
/// disc's wall lies on the hole's and its foot in the plate's bottom face. A wedge extruded
/// sideways on top keeps the plate from being a prism along Z (the 2D route would take it
/// otherwise), and the join failed with "boolean Union: the operation failed: no result".
#[test]
fn join_a_floor_into_a_through_hole() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.circle.center", json!({"center": [60, 30], "radius": 20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "profiles": [{"point": [5, 5]}], "distance": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Wedge"}));
    run(&mut s, "sketch.line", json!({"points": [[5, -10], [25, -10], [5, -16]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Wedge", "distance": 40, "operation": "join"}));
    let before = volume(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "profiles": [{"point": [60, 30]}], "distance": 1, "operation": "join"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    assert_eq!(st.bodies[0].body.lumps().unwrap().len(), 1);
    assert!(st.bodies[0].body.validity().is_empty(), "{:?}", st.bodies[0].body.validity());
    // Exact: the disc isn't moved to get the bodies to intersect, so the feature has no warning.
    let warning = s.model.results.last().and_then(|r| r.warning.clone());
    assert!(warning.is_none(), "{warning:?}");
    let added = volume(&mut s) - before;
    assert!(rel(added, PI * 400.0) < 1e-3, "{added}");
}

/// Two spheres of one size: the join's contact test tried every pair of their finely meshed
/// triangles and refused the join as too much work (#232).
#[test]
fn join_of_two_overlapping_equal_spheres_is_not_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [12, 0, 0], "body_name": "B"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    // Two spheres less the lens they share: 2 * 4/3 pi r^3 - pi (4r + d) (2r - d)^2 / 12.
    let (r, d) = (10.0, 12.0);
    let want = 2.0 * 4.0 / 3.0 * PI * r * r * r - PI * (4.0 * r + d) * (2.0 * r - d) * (2.0 * r - d) / 12.0;
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-3, "{got} vs {want}");
}

/// Refs #7112: the default cylinder cuts the upper half from a centred sphere.
#[test]
fn cylinder_cut_at_sphere_equator_leaves_a_valid_hemisphere() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"diameter": "20 mm"}));
    run(&mut s, "solid.cylinder", json!({"diameter": "20 mm", "height": "20 mm", "operation": "cut"}));
    // Cylinder radius 10 covers every sphere section above z=0. The lower half
    // remains: V = (2/3) pi r^3, with centroid z = -3r/8.
    let got = volume(&mut s);
    let want = 2.0 * PI * 1000.0 / 3.0;
    assert!((got - want).abs() < 1e-5, "{got} vs {want}");
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.bodies[0].body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let measured = solidcraft_kernel::measure(body).unwrap();
    assert!((measured.bbox.min.z + 10.0).abs() < 1e-6);
    assert!(measured.bbox.max.z.abs() < 1e-6);
    assert_eq!(body.classify_point(Vec3::new(0., 0., -5.)).unwrap(), solidcraft_kernel::PointClass::Inside);
    assert_eq!(body.classify_point(Vec3::new(0., 0., 5.)).unwrap(), solidcraft_kernel::PointClass::Outside);
}

/// Area two discs of radii `r1`, `r2` with centres `d` apart have in common.
fn disc_overlap(r1: f64, r2: f64, d: f64) -> f64 {
    if d >= r1 + r2 {
        return 0.0;
    }
    if d <= (r1 - r2).abs() {
        return PI * r1.min(r2) * r1.min(r2);
    }
    let a = ((d * d + r1 * r1 - r2 * r2) / (2.0 * d * r1)).det_acos();
    let b = ((d * d + r2 * r2 - r1 * r1) / (2.0 * d * r2)).det_acos();
    r1 * r1 * a + r2 * r2 * b - 0.5 * ((-d + r1 + r2) * (d + r1 - r2) * (d - r1 + r2) * (d + r1 + r2)).sqrt()
}

/// Two thick rings 11 mm apart: their walls cross, and the join was refused as too much work (#232).
#[test]
fn join_of_two_overlapping_rings_is_not_refused() {
    let mut s = Session::default();
    for (name, x) in [("RingA", 0.0), ("RingB", 11.0)] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"diameter": 120, "height": 60, "base": [x, 0, 0], "operation": "new", "name": format!("{name}Outer"), "body_name": name}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"diameter": 96, "height": 60, "base": [x, 0, 0], "operation": "cut", "targets": [name], "name": format!("{name}Bore")}),
        );
    }
    run(&mut s, "solid.combine", json!({"target": "RingA", "tools": ["RingB"], "operation": "join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    // Union of the two rings' plan areas: both less what they share, which is the overlap of the
    // two outer discs less the two bores (each inside the other's outer disc) plus the bores' own overlap.
    let (outer, bore, d) = (60.0, 48.0, 11.0);
    let ring = PI * (outer * outer - bore * bore);
    let shared = disc_overlap(outer, outer, d) - 2.0 * disc_overlap(bore, outer, d) + disc_overlap(bore, bore, d);
    let want = (2.0 * ring - shared) * 60.0;
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-3, "{got} vs {want}");
}

/// A disc with a lobe on its rim, patterned six times about its centre: every copy shares the
/// whole disc with the target, and joining them was refused as too much contact work (#1029).
#[test]
fn join_of_a_lobed_disc_pattern_is_not_refused() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 15}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 7.5], "diameter": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "profiles": "all", "operation": "new", "body_name": "Disc"}));
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Disc"], "axis": "Z", "count": 6}));
    let tools: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).filter(|n| n != "Disc").collect();
    assert_eq!(tools.len(), 5);
    run(&mut s, "solid.combine", json!({"target": "Disc", "tools": tools, "operation": "join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    // The disc plus six lobes, each less the part inside the disc; neighbouring lobes stay apart.
    let (disc, lobe) = (7.5, 2.5);
    let want = (PI * disc * disc + 6.0 * (PI * lobe * lobe - disc_overlap(disc, lobe, disc))) * 10.0;
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-3, "{got} vs {want}");
}

mod barrel_join;
mod blend_fit;
mod chamfer_open_rim_saved;
mod chamfer_two_distance_saved;
mod component_frames;
mod curvature_radius;
mod curved_seam_round;
mod drafted_off_xy_saved;
mod flush_join_loft;
mod gltf_import;
mod import_component;
mod kernel_pool;
mod kicad_import;
mod large_step_import;
mod loft_ring;
mod loft_spacing;
mod mirror_placed;
mod mirror_planes;
#[cfg(not(target_arch = "wasm32"))]
mod native_cad_import;
mod nudge_slivers;
#[cfg(not(target_arch = "wasm32"))]
mod openusd;
mod path_scope;
mod pleat_join;
mod primitive_points;
mod rim_cut;
mod robustness;
mod rounded_loft_face;
mod sphere_lens;
mod spiral_join;
mod step_import_options;
mod sweep_into_itself;
mod xz_plane;

/// Plan area a round of radius `r` fills at the concave corner `x` where circles (c1, r1) and
/// (c2, r2) cross: the triangle of its contacts and the corner, less the three circular segments.
fn round_gap(c1: [f64; 2], r1: f64, c2: [f64; 2], r2: f64, x: [f64; 2], r: f64) -> f64 {
    let (a, b) = (r1 + r, r2 + r);
    let d = (c2[0] - c1[0]).det_hypot(c2[1] - c1[1]);
    let u = [(c2[0] - c1[0]) / d, (c2[1] - c1[1]) / d];
    let along = (a * a - b * b + d * d) / (2.0 * d);
    let side = if (x[0] - c1[0]) * -u[1] + (x[1] - c1[1]) * u[0] < 0.0 { -1.0 } else { 1.0 };
    let off = (a * a - along * along).sqrt() * side;
    let f = [c1[0] + u[0] * along - u[1] * off, c1[1] + u[1] * along + u[0] * off];
    let t1 = [c1[0] + (f[0] - c1[0]) * r1 / a, c1[1] + (f[1] - c1[1]) * r1 / a];
    let t2 = [c2[0] + (f[0] - c2[0]) * r2 / b, c2[1] + (f[1] - c2[1]) * r2 / b];
    let angle = |c: [f64; 2], p: [f64; 2], q: [f64; 2]| {
        let (v, w) = ([p[0] - c[0], p[1] - c[1]], [q[0] - c[0], q[1] - c[1]]);
        ((v[0] * w[0] + v[1] * w[1]) / (v[0].det_hypot(v[1]) * w[0].det_hypot(w[1]))).clamp(-1.0, 1.0).det_acos()
    };
    let segment = |r: f64, t: f64| r * r * (t - t.det_sin()) / 2.0;
    let triangle = ((x[0] - t1[0]) * (t2[1] - t1[1]) - (t2[0] - t1[0]) * (x[1] - t1[1])).abs() / 2.0;
    triangle - segment(r1, angle(c1, t1, x)) - segment(r2, angle(c2, x, t2)) - segment(r, angle(f, t2, t1))
}

/// A profile of two overlapping arcs, extruded: the vertical edges where the two walls meet are
/// straight lines between cylinders, and their rounds end on the caps across curved edges.
#[test]
fn fillet_the_edges_between_two_overlapping_cylinders() {
    let (c1, r1) = ([0.0, 0.0], 17.140595088852663);
    let (c2, r2) = ([10.715766135516247, 13.378055020402751], 9.666944358807896);
    let (p, q) = ([1.7728134670876865, 17.048669520256194], [16.250324167975673, 5.452243981674495]);
    let profile = 1087.5018766864137;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": c1, "start": p, "end": q}));
    run(&mut s, "sketch.arc.center_point", json!({"center": c2, "start": q, "end": p}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert!(rel(si["profiles"][0]["area_mm2"].as_f64().unwrap(), profile) < 1e-9, "{si}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    let counts = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        (m["total"]["faces"].as_u64(), m["total"]["edges"].as_u64(), m["total"]["vertices"].as_u64())
    };
    assert_eq!(counts(&mut s), (Some(4), Some(6), Some(4)));
    let (gp, gq) = (round_gap(c1, r1, c2, r2, p, 6.0), round_gap(c1, r1, c2, r2, q, 6.0));
    // One round: a blend face; the edge becomes two contact lines and two end arcs.
    run(&mut s, "solid.fillet", json!({"edges": [[p[0], p[1], 5]], "radius": 6, "name": "Round"}));
    let (v, expect) = (volume(&mut s), (profile + gp) * 10.0);
    assert!(rel(v, expect) < 2e-4, "{v} vs {expect}");
    assert_eq!(counts(&mut s), (Some(5), Some(9), Some(6)));
    // Both corners in one fillet.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Round", "command": "solid.fillet", "params": {"edges": [[p[0], p[1], 5], [q[0], q[1], 5]], "radius": 6}}),
    );
    let (v, expect) = (volume(&mut s), (profile + gp + gq) * 10.0);
    assert!(rel(v, expect) < 2e-4, "{v} vs {expect}");
    assert_eq!(counts(&mut s), (Some(6), Some(12), Some(8)));
    // A larger round, whose contacts are found on the long arcs from their far ends too.
    run(&mut s, "timeline.redefine", json!({"feature": "Round", "command": "solid.fillet", "params": {"edges": [[q[0], q[1], 5]], "radius": 13}}));
    let (v, expect) = (volume(&mut s), (profile + round_gap(c1, r1, c2, r2, q, 13.0)) * 10.0);
    assert!(rel(v, expect) < 2e-4, "{v} vs {expect}");
}

/// #16613: a hook on a post of radius 34: an arc of radius 23 about (45, 0) from the post's
/// circle round to it again, with an opening of radius 11 about the same centre, which touches the
/// post's circle at (34, 0). Extruded 10 mm, the region between the arc, the post's circle and
/// the opening failed (or filled the opening), unless the opening stood off the post. It is the
/// arc's disc less its lens with the post (two circles' overlap in closed form) and the opening,
/// alone or joined to the post as one closed body.
#[test]
fn a_hook_whose_opening_touches_the_post_extrudes_around_the_opening() {
    let (post, arc, opening, d): (f64, f64, f64, f64) = (34.0, 23.0, 11.0, 45.0);
    let lens = arc * arc * ((d * d + arc * arc - post * post) / (2.0 * d * arc)).det_acos()
        + post * post * ((d * d + post * post - arc * arc) / (2.0 * d * post)).det_acos()
        - 0.5 * ((-d + arc + post) * (d + arc - post) * (d - arc + post) * (d + arc + post)).sqrt();
    let hook = 10.0 * (PI * arc * arc - lens - PI * opening * opening);
    // where the arc meets the post's circle
    let x = (d * d + post * post - arc * arc) / (2.0 * d);
    let y = (post * post - x * x).sqrt();
    for joined in [false, true] {
        let mut s = Session::default();
        if joined {
            run(&mut s, "solid.cylinder", json!({"radius": post, "height": 10, "body_name": "Post"}));
        }
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hook"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": post}));
        run(&mut s, "sketch.circle.center", json!({"center": [d, 0], "radius": opening}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [d, 0], "start": [x, -y], "end": [x, y]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "Hook", "profiles": [{"point": [62, 0]}], "exact_regions": true, "distance": 10});
        if joined {
            p["operation"] = json!("join");
            p["targets"] = json!(["Post"]);
        }
        if let Err(e) = s.execute("solid.extrude", &p) {
            panic!("joined {joined}: {e}");
        }
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "joined {joined}: {m}");
        assert_eq!(m["bodies"][0]["closed"], json!(true), "joined {joined}: {m}");
        let want = hook + if joined { PI * post * post * 10.0 } else { 0.0 };
        let v = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(v, want) < 1e-9, "joined {joined}: {v} vs {want}");
    }
}

/// A bar 40 long, 16 wide and 10 tall whose far end is a half disc of radius 8 about (40, 8),
/// with a disc of radius 8 about the same centre sketched on its top (the top's outline
/// projected) and extruded 10 up, joined: the bar's sides run tangent into the cylinder.
/// V0 = 40·16·10 + π·8²·10/2 + π·8²·10.
fn peg(s: &mut Session) -> f64 {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Peg"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    run(s, "sketch.arc.center_point", json!({"center": [40, 8], "start": [40, 0], "end": [40, 16]}));
    run(s, "sketch.line", json!({"points": [[40, 16], [0, 16]]}));
    run(s, "sketch.line", json!({"points": [[0, 16], [0, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Peg", "distance": 10, "body_name": "Peg"}));
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Top"}));
    run(s, "sketch.project", json!({"refs": [{"face": [2, 8, 10]}]}));
    run(s, "sketch.circle.center", json!({"center": [40, 8], "radius": 8}));
    run(s, "sketch.finish", json!({}));
    run(
        s,
        "solid.extrude",
        json!({"sketch": "Top", "distance": 10, "operation": "join", "targets": ["Peg"], "profiles": [{"point": [40, 8]}], "exact_regions": true}),
    );
    6400.0 + 960.0 * PI
}

/// Simpson's rule over [a, b] with `n` (even) intervals.
fn simpson(f: impl Fn(f64) -> f64, a: f64, b: f64, n: usize) -> f64 {
    let h = (b - a) / n as f64;
    let inner: f64 = (1..n).map(|i| if i % 2 == 1 { 4.0 } else { 2.0 } * f(a + h * i as f64)).sum();
    (f(a) + f(b) + inner) * h / 3.0
}

/// The material an r2 round of the peg's front top edge (y = 0, z = 10) takes off: the spandrel
/// (height 2 - sqrt(4 - (2 - y)²) above the round at y) from x = `from` to where the cylinder's
/// wall, x = 40 - sqrt(64 - (8 - y)²), takes over (the round runs into the wall there).
fn peg_front_round(from: f64) -> f64 {
    let spandrel = |y: f64| 2.0 - (4.0 - (2.0 - y) * (2.0 - y)).max(0.0).sqrt();
    let wall = |y: f64| 40.0 - (64.0 - (8.0 - y) * (8.0 - y)).max(0.0).sqrt();
    simpson(|y| spandrel(y) * (wall(y) - from), 0.0, 2.0, 20_000)
}

#[cfg(feature = "solidcore")]
/// The peg's front top edge rounded r2: SMLib's result holds the upper half of the cylinder's
/// wall as a rational spline whose parameter range runs more than a turn round, past the face's
/// trims (half a turn). Taken as a cylinder over the spline's range (past 360°) SMLib refused it
/// on the way back (SM_ERR_INVALID_INPUT), so the round seemed to build and the body could not
/// be measured or changed. It goes back as the cylinder over the face's own range: the body
/// measures, a round of the three edges at the bar's other top corner builds on it, and that
/// wall comes back from SMLib a cylinder of radius 8.
#[test]
fn rounds_on_a_bar_running_tangent_into_a_cylinder() {
    use solidcraft_kernel::api::eval::SurfaceEval as _;
    let mut s = Session::default();
    let v0 = peg(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 2}));
    let (v, expect) = (volume(&mut s), v0 - peg_front_round(0.0));
    assert!(rel(v, expect) < 1e-7, "{v} vs {expect}");
    // The vertical edge, the left top edge and the round's end arc on the left face: each
    // spandrel (1 - π/4)·r² along the edge outside the corner cube of side 2, the cube less the
    // rolling ball's eighth, 8 - 4π/3.
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 4], [0, 9, 10], [0, 0.5858, 9.4142]], "radius": 2}));
    let strip = (1.0 - PI / 4.0) * 4.0;
    let expect = v0 - peg_front_round(2.0) - strip * (8.0 + 14.0) - (8.0 - 4.0 * PI / 3.0);
    let v = volume(&mut s);
    assert!(rel(v, expect) < 1e-7, "{v} vs {expect}");
    for b in &s.model.state().bodies {
        let bad = b.body.validity();
        assert!(bad.is_empty(), "{}: {bad:?}", b.name);
    }
    // The wall's upper half (x < 40, z in [10, 20], round (40, 8)): every face on the surface
    // through (32, 8, 15) is a cylinder of radius 8.
    let state = s.model.state();
    let rec = state.bodies[0].body.record();
    let p0 = cad_values::Vec3::new(32.0, 8.0, 15.0);
    let on: Vec<&solidcraft_kernel::api::record::brep::Surface> = rec
        .faces
        .iter()
        .map(|f| &f.surface)
        .filter(|s| {
            let e = solidcraft_kernel::record_surface(s).ok();
            e.and_then(|e| e.project(p0, None, 1e-6).and_then(|uv| e.point(uv))).is_some_and(|q| q.dist(p0) < 1e-6)
        })
        .collect();
    let kinds: Vec<String> = on.iter().map(|s| format!("{s:?}").chars().take(48).collect()).collect();
    assert!(
        !on.is_empty()
            && on.iter().all(|s| matches!(s, solidcraft_kernel::api::record::brep::Surface::Cylinder { radius, .. } if (radius - 8.0).abs() < 1e-9)),
        "{kinds:?}"
    );
}

/// After the peg's front top round, the edge where that round runs into the cylinder's wall: its
/// faces are tangent at its lower end (40, 0, 8), where the round's contact with the front face
/// meets the wall's tangent line with it, and meet at a crease everywhere else. It is no smooth
/// edge (it was refused as one, judged at that end alone); the wall's seam with the front face,
/// tangent all along, still is.
#[test]
fn an_edge_tangent_at_one_end_only_is_not_smooth() {
    let mut s = Session::default();
    peg(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 2}));
    let fillet = |s: &mut Session, at: [f64; 3]| s.execute("solid.fillet", &json!({"edges": [at], "radius": 1, "tangent_chain": false}));
    if let Err(e) = fillet(&mut s, [37.2641, 0.4827, 9.3025]) {
        assert!(!e.to_string().contains("is smooth"), "{e}");
    }
    let seam = fillet(&mut s, [40.0, 0.0, 4.0]).unwrap_err().to_string();
    assert!(seam.contains("is smooth: its faces meet tangentially"), "{seam}");
}

/// The top outline of two overlapping cylinders whose concave edges were rounded: the walls of
/// the rounds meet the cylinders along the rolling-ball contact lines, straight but not lines.
#[test]
fn fillet_and_chamfer_the_top_loop_of_rounded_overlapping_cylinders() {
    use std::f64::consts::{PI, TAU};
    let (big, round, h) = (25.0_f64, 5.0_f64, 10.0);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": big}));
    run(&mut s, "sketch.circle.center", json!({"center": [-big, 0], "radius": big}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": h, "profiles": [0, 1, 2]}));
    // Plan view: ball centres at x = −12.5, |y| = yb; each round's arc turns by th, each big arc by
    // TAU − 2·a1, and the loop turns by TAU in all.
    let half = big / 2.0;
    let yb = ((big + round).det_powi(2) - half * half).sqrt();
    run(&mut s, "solid.fillet", json!({"edges": [[-half, half * 3f64.sqrt(), 5], [-half, -half * 3f64.sqrt(), 5]], "radius": round}));
    let (a1, th) = (yb.det_atan2(half), 2.0 * (half / (big + round)).det_asin());
    let base = volume(&mut s);
    let top = [[big, 0.0, h], [-2.0 * big, 0.0, h], [-half, yb - round, h], [-half, round - yb, h]];
    // Removed volume by Pappus: the corner's section swept along the loop at its centroid's offset.
    let removed = |area: f64, xb: f64| area * (2.0 * (TAU - 2.0 * a1) * (big - xb) + 2.0 * th * (round + xb));
    run(&mut s, "solid.fillet", json!({"edges": top, "radius": 2}));
    let r: f64 = 2.0;
    let expect = base - removed(r * r * (1.0 - PI / 4.0), (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI)) * r);
    let v = volume(&mut s);
    assert!((v - expect).abs() < 1.5, "{v} vs {expect}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["kernel"]["faces"].as_u64(), Some(10), "{m}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.chamfer", json!({"edges": top, "distance": 2}));
    let expect = base - removed(2.0, 2.0 / 3.0);
    let v = volume(&mut s);
    assert!((v - expect).abs() < 1.5, "{v} vs {expect}");
}

/// #20411: the top edge of an 8 mm extrusion of a closed control-point spline (24 and 48 poles
/// on the superellipse |x/35.75|⁴ + |y/73.75|⁴ = 1, at equal angles, as the report gives them)
/// rounds 1 mm. The round along the whole closed edge starts and ends at the wall's seam, and
/// was taken for a piece of one ball there (its two feet on the wall a rounding apart): it
/// failed with "the curve's cache is missing" (24) or "Fillet Face Creation Error" (48).
#[test]
fn a_closed_control_point_spline_s_extrusion_rounds_its_top_edge() {
    use std::f64::consts::TAU;
    let (a, b, h, r) = (35.75_f64, 73.75_f64, 8.0, 1.0);
    for n in [24_usize, 48] {
        let round5 = |v: f64| (v * 1e5).round() / 1e5;
        let poles: Vec<[f64; 2]> = (0..n)
            .map(|i| {
                let t = TAU * i as f64 / n as f64;
                let (c, s) = (t.det_cos(), t.det_sin());
                [round5(a * c.signum() * c.abs().sqrt()), round5(b * s.signum() * s.abs().sqrt())]
            })
            .collect();
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.spline.control_point", json!({"points": poles, "periodic": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": h}));
        let base = volume(&mut s);
        // the edge picked 0.2 mm outside its middle on the +x side, as in the report
        run(&mut s, "solid.fillet", json!({"edges": [[a, 0, h]], "radius": r}));
        // The outline's length: each span of the uniform cubic B-spline by Simpson's rule.
        let pole = |i: usize| poles[i % n];
        let speed = |i: usize, t: f64| {
            let w = [-3.0 * (1.0 - t).det_powi(2), 9.0 * t * t - 12.0 * t, -9.0 * t * t + 6.0 * t + 3.0, 3.0 * t * t];
            let (mut x, mut y) = (0.0, 0.0);
            for (j, wj) in w.iter().enumerate() {
                let p = pole(i + n - 1 + j);
                x += wj * p[0] / 6.0;
                y += wj * p[1] / 6.0;
            }
            x.det_hypot(y)
        };
        let steps = 400;
        let length: f64 = (0..n)
            .map(|i| {
                let dt = 1.0 / steps as f64;
                (0..steps)
                    .map(|k| {
                        let t = k as f64 * dt;
                        (speed(i, t) + 4.0 * speed(i, t + dt / 2.0) + speed(i, t + dt)) * dt / 6.0
                    })
                    .sum::<f64>()
            })
            .sum();
        // By Pappus: the corner's section, (1 − π/4)·r², swept along the outline drawn in by its
        // centroid's inset, (10 − 3π)/(3(4 − π))·r; a closed convex outline drawn in by d is
        // 2πd shorter (its curvature radius is over 14 mm everywhere).
        let inset = (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI)) * r;
        let removed = (1.0 - PI / 4.0) * r * r * (length - TAU * inset);
        let v = volume(&mut s);
        assert!(((base - v) - removed).abs() < 1e-3 * removed, "{n} poles: removed {} vs {removed}", base - v);
    }
}

/// Sketch a 40 x 30 rectangle with dimensions, extrude 20, fillet a vertical edge, cut a hole.
#[test]
fn box_fillet_cut_part() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [38, 29]}));
    let l: Vec<String> = r["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let corner = s.doc.sketch(s.active_sketch.unwrap()).unwrap().curves[0].clone();
    let start = match corner.kind {
        solidcraft_sketch::CurveKind::Line { a, .. } => s.doc.sketch(s.active_sketch.unwrap()).unwrap().points[a].id.clone(),
        _ => panic!(),
    };
    run(&mut s, "sketch.constraint.coincident", json!({"a": start, "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": [l[0]], "value": "width"}));
    run(&mut s, "sketch.dimension", json!({"entities": [l[1]], "value": 30}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(si["dof"], 0, "{si}");
    assert_eq!(si["profiles"].as_array().unwrap().len(), 1);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20}));
    assert!(rel(volume(&mut s), 24000.0) < 1e-9);
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10]], "radius": 3}));
    let filleted = 24000.0 - (9.0 - PI * 9.0 / 4.0) * 20.0;
    assert!(rel(volume(&mut s), filleted) < 2e-4);
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "operation": "cut"}));
    let expect = filleted - PI * 25.0 * 20.0;
    let v = volume(&mut s);
    assert!(rel(v, expect) < 5e-4, "{v} vs {expect}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["faces"], 8, "{m}");

    // Parameter edit re-evaluates the timeline from the sketch.
    let r = run(&mut s, "parameters.change", json!({"name": "width", "expression": "50"}));
    assert_eq!(r["errors"].as_array().unwrap().len(), 0, "{r}");
    let expect2 = 30000.0 - (9.0 - PI * 9.0 / 4.0) * 20.0 - PI * 25.0 * 20.0;
    assert!(rel(volume(&mut s), expect2) < 5e-4);

    // Undo the parameter change, redo it.
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), expect) < 5e-4);
    run(&mut s, "edit.redo", json!({}));
    assert!(rel(volume(&mut s), expect2) < 5e-4);

    // Export STL and STEP.
    let dir = std::env::temp_dir().join(format!("solidcraft-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("part.stl");
    run(&mut s, "file.export", json!({"path": stl.to_string_lossy()}));
    assert!(std::fs::metadata(&stl).unwrap().len() > 1000);
    let step = dir.join("part.step");
    run(&mut s, "file.export", json!({"path": step.to_string_lossy()}));
    assert!(std::fs::read_to_string(&step).unwrap().contains("ISO-10303-21"));
    let design = dir.join("part.solidcraft");
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
    let mut s2 = Session::default();
    run(&mut s2, "doc.open", json!({"path": design.to_string_lossy()}));
    assert!(rel(volume(&mut s2), expect2) < 5e-4);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn revolve_and_primitives() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [15, 0], [15, 5], [10, 5]], "closed": true}));
    run(&mut s, "solid.revolve", json!({"axis": "y"}));
    assert!(rel(volume(&mut s), PI * 125.0 * 5.0) < 5e-4);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 20, "base": [35, 5, -5]}));
    run(&mut s, "solid.combine", json!({"target": "Body2", "tools": ["Body3"], "operation": "cut"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 2, "{m}");
    assert!(rel(m["bodies"][1]["volume_mm3"].as_f64().unwrap(), 1000.0 - PI * 4.0 * 10.0) < 5e-4);
    run(&mut s, "solid.chamfer", json!({"edges": [[30, 5, 10]], "distance": 1}));
    run(&mut s, "timeline.rollback", json!({"position": 3}));
    assert_eq!(run(&mut s, "inspect.measure", json!({}))["body_count"], 2);
    run(&mut s, "timeline.rollback", json!({}));
    run(&mut s, "timeline.edit", json!({"feature": "Revolve1", "set": {"angle": "180 deg"}}));
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["Body1"]}));
    assert!(rel(m["total"]["volume_mm3"].as_f64().unwrap(), PI * 125.0 * 5.0 / 2.0) < 5e-4);
}

/// #726: a revolve swept each profile edge into two or three patches and left the planar ones
/// apart, so a pick on such a face took part of it, and a sketch or an extrude there was refused
/// ("the selected planar face no longer exists") until a later feature merged them.
#[test]
fn revolved_planar_faces_come_out_whole() {
    for angle in [360, 240] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ"}));
        run(&mut s, "sketch.line", json!({"points": [[8, 0], [30, 0], [30, -6], [18, -6], [18, -22], [8, -22]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"axis": "Z", "angle": angle}));
        // Picks at 170°, in the last patch, which 240° covers whichever way it turns.
        let at = |r: f64, z: f64| json!([r * 170f64.to_radians().det_cos(), r * 170f64.to_radians().det_sin(), z]);
        // The flange's top annulus (z = 6, r 18…30), well inside it.
        let sk = run(&mut s, "sketch.create", json!({"plane": {"face": at(24.0, 6.0)}}));
        assert_eq!(sk["attachment"], "exact_face", "{angle}°: {sk}");
        run(&mut s, "sketch.finish", json!({}));
        // The bottom annulus (z = 0, r 8…30).
        let v = volume(&mut s);
        run(&mut s, "solid.extrude", json!({"face": at(20.0, 0.0), "distance": 2, "operation": "join"}));
        assert!(volume(&mut s) > v + 1.0, "{angle}°: the extrude added nothing");
    }
}

/// A profile edge almost square to the axis that rises less along it than the cone
/// recogniser's height floor (1e-6 mm) comes out a surface of revolution, which the body reads
/// back with, so the body measures (#17085). Before, Revolve wrote a cone the record reader
/// refused ("a NURBS form that is not its analytic surface"): Revolve reported success and
/// Measure and Fillet then failed. The axis is `l1` (along X), so the fourth point's offset
/// `dx` is the edge's rise along the axis; 1e-7 on a full turn is the issue's own script.
/// Controls, which measured before the fix too: square (dx 0) the edge sweeps a plane, a rise
/// of 1e-9 is not written as a cone, and at dx 1e-5 the cone is tall enough to read back. The
/// 1e-6 relative bound is Measure's accuracy with room (the doc of
/// `solidcraft_smlib::MEASURE_ACCURACY`: analytic primitives within 2e-7 of their
/// closed forms): it shows the body measures at the right volume, not that it resolves the
/// rise (1e-9 changes the volume by 1e-10 relative).
#[test]
fn revolved_edge_almost_square_to_the_axis_reads_back() {
    // Pappus, for each turn and offset of the fourth point (exact rational arithmetic on the
    // profile, times 2 pi and the turn's share of a full one).
    let cases = [
        ("360 deg", 0.0, 61.308285354560), // control
        ("360 deg", 1e-7, 61.308286062989),
        ("360 deg", 1e-9, 61.308285361644), // control
        ("360 deg", -1e-7, 61.308284646131),
        ("360 deg", 1e-5, 61.308356197474), // control
        ("90 deg", 1e-7, 15.327071515747),
        ("90 deg", 1e-9, 15.327071340411), // control
        ("90 deg", -1e-7, 15.327071161533),
    ];
    let mut wrong = Vec::new();
    for (angle, dx, want) in cases {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [6, 0], [6, 1], [6.0 + dx, 1.01], [5, 2.5], [0, 1]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"axis": "l1", "angle": angle, "body_name": "B"}));
        let v = volume(&mut s);
        if rel(v, want) >= 1e-6 {
            wrong.push(format!("{angle} dx {dx:e}: volume {v}, want {want}"));
        }
    }
    // A sketch fillet that leaves a short remnant of an edge drawn a hair off square: the edge
    // from (6, 1) to (6 + dx, 2) is rounded into the top by 0.95, leaving 0.05 of it, which
    // rises 5e-7 along the axis at dx 1e-5. Each is measured against its closed form (Pappus
    // on the outline less the fillet's corner, the kite between corner, tangent points and
    // centre less the circular sector, worked in double precision; square, the corner is
    // r^2 (1 - pi/4) at its centroid), to the same bound. Square (dx 0) is the control.
    for (dx, want) in [(0.0, 73.222621144273), (1e-5, 73.222625776381)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [6, 0], [6, 1], [6.0 + dx, 2], [0, 2]], "closed": true}));
        run(&mut s, "sketch.fillet", json!({"a": "l3", "b": "l4", "radius": 0.95}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"axis": "l1", "angle": "360 deg", "body_name": "B"}));
        let v = volume(&mut s);
        if rel(v, want) >= 1e-6 {
            wrong.push(format!("filleted dx {dx:e}: volume {v}, want {want}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A profile arc that bows out of its chord by less than a micrometre (radius 140, chord 0.01,
/// sagitta 9e-8) revolves into a body that measures and splits (#15385). Revolve writes its face
/// as a torus whose NURBS form SMLib's torus test does not find (a tube swept over 4e-3 degrees).
/// The flat reader refused that face ("a NURBS form that is not its analytic surface"), so the
/// body did not read back and Split Body failed with it; it now reads it back as the arrays' own
/// torus where the kernel proves it on the form, or as the form itself
/// (`AnalyticSupport::build_unless_found_stands`). The profile is a cylinder of radius 20 up to the arc
/// and a cone to the apex at 40: its volume is theirs less the arc's segment swept round the
/// axis (Pappus, 7.5e-8 mm3). Split 10 along the axis, the lower half is the cylinder of height
/// 10. The 1e-6 relative bound is that of `revolved_edge_almost_square_to_the_axis_reads_back`.
#[test]
fn a_profile_arc_almost_straight_revolves_into_a_body_that_splits() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 40], [0, 0], [20, 0], [20, 20]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [160, 20.005], "start": [20, 20.01], "end": [20, 20]}));
    run(&mut s, "sketch.line", json!({"points": [[20, 20.01], [0, 40]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": "l1", "angle": "360 deg", "body_name": "B"}));
    let whole = 33_518.699_218_625_91;
    let v = volume(&mut s);
    assert!(rel(v, whole) < 1e-6, "revolved: volume {v}, want {whole}");
    // the sketch's y runs along -Z
    run(&mut s, "solid.split_body", json!({"body": "B", "plane": {"origin": [0, 0, -10], "normal": [0, 0, 1]}}));
    let part = |s: &Session, b: &str| s.model.state().body(b).unwrap().measure().unwrap().volume;
    let (low, high) = (part(&s, "B"), part(&s, "B (1)"));
    let cylinder = PI * 400.0 * 10.0;
    assert!(rel(low, cylinder) < 1e-6 && rel(high, whole - cylinder) < 1e-6, "split: {low} + {high}, want {cylinder} + {}", whole - cylinder);
}

/// A spherical shell (a half ring between two arcs, both radial lines on the axis) revolved on a
/// sketch plane that does not pass through the origin: the body is the shell, as it is on XY.
/// Before, built in place, it measured a third too large (truck tessellates the degenerate faces
/// on the axis reliably only with the axis through the origin).
#[test]
fn revolve_a_spherical_shell_off_the_origin() {
    for (plane, z) in [(json!("XY"), 0.0), (json!({"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}), 10.0)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "Ring"}));
        run(&mut s, "sketch.line", json!({"points": [[-40, 0], [40, 0]]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [40, 0], "end": [-40, 0]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [18.5, 0], "end": [-18.5, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        // The half ring: the larger of the two regions above the axis.
        let si = run(&mut s, "sketch.inspect", json!({"sketch": "Ring"}));
        let ring = si["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .max_by(|a, b| a["area_mm2"].as_f64().unwrap().total_cmp(&b["area_mm2"].as_f64().unwrap()))
            .unwrap()["index"]
            .clone();
        run(&mut s, "solid.revolve", json!({"sketch": "Ring", "profiles": [ring], "axis": "l1", "body_name": "Shell"}));
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["Shell"]}));
        let want = 4.0 / 3.0 * PI * (40.0f64.det_powi(3) - 18.5f64.det_powi(3));
        let v = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(v, want) < 5e-4, "plane at z {z}: {v} vs {want}");
        let b = &m["bodies"][0]["bbox"];
        assert!((b["min"][2].as_f64().unwrap() - (z - 40.0)).abs() < 1e-6 && (b["max"][2].as_f64().unwrap() - (z + 40.0)).abs() < 1e-6, "{b}");
    }
}

/// #15647: a bulb profile (a line along the base, one up the side, four three-point arcs to a tip
/// on the axis, and a line back down the axis) revolved a full turn about an edge on the axis
/// failed with "a face between two material regions or two empty ones". It builds about a line
/// drawn over that edge and past both ends, the same line as construction, or the edge itself:
/// one closed body of 6 faces (the base disk, the side cylinder and the four arcs' surfaces),
/// `V = pi ∮ r² dz` around the profile, each arc's share in closed form.
#[test]
fn a_profile_revolved_about_its_own_edge_on_the_axis_builds() {
    // ∫ r² dz along the arc through `a`, `b` and `c` in (r, z): with r = cx + R cos t and
    // z = cz + R sin t, R ∫ (cx + R cos t)² cos t dt.
    let arc = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
        let sq = |p: [f64; 2]| p[0] * p[0] + p[1] * p[1];
        let cx = (sq(a) * (b[1] - c[1]) + sq(b) * (c[1] - a[1]) + sq(c) * (a[1] - b[1])) / d;
        let cz = (sq(a) * (c[0] - b[0]) + sq(b) * (a[0] - c[0]) + sq(c) * (b[0] - a[0])) / d;
        let r = (a[0] - cx).det_hypot(a[1] - cz);
        let at = |p: [f64; 2]| (p[1] - cz).det_atan2(p[0] - cx);
        let (ta, tb, tc) = (at(a), at(b), at(c));
        let ccw = (tc - ta).rem_euclid(2.0 * PI);
        let sweep = if (tb - ta).rem_euclid(2.0 * PI) < ccw { ccw } else { ccw - 2.0 * PI };
        let f = |t: f64| {
            cx * cx * t.det_sin() + 2.0 * cx * r * (t / 2.0 + (2.0 * t).det_sin() / 4.0) + r * r * (t.det_sin() - t.det_sin().det_powi(3) / 3.0)
        };
        r * (f(ta + sweep) - f(ta))
    };
    let arcs = [
        [[10., 20.], [13., 31.], [20., 40.]],
        [[20., 40.], [21., 51.], [15., 60.]],
        [[15., 60.], [11., 67.], [5., 72.]],
        [[5., 72.], [2.5, 73.5], [0., 74.]],
    ];
    // The side line r = 10 from z = 0 to 20, then the arcs; the base and the axis add nothing.
    let want = PI * (100.0 * 20.0 + arcs.iter().map(|[a, b, c]| arc(*a, *b, *c)).sum::<f64>());
    for (axis, line) in [("l3", Some(false)), ("l3", Some(true)), ("l7", None)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Bulb"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 20]], "ids": ["l1", "l2"]}));
        for (i, [a, b, c]) in arcs.iter().enumerate() {
            run(&mut s, "sketch.arc.three_point", json!({"start": a, "through": b, "end": c, "id": format!("a{}", i + 1)}));
        }
        run(&mut s, "sketch.line", json!({"points": [[0, 74], [0, 0]], "ids": ["l7"]}));
        if let Some(construction) = line {
            run(&mut s, "sketch.line", json!({"points": [[0, -10], [0, 85]], "ids": ["l3"], "construction": construction}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let p = json!({"sketch": "Bulb", "profiles": [0], "axis": axis, "angle": "360 deg", "exact_regions": true, "operation": "new"});
        if let Err(e) = s.execute("solid.revolve", &p) {
            panic!("about {axis} ({line:?}): {e}");
        }
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{axis} ({line:?}): {m}");
        assert_eq!(m["bodies"][0]["closed"], json!(true), "{axis} ({line:?}): {m}");
        assert_eq!(m["bodies"][0]["faces"].as_u64(), Some(6), "{axis} ({line:?}): {m}");
        let v = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(v, want) < 1e-6, "{axis} ({line:?}): {v} vs {want}");
    }
}

fn split_revolve_profile(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XZ", "flip": true, "name": "Pot"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [66.14378277661477, 0]], "ids": ["base"]}));
    run(s, "sketch.arc.center_point", json!({"center": [0, 75], "start": [66.14378277661477, 0], "end": [0, 175], "id": "round"}));
    run(s, "sketch.line", json!({"points": [[0, 175], [0, 0]], "ids": ["axis"]}));
    run(s, "sketch.line", json!({"points": [[0, 250], [40, 250]], "ids": ["top"]}));
    run(
        s,
        "sketch.arc.center_point",
        json!({
            "center": [40, 190], "start": [40, 250], "end": [95.4327719506772, 167.0389940580946], "clockwise": true, "id": "bend"
        }),
    );
    run(s, "sketch.line", json!({"points": [[95.4327719506772, 167.0389940580946], [57.308972344637716, 75]], "ids": ["leg"]}));
    run(s, "sketch.finish", json!({}));
    assert_eq!(s.model.state().sketches[0].profiles[0].outer_curves.iter().filter(|id| *id == "round").count(), 2);
}

#[test]
fn a_revolved_arc_split_by_a_handle_path_keeps_one_face_and_takes_its_round() {
    // #18537: the open leg cuts the pot profile into two arcs on the same circle.
    // Revolving them as separate faces introduced a boundary through the handle junction.
    let mut s = Session::default();
    split_revolve_profile(&mut s);
    run(&mut s, "solid.revolve", json!({"sketch": "Pot", "profiles": [{"curves": ["base", "round", "axis"]}], "axis": {"curve": "axis"}}));
    let faces = run(&mut s, "model.faces", json!({"body": "Body1"}));
    let names: Vec<&str> = faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 2, "one spherical face and the bottom plane: {names:?}");
    assert!(names.contains(&"F2:side:round") && names.contains(&"F2:side:base"), "{names:?}");
    // Sphere R100 minus its bottom cap of height 25.
    let want = 4.0 / 3.0 * PI * 100.0f64.det_powi(3) - PI * 25.0f64.det_powi(2) * (100.0 - 25.0 / 3.0);
    assert!(rel(volume(&mut s), want) < 5e-4);
    run(&mut s, "sketch.create", json!({"plane": "YZ", "flip": "y", "name": "Handle"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 250], "radius": 17.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", json!({"sketch": "Handle", "path_sketch": "Pot", "path": ["top", "bend", "leg"], "operation": "join"}));
    let before = volume(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[81.4, 17.5, 133.1]], "radius": 15}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["body_count"], 1);
    assert_eq!(measured["bodies"][0]["closed"], true);
    assert!(measured["total"]["volume_mm3"].as_f64().unwrap() > before, "the concave junction round adds material");
}

#[test]
fn an_old_split_revolve_reopens_with_both_named_faces() {
    let mut s = Session::default();
    split_revolve_profile(&mut s);
    let params = json!({"sketch": "Pot", "profiles": [{"curves": ["base", "round", "axis"]}], "axis": {"curve": "axis"}});
    let mut legacy_params = params.clone();
    legacy_params["join_profile_arcs"] = json!(false);
    run(&mut s, "solid.revolve", legacy_params);
    let picks = [[100.0, 0.0, 75.0], [60.0, 0.0, 155.0]];
    for (pick, name) in picks.iter().zip(["Lower", "Upper"]) {
        run(&mut s, "construct.plane.tangent", json!({"face": {"face": pick}, "name": name}));
    }

    // The old format had no joining option. The planes hold the exact names of the two
    // faces, as they would in a design saved before Revolve could join the arcs.
    let mut legacy: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    legacy["format"] = json!("solidcraft/58");
    legacy.as_object_mut().unwrap().remove("format_pending");
    assert!(legacy["features"][1].get("join_profile_arcs").is_none());
    let names = [2, 3].map(|i| legacy["features"][i]["plane"]["face"]["name"].as_str().unwrap().to_owned());
    assert_eq!(names, ["F2:side:round#[F2:side:base]", "F2:side:round"]);

    let dir = std::env::temp_dir().join(format!("solidcraft-split-revolve-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("legacy.solidcraft");
    std::fs::write(&path, legacy.to_string()).unwrap();
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": path}));
    let check = |s: &Session| {
        let state = s.model.state();
        let body = state.body("Body1").unwrap();
        assert_eq!(body.body.face_count(), 3, "both original sphere faces and the bottom plane");
        let faces: Vec<_> = names
            .iter()
            .zip(picks)
            .map(|(name, pick)| {
                let pick = Vec3::from(pick);
                let (face, _) = solidcraft_doc::naming::face_on_body(body, name, pick).unwrap();
                let (distance, exact_face) = body.body.nearest_face(pick).unwrap();
                assert!(distance < 1e-5, "{name}: {distance}");
                assert_eq!(face, exact_face, "{name}");
                face
            })
            .collect();
        assert_ne!(faces[0], faces[1]);
        let planes = crate::view::construction_planes(s);
        assert!(planes.iter().any(|(_, name, _)| name == "Lower") && planes.iter().any(|(_, name, _)| name == "Upper"));
    };
    check(&reopened);
    // An ordinary redefine of an old feature keeps its topology, including when its
    // original command parameters did not specify an arc-joining mode.
    run(&mut reopened, "timeline.redefine", json!({"feature": "Revolve1", "command": "solid.revolve", "params": params}));
    check(&reopened);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn extrude_of_adjacent_profiles_has_whole_edges() {
    // A holder from two regions of one sketch (a disc and the ring around it, both cut off by a
    // chord): the chord used to stay split where the inner circle met it, leaving vertices right
    // on the surface of a handle of that radius, and cutting the handle out of the holder failed.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Holder"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 40}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 35}));
    let x = (40.0f64 * 40.0 - 33.0 * 33.0).sqrt();
    run(&mut s, "sketch.line", json!({"points": [[-x, -33], [x, -33]]}));
    run(&mut s, "sketch.finish", json!({}));
    let si = run(&mut s, "sketch.inspect", json!({"sketch": "Holder"}));
    let below: Vec<Value> = si["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| (500.0..4900.0).contains(&p["area_mm2"].as_f64().unwrap()))
        .map(|p| p["index"].clone())
        .collect();
    assert_eq!(below.len(), 2, "{si}");
    run(&mut s, "solid.extrude", json!({"sketch": "Holder", "profiles": below, "distance": 23, "body_name": "Holder"}));
    let topo = run(&mut s, "model.faces", json!({"body": "Holder"}));
    // The arc side (one face: SMLib keeps a cylinder's arc of more than half a turn whole), the
    // chord's flat side and the two ends.
    assert_eq!(topo["faces"].as_array().unwrap().len(), 4, "a cut-off cylinder: {topo}");
    let lo = run(&mut s, "inspect.measure", json!({"bodies": ["Holder"]}))["bodies"][0]["bbox"]["min"][1].as_f64().unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["Holder"], "translate": [0, -5.0 - lo, 0]}));
    // The handle: r35 on the Y axis with a bevelled end.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Handle"}));
    for pts in [
        [[0.0, 0.0], [0.0, 230.0]],
        [[0.0, 0.0], [25.0, 0.0]],
        [[25.0, 0.0], [35.0, 11.5]],
        [[35.0, 11.5], [35.0, 230.0]],
        [[35.0, 230.0], [0.0, 230.0]],
    ] {
        run(&mut s, "sketch.line", json!({ "points": pts }));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Handle", "profiles": [0], "axis": "Y", "body_name": "Handle"}));
    let before = run(&mut s, "inspect.measure", json!({"bodies": ["Holder"]}))["total"]["volume_mm3"].as_f64().unwrap();
    run(&mut s, "solid.combine", json!({"target": "Holder", "tools": ["Handle"], "operation": "cut", "keep_tools": true}));
    let after = run(&mut s, "inspect.measure", json!({"bodies": ["Holder"]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!(after > 1000.0 && after < before * 0.5, "{before} -> {after}");
}

#[test]
fn sketch_tools_and_constraints() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [10, 5]}));
    run(&mut s, "sketch.rectangle.three_point", json!({"p0": [20, 0], "p1": [30, 5], "p2": [28, 10]}));
    run(&mut s, "sketch.circle.two_point", json!({"p0": [40, 0], "p1": [44, 0]}));
    run(&mut s, "sketch.circle.three_point", json!({"p0": [50, 0], "p1": [52, 2], "p2": [54, 0]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [60, 0], "end": [64, 0], "through": [62, 2]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [70, 0], "start": [72, 0], "end": [70, 2]}));
    run(&mut s, "sketch.polygon.inscribed", json!({"center": [80, 0], "radius": 3, "sides": 6}));
    run(&mut s, "sketch.polygon.circumscribed", json!({"center": [90, 0], "radius": 3, "sides": 5}));
    run(&mut s, "sketch.polygon.edge", json!({"p0": [100, 0], "p1": [103, 0], "sides": 4}));
    run(&mut s, "sketch.slot.center_to_center", json!({"p0": [110, 0], "p1": [120, 0], "width": 4}));
    run(&mut s, "sketch.slot.overall", json!({"p0": [130, 0], "p1": [140, 0], "width": 4}));
    run(&mut s, "sketch.point", json!({"point": [150, 0]}));
    let r = run(&mut s, "sketch.line", json!({"points": [[0, 20], [10, 21], [20, 30]], "ids": ["m1", "m2"]}));
    assert_eq!(r["curves"], json!(["m1", "m2"]));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "m1"}));
    run(&mut s, "sketch.constraint.perpendicular", json!({"a": "m1", "b": "m2"}));
    let _ = s.execute("sketch.dimension", &json!({"entities": ["m1", "m2"], "type": "angle", "value": "90 deg"}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(si["status"], "solved", "{}", si["failing"]);
    // Over-constraining is rejected and leaves the sketch unchanged.
    let before = s.doc.clone();
    assert!(s.execute("sketch.constraint.parallel", &json!({"a": "m1", "b": "m2"})).is_err());
    assert_eq!(*s.doc, *before);
    // Profiles: rectangles, circles, closed arcs/polygons/slots.
    let n = si["profiles"].as_array().unwrap().len();
    assert!(n >= 8, "{n} profiles");
    run(&mut s, "sketch.construction", json!({"curves": ["m1"]}));
    run(&mut s, "sketch.delete", json!({"entities": ["m2"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "m1"}));
    run(&mut s, "sketch.move_point", json!({"point": "m1.end", "to": [15, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(s.execute("sketch.line", &json!({"points": [[0, 0], [1, 1]]})).is_err(), "needs an active sketch");
}

/// The recipe format of the 01-box reference drives the same commands.
#[test]
fn script_runs_commands() {
    let mut s = Session::default();
    let script = json!({"commands": [
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.line", "params": {"points": [[0, 0], [40, 0], [40, 30], [0, 30]], "closed": true, "ids": ["l1", "l2", "l3", "l4"]}},
        {"command": "solid.extrude", "params": {"distance": 20, "profiles": [{"loops": [{"outer": true, "curves": ["l1", "l2", "l3", "l4"]}]}], "body_name": "Box"}},
    ]});
    let out = s.run_script(&script).unwrap();
    assert_eq!(out.len(), 3);
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["name"], "Box");
    assert_eq!((m["total"]["faces"].as_u64(), m["total"]["edges"].as_u64(), m["total"]["vertices"].as_u64()), (Some(6), Some(12), Some(8)));
    assert!(s.run_script(&json!([{"command": "Nope"}])).is_err());
}

/// A step's `params` that is text or a list is refused at its step, not run as no parameters.
#[test]
fn a_script_step_whose_params_are_not_an_object_is_refused_unrun() {
    for params in [json!("{\"plane\": \"XZ\"}"), json!([{"plane": "XZ"}]), json!(5), json!(true)] {
        let mut s = Session::default();
        let script = json!([{"command": "sketch.create", "params": {"plane": "XY"}}, {"command": "component.create", "params": params}]);
        let e = s.run_script(&script).unwrap_err().to_string();
        assert!(e.contains("step 2 (component.create): `params` must be an object"), "{params}: {e}");
        assert!(s.doc.components.is_empty(), "{params}: the step ran");
    }
    let mut s = Session::default();
    s.run_script(&json!([{"command": "sketch.create", "params": null}])).unwrap();
    // A timed run lists the refused step too, as it lists any failing step.
    let run = s.run_script_kept(&json!([{"command": "component.create", "params": "{}"}]), Some(false), &mut |_, _| {}).unwrap();
    assert_eq!(run.failure.map(|f| f.index), Some(0));
    assert_eq!(run.timings.unwrap()["timings"][0]["command"], "component.create");
}

/// Keys no command's contract allows, which [`hostile_params_never_panic`] gives every command
/// with a contract alongside its own keys.
const UNKNOWN_KEYS: [&str; 2] = ["", "not_a_key_of_any_command"];

/// A copy of `s` as it stands: its design and model (sharing their bodies, as undo does), its
/// undo and redo, its open sketch and the design it was entered from, and its log.
fn copy_with_history(s: &Session) -> Session {
    Session { undo: s.undo.clone(), redo: s.redo.clone(), sketch_entry: s.sketch_entry.clone(), log: s.log.clone(), ..s.scratch() }
}

/// The hostile-parameter test's copy starts where a session built afresh stands: cancelling its
/// sketch and undoing step for step give the same designs, and the copied session is untouched.
#[test]
fn a_copy_with_history_undoes_like_the_session_it_copies() {
    let start = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(s, "sketch.create", json!({"plane": "XY"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
    };
    let mut fresh = Session::default();
    start(&mut fresh);
    let mut original = Session::default();
    start(&mut original);
    let before = original.doc.clone();
    let mut copy = copy_with_history(&original);
    for (command, params) in [("sketch.cancel", json!({})), ("edit.undo", json!({})), ("edit.undo", json!({})), ("edit.redo", json!({}))] {
        run(&mut fresh, command, params.clone());
        run(&mut copy, command, params);
        assert_eq!(*fresh.doc, *copy.doc, "{command}");
        assert_eq!(fresh.active_sketch, copy.active_sketch, "{command}");
    }
    assert!(std::sync::Arc::ptr_eq(&original.doc, &before) && original.active_sketch.is_some(), "the copied session is untouched");
}

/// Every command, every parameter name it takes, every hostile value: no panic escapes and no
/// command panics internally. A command with a contract gets the keys its contract allows and a
/// few it doesn't ([`UNKNOWN_KEYS`]); one without gets every key in the list below. A key a
/// contract doesn't allow reaches the handler as any unknown key does, so trying each of the
/// others' keys on it (about 170, nearly all unknown to it) checked the same thing 170 times.
#[test]
fn hostile_params_never_panic() {
    let started = std::time::SystemTime::now();
    // `file.slicers` gets every hostile value like every command, but lists made-up slicers (none)
    // instead of searching this machine's programs on each of its ~5,600 calls: a third of a second
    // a call on Windows, half an hour in all. The tests that make slicers up take turns, and
    // `MadeUp` puts the real search back.
    let _turn = mesh_convert::CHOSEN_PROGRAMS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _reset = mesh_convert::MadeUp;
    *crate::slicers::TEST_DETECTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Vec::new());
    // The keys of a command without a contract: its parameter text doesn't say exactly which it reads.
    let keys = [
        "a",
        "add",
        "anchor",
        "angle",
        "apex",
        "ascii",
        "at",
        "axis",
        "b",
        "base",
        "bodies",
        "body",
        "body_name",
        "bore_face",
        "center",
        "chain",
        "clip",
        "closed",
        "comment",
        "configuration",
        "construction",
        "continuity",
        "copy",
        "corner",
        "count",
        "count2",
        "crown",
        "curve",
        "curves",
        "damping",
        "datum",
        "definition",
        "delete",
        "density",
        "depth",
        "detail",
        "diameter",
        "dir",
        "direction",
        "distance",
        "distance2",
        "distance3",
        "dot_grid",
        "drills",
        "drills_text",
        "driven",
        "edges",
        "effort",
        "end",
        "entities",
        "entity",
        "entry",
        "expression",
        "extend",
        "face",
        "faces",
        "factor",
        "favorite",
        "favorites",
        "feature",
        "features",
        "filter",
        "first_end",
        "fixed",
        "format",
        "frame",
        "friction",
        "from",
        "gap",
        "group",
        "head",
        "head_gap",
        "height",
        "hide_bodies",
        "id",
        "ids",
        "infer",
        "items",
        "keep",
        "keep_tools",
        "keep_with",
        "kind",
        "length",
        "library",
        "line",
        "line_group",
        "lines",
        "link",
        "major",
        "make",
        "margin",
        "master_spline",
        "measure",
        "members",
        "mid",
        "minor",
        "minor_radius",
        "mode",
        "module",
        "name",
        "names",
        "near",
        "new_name",
        "next_pair",
        "offset",
        "operation",
        "orientation",
        "origin",
        "outline",
        "outline_text",
        "p0",
        "p1",
        "p2",
        "pairs",
        "parallel_to",
        "path",
        "place",
        "plane",
        "point",
        "points",
        "position",
        "position_mm",
        "prefix",
        "preset",
        "pressure_angle",
        "profile",
        "profiles",
        "project_edges",
        "provenance",
        "radius",
        "read_only",
        "reference_hides_model",
        "reference_shown_percent",
        "reference_style",
        "references",
        "refs",
        "remove",
        "reverse",
        "revision",
        "rho",
        "scale",
        "seam",
        "second_end",
        "set",
        "shaft_face",
        "shape",
        "sheet",
        "show",
        "shows",
        "side",
        "sides",
        "size",
        "sketch",
        "spacing",
        "spacing2",
        "start",
        "start_offset",
        "stitch",
        "suppressed",
        "tangent_edges",
        "target",
        "targets",
        "teeth",
        "terminator",
        "text",
        "thickness",
        "through",
        "through_all",
        "tip_corner",
        "to",
        "tolerance",
        "tolerance_mm",
        "tools",
        "top_diameter",
        "top_radius",
        "translate",
        "turn",
        "twist",
        "type",
        "u",
        "unit",
        "v",
        "value",
        "velocity",
        "vertices",
        "view",
        "visual_style",
        "web",
        "width",
        "with",
    ];
    // Commands are independent; worker threads take them one at a time (their costs vary a lot).
    let commands: Vec<(&str, Vec<String>)> = command_specs()
        .iter()
        .filter(|spec| {
            !matches!(
                spec.id,
                "doc.open"
                    | "file.save"
                    | "file.save_as"
                    | "file.export"
                    | "file.save_mesh"
                    | "file.export_face_dxf"
                    | "sketch.export_dxf"
                    | "sketch.export_svg"
            )
        }) // file system side effects are covered by their own tests
        .map(|spec| {
            let keys: Vec<String> = match spec.contract {
                Some(contract) => contract.allowed_keys().iter().cloned().chain(UNKNOWN_KEYS.iter().map(|k| k.to_string())).collect(),
                None => keys.iter().map(|k| k.to_string()).collect(),
            };
            (spec.id, keys)
        })
        .collect();
    assert!(commands.iter().any(|(id, _)| *id == "inspect.classify_points"), "exact point inspection must receive every hostile value");
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let internal: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    // `file.gpg_keys` must not run this computer's GnuPG on the user's keys for every
                    // hostile value: GnuPG can leave a background process holding the test's output
                    // open (#25939). The switch holds for this thread only.
                    crate::gpg::tests_without_gpg::set(true);
                    let mut internal = Vec::new();
                    while let Some((id, own_keys)) = commands.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        let id = *id;
                        // A model with a sketch, a body and an active sketch, so most commands get far.
                        // Built once per command and copied for each call: SMLib serialises every
                        // call behind one lock, so building the box for each of the ~3000 calls
                        // ran one after another on every thread (over half an hour in CI).
                        let mut start = Session::default();
                        // Hostile plugin ids must never name packages in the user's real install folder.
                        start.plugin_state.plugins_dir = Some(solidcraft_io::vfs::temp_dir().join(format!(
                            "solidcraft-hostile-plugins-{}-{}",
                            std::process::id(),
                            id.replace('.', "-")
                        )));
                        let _ = start.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10}));
                        let _ = start.execute("sketch.create", &json!({"plane": "XY"}));
                        let _ = start.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [5, 5]}));
                        for v in hostile_values() {
                            for k in own_keys {
                                let k = k.as_str();
                                if k == "path"
                                    && (id.starts_with("parameters.")
                                        || id == "timeline.export_script"
                                        || matches!(
                                            id,
                                            "file.export_3mf"
                                                | "file.package"
                                                | "file.export_mjcf"
                                                | "file.export_obj"
                                                | "file.export_sdf"
                                                | "file.export_step"
                                                | "file.export_stl"
                                                | "file.export_urdf"
                                                | "file.export_urdf_options"
                                        ))
                                    || (id == "diagnostics.profile" && k == "trace")
                                {
                                    continue; // parameter, script, export, package and trace files: covered by their own tests (no stray files)
                                }
                                if k == "trace" && id == "diagnostics.profile" {
                                    continue; // the profile's trace file: covered by its own test (no stray files)
                                }
                                let mut s = copy_with_history(&start);
                                let p = json!({ k: v.clone() });
                                if let Err(EngineError::Internal(id, msg)) = s.execute(id, &p) {
                                    internal.push(format!("{id} {p}: {msg}"));
                                }
                            }
                            // Whole-value hostility too, once per value: it names no key.
                            let mut s = copy_with_history(&start);
                            if let Err(EngineError::Internal(id, msg)) = s.execute(id, &v) {
                                internal.push(format!("{id} {v}: {msg}"));
                            }
                        }
                    }
                    internal
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });
    assert!(internal.is_empty(), "commands panicked:\n{}", internal.join("\n"));
    // No hostile value became a file in the folder the test runs in: a command that writes where
    // it's told is skipped above and writes into a temporary folder in its own test. The margin
    // allows for file times rounded down; files left by older runs are older still.
    let since = started.checked_sub(std::time::Duration::from_secs(2)).unwrap_or(started);
    let values = hostile_values();
    let stray: Vec<&str> =
        values.iter().filter_map(Value::as_str).filter(|name| std::fs::metadata(name).and_then(|m| m.modified()).is_ok_and(|t| t >= since)).collect();
    for name in &stray {
        let _ = std::fs::remove_file(name);
    }
    assert!(stray.is_empty(), "a command wrote hostile values as files in {:?}: {stray:?}", std::env::current_dir());
}

/// #6651: a list parameter of the wrong type is refused, not read as an empty list. An empty
/// list means "every body" to most commands, so a number, an object or a list with a number in
/// it was read as no list at all: a cut meant for one body cut every body it touched, and the
/// command reported success.
///
/// `null` is not in this list: the schema contract declares these parameters optional and
/// reads `null` as absent, so it keeps the meaning it always had (no list given).
#[test]
fn a_list_parameter_of_the_wrong_type_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [60, 0, 0], "length": 10, "width": 10, "height": 20, "body_name": "Block"}));
    let before = volume(&mut s);
    // A tool crossing both bodies, meant for the Block only.
    for targets in [json!(7), json!(true), json!({"body": "Block"}), json!(["Block", 42])] {
        let params =
            json!({"corner": [35, 2, -1], "length": 30, "width": 3, "height": 30, "operation": "cut", "body_name": "Slot", "targets": targets});
        let err = s.execute("solid.box", &params).expect_err("a list parameter of the wrong type is refused");
        let EngineError::BadParams { cmd, msg } = &err else {
            panic!("{params}: {err}");
        };
        assert_eq!(cmd, "solid.box", "{params}: {err}");
        assert!(msg.contains("targets"), "{params}: {err}");
        assert_eq!(volume(&mut s), before, "{params}: the design changed");
    }
}

#[test]
fn registry_is_consistent() {
    let specs = command_specs();
    let mut ids: Vec<&str> = specs.iter().map(|c| c.id).collect();
    ids.sort();
    let n = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), n, "duplicate command ids");
    assert_eq!(find_command("Solid.Extrude").map(|c| c.id), Some("solid.extrude"), "case-insensitive lookup");
    let s = Session::default();
    assert!(!find_command("sketch.line").unwrap().info(&s).enabled);
}

/// One reading of a command id for everything that decides on it: any
/// case and surrounding whitespace name the registered command; an id with any character that
/// is not printable ASCII (a look-alike letter, a zero-width or non-breaking space inside) names
/// none, so the engine never runs a command a gate took for something else. No two registered
/// ids differ only in case, so a case variant names exactly one.
#[test]
fn command_ids_resolve_one_way() {
    for (given, id) in [
        ("FILE.SAVE", "file.save"),
        (" file.open_in_easyprint ", "file.open_in_easyprint"),
        ("\tDiagnostics.Crash_Reports\n", "diagnostics.crash_reports"),
        ("\u{a0}DOC.OPEN\u{3000}", "doc.open"),
    ] {
        assert_eq!(find_command(given).map(|c| c.id), Some(id), "{given:?}");
    }
    for alike in ["fil\u{0435}.save", "file\u{ff0e}save", "\u{200b}file.save", "file.\u{200d}save", "FILE.SAVE\u{200b}", "\u{ff46}ile.save", "", "  "]
    {
        assert!(find_command(alike).is_none(), "{alike:?}");
        assert!(matches!(Session::default().execute(alike, &json!({})), Err(EngineError::UnknownCommand(_))), "{alike:?}");
    }
    let mut lower: Vec<String> = command_specs().iter().map(|c| c.id.to_ascii_lowercase()).collect();
    let n = lower.len();
    lower.sort();
    lower.dedup();
    assert_eq!(lower.len(), n, "two command ids differ only in case");
    assert!(command_specs().iter().all(|c| normalize_command_id(c.id) == Some(c.id)), "a registered id that does not read as itself");
}

/// Only SolidCraft's own dotted ids name commands; other ids are unknown commands.
#[test]
fn only_own_ids_name_commands() {
    for old in ["Extrude", "SketchCreate", "FusionFilletEdgesCommand"] {
        assert!(find_command(old).is_none(), "{old}");
        let mut s = Session::default();
        let err = s.execute(old, &solidcraft_derive::json!({})).unwrap_err();
        assert!(matches!(err, crate::EngineError::UnknownCommand(_)), "{old}: {err}");
    }
}

/// An unknown command's error names the ids it was probably meant to be: a typo's, or the
/// commands that end in the same word, the nearest first.
#[test]
fn unknown_commands_suggest_the_closest_ids() {
    let mut s = Session::default();
    let mut msg = |id: &str| s.execute(id, &solidcraft_derive::json!({})).unwrap_err().to_string();
    assert_eq!(msg("file.open"), "unknown command `file.open` (did you mean `doc.open`, `panel.open` or `drawing.open`?)");
    assert!(msg("solid.extrud").starts_with("unknown command `solid.extrud` (did you mean `solid.extrude`"), "{}", msg("solid.extrud"));
    assert!(msg("tab.window.clsoe").starts_with("unknown command `tab.window.clsoe` (did you mean `tab.window.close`"));
    assert!(msg("Extrude").contains("`solid.extrude`"), "{}", msg("Extrude"));
    assert_eq!(msg("FusionFilletEdgesCommand"), "unknown command `FusionFilletEdgesCommand`");
    let long = "x".repeat(10_000);
    assert_eq!(msg(&long), format!("unknown command `{long}`"));
    // #31963: an id that is the start of real ids names them, the shortest first.
    assert_eq!(
        msg("sketch.rectangle"),
        "unknown command `sketch.rectangle` (did you mean `sketch.rectangle.center`, `sketch.rectangle.rounded` or `sketch.rectangle.two_point`?)"
    );
    assert!(
        msg("sketch.rectangle.rouded").starts_with("unknown command `sketch.rectangle.rouded` (did you mean `sketch.rectangle.rounded`"),
        "a typo keeps its nearest id first"
    );
    // #31963: an MCP tool that is no command says so, with the commands a script uses in its place.
    assert_eq!(
        msg("body_topology"),
        "unknown command `body_topology` (`body_topology` is an MCP tool, not a command: use `model.edges` {body} and `model.faces` {body})"
    );
    assert_eq!(msg("screenshot"), "unknown command `screenshot` (`screenshot` is an MCP tool, not a command)");
    assert!(msg("set_parameter").contains("`parameters.change`"), "a tool that is one command still names it");
}

/// #31963: a command that takes an occurrence, given a body's name, says it is a body and how it
/// becomes an occurrence; a name that is nothing keeps the plain refusal.
#[test]
fn an_occurrence_given_a_bodys_name_says_it_is_a_body() {
    let mut s = Session::default();
    s.execute("solid.box", &solidcraft_derive::json!({"length": 36, "width": 18, "height": 2, "body_name": "Board"})).unwrap();
    let mut refused = |occurrence: &str| {
        let p = solidcraft_derive::json!({"occurrence": occurrence, "direction": [0, 0, -1], "from": 0, "to": 25, "step": 1});
        s.execute("inspect.sweep_clearance", &p).unwrap_err().to_string()
    };
    let error = refused("Board");
    assert!(
        error.contains("no occurrence `Board`: `Board` is a body; put it in a component (component.create, then component.move_bodies)"),
        "{error}"
    );
    let error = refused("Nothing");
    assert!(error.ends_with("no occurrence `Nothing`"), "{error}");
}

/// Common verbs recover the command in the same namespace, and the design file's namespaces
/// (`doc`, `document`, `file`) the same verb in a sibling one, without executing an alias.
#[test]
fn unknown_commands_suggest_equivalent_verbs_in_the_same_namespace() {
    for (id, candidate) in [
        ("note.create", "notes.add"),
        ("render.lights.create", "render.cameras.add"),
        ("create", "add"),
        (".create", ".add"),
        ("doc.", "file."),
        ("doc.save", "file.open"),
        ("doc.save", "view.save"),
    ] {
        assert!(!crate::cmd::command_verb_alternative(id, candidate), "{id}: {candidate}");
    }
    let mut s = Session::default();
    for (id, wanted) in [
        ("note.create", "note.add"),
        ("NOTE.CREATE", "note.add"),
        ("note.new", "note.add"),
        ("note.remove", "note.delete"),
        ("parameters.create", "parameters.add"),
        ("render.lights.create", "render.lights.add"),
        ("render.lights.delete", "render.lights.remove"),
        // The design file's namespaces: the same verb in a sibling namespace comes first.
        ("doc.save", "file.save"),
        ("document.save", "file.save"),
        ("doc.export", "file.export"),
        ("file.open", "doc.open"),
        ("file.close", "document.close"),
    ] {
        let error = s.execute(id, &json!({})).unwrap_err();
        assert!(matches!(error, crate::EngineError::UnknownCommand(_)), "{id}: {error}");
        let message = error.to_string();
        assert!(message.starts_with(&format!("unknown command `{id}` (did you mean `{wanted}`")), "{message}");
    }
}

#[test]
fn sample_design_builds() {
    let mut s = Session::default();
    s.run_script(&crate::sample::script()).unwrap();
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let plate = 80.0 * 50.0 * 8.0 - 4.0 * (36.0 - PI * 9.0) * 8.0 - 2.0 * PI * 16.0 * 8.0;
    let boss = PI * 144.0 * 14.0;
    let bore = PI * 36.0 * 22.0;
    let v = m["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(v, plate + boss - bore) < 1e-3, "{v} vs {}", plate + boss - bore);
}

fn silhouette_box(s: &mut Session, name: &str, x0: f64, x1: f64, z: f64) {
    let sketch = format!("{name}Sketch");
    run(s, "sketch.create", json!({"plane": "XY", "name": sketch}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [x0, 0], "p1": [x1, 10]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": sketch, "distance": z, "operation": "new_body", "body_name": name}));
}

fn silhouette_pixels(v: &Value) -> usize {
    v["mask"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row.as_array().unwrap().iter().map(|span| (span[1].as_u64().unwrap() - span[0].as_u64().unwrap()) as usize).sum::<usize>())
        .sum()
}

#[test]
fn silhouette_box_standard_views_and_full_mask() {
    let mut s = Session::default();
    silhouette_box(&mut s, "Box", 0.0, 20.0, 30.0);
    let front = run(&mut s, "inspect.silhouette", json!({"rows": 60}));
    assert_eq!(front["box_mm"], json!([[0.0, 0.0], [20.0, 30.0]]));
    assert_eq!(front["mm_per_px"], 0.5);
    assert_eq!((front["width"].as_u64(), front["height"].as_u64()), (Some(40), Some(60)));
    assert_eq!(silhouette_pixels(&front), 2400);
    assert_eq!(front["bodies"], 1);
    let right = run(&mut s, "inspect.silhouette", json!({"view": "right", "rows": 60}));
    assert_eq!(right["box_mm"], json!([[0.0, 0.0], [10.0, 30.0]]));
    assert_eq!((right["width"].as_u64(), right["height"].as_u64()), (Some(20), Some(60)));
    let top = run(&mut s, "inspect.silhouette", json!({"view": "top", "rows": 60}));
    assert_eq!(top["box_mm"], json!([[0.0, 0.0], [20.0, 10.0]]));
    assert_eq!((top["width"].as_u64(), top["height"].as_u64()), (Some(120), Some(60)));
}

#[test]
fn silhouette_front_and_back_mirror_tall_body() {
    let mut s = Session::default();
    silhouette_box(&mut s, "Tall", 0.0, 10.0, 30.0);
    silhouette_box(&mut s, "Short", 30.0, 40.0, 10.0);
    let front = run(&mut s, "inspect.silhouette", json!({"view": "front", "rows": 60}));
    let back = run(&mut s, "inspect.silhouette", json!({"view": "back", "rows": 60}));
    assert_eq!(front["mask"][0], json!([[0, 20]]));
    assert_eq!(back["mask"][0], json!([[60, 80]]));
    assert_eq!(front["right"], json!([1.0, 0.0, 0.0]));
    assert_eq!(back["right"], json!([-1.0, 0.0, 0.0]));
}

#[test]
fn silhouette_visibility_selection_and_bad_input() {
    let mut s = Session::default();
    silhouette_box(&mut s, "Shown", 0.0, 20.0, 30.0);
    silhouette_box(&mut s, "Hidden", 40.0, 50.0, 10.0);
    run(&mut s, "browser.visibility", json!({"items": ["Hidden"], "visible": false}));
    assert_eq!(run(&mut s, "inspect.silhouette", json!({}))["bodies"], 1);
    let named = run(&mut s, "inspect.silhouette", json!({"bodies": ["Hidden"]}));
    assert_eq!(named["bodies"], 1);
    assert_eq!(named["box_mm"], json!([[40.0, 0.0], [50.0, 10.0]]));
    assert!(s.execute("inspect.silhouette", &json!({"bodies": ["Unknown"]})).unwrap_err().to_string().contains("Unknown"));
    assert!(s.execute("inspect.silhouette", &json!({"view": "front", "camera": {}})).is_err());
    assert!(s.execute("inspect.silhouette", &json!({"camera": {"target": [0,0,0], "yaw": 0, "pitch": 0, "distance": 0}})).is_err());
}

#[test]
fn silhouette_perspective_scales_the_near_face_and_refuses_bodies_behind_the_eye() {
    let mut s = Session::default();
    silhouette_box(&mut s, "Box", 0.0, 20.0, 30.0);
    // Looking along +Y at the box's centre from 100 mm: the near face (Y 0) is 95 mm from the
    // eye, so it is drawn 100/95 times its size on the plane through the target.
    let camera = json!({"target": [10, 5, 15], "yaw": 0, "pitch": 0, "distance": 100, "fov": 0.6});
    let perspective = run(&mut s, "inspect.silhouette", json!({"camera": camera, "rows": 60}));
    assert_eq!(perspective["projection"], "perspective");
    assert_eq!(perspective["box_mm"], json!([[-0.5263, -0.7895], [20.5263, 30.7895]]));
    let flat = json!({"target": [10, 5, 15], "yaw": 0, "pitch": 0, "distance": 100});
    let parallel = run(&mut s, "inspect.silhouette", json!({"camera": flat, "rows": 60}));
    assert_eq!(parallel["projection"], "parallel");
    assert_eq!(parallel["box_mm"], json!([[0.0, 0.0], [20.0, 30.0]]));
    let inside = json!({"target": [10, 5, 15], "yaw": 0, "pitch": 0, "distance": 1, "fov": 0.6});
    assert!(s.execute("inspect.silhouette", &json!({"camera": inside})).unwrap_err().to_string().contains("behind the camera"));
    // Between two bodies, looking -X from X 28: Short (X 30..40) is behind the eye.
    silhouette_box(&mut s, "Short", 30.0, 40.0, 10.0);
    let between = json!({"target": [25, 5, 15], "yaw": -std::f64::consts::FRAC_PI_2, "pitch": 0, "distance": 3, "fov": 0.6});
    assert!(s.execute("inspect.silhouette", &json!({"camera": between})).unwrap_err().to_string().contains("behind the camera"));
    assert_eq!(run(&mut s, "inspect.silhouette", json!({"camera": between, "bodies": ["Box"]}))["bodies"], 1);
}

#[test]
fn silhouette_is_an_agent_command_not_a_toolbar_button() {
    let specs = command_specs();
    let spec = specs.iter().find(|c| c.id == "inspect.silhouette").unwrap();
    assert!(spec.tab.is_empty(), "{} › {}", spec.tab, spec.panel);
    assert!(!spec.undoable);
}

#[test]
fn silhouette_stops_when_cancelled() {
    let mut s = Session::default();
    silhouette_box(&mut s, "Box", 0.0, 20.0, 30.0);
    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    let err = stop.within(|| s.execute("inspect.silhouette", &json!({"rows": 60}))).unwrap_err();
    assert!(matches!(err, crate::EngineError::Cancelled(_)), "{err:?}");
}

#[test]
fn sample_edges_chain_and_faces() {
    let mut s = Session::default();
    s.run_script(&crate::sample::script()).unwrap();
    let st = s.model.state();
    let m = st.bodies[0].mesh();
    let e = (0..m.edges.len()).find(|i| m.edges[*i].iter().all(|p| (p.z - 8.0).abs() < 1e-6 && p.y.abs() < 1e-6)).expect("front top edge");
    let chain = m.tangent_chain(e, 2f64.to_radians());
    // The plate's top outline: 4 lines and 4 corner arcs (a boolean may leave an edge twice,
    // once per face; count distinct ones).
    let mut mids: Vec<cad_values::Vec3> = Vec::new();
    for i in &chain {
        let p = &m.edges[*i];
        let mid = p[p.len() / 2];
        assert!(p.iter().all(|q| (q.z - 8.0).abs() < 1e-6), "{p:?}");
        if !mids.iter().any(|q| q.dist(mid) < 1e-6) {
            mids.push(mid);
        }
    }
    assert_eq!(mids.len(), 8, "{chain:?}");
    // Every edge bounds a face, and the top face has the outline and the hole rims.
    assert!(m.edge_faces.iter().all(|f| !f.is_empty()));
}

/// timeline.inspect returns a feature's definition in the shape timeline.edit's `set` takes, so
/// an agent can read the field names instead of guessing them.
#[test]
fn timeline_inspect_shows_what_timeline_edit_changes() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Slab"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 2, "name": "Round"}));
    let i = run(&mut s, "timeline.inspect", json!({"feature": "Slab"}));
    assert_eq!(i["type"], "extrude", "{i}");
    assert_eq!(i["type_name"], "ExtrudeFeature", "{i}");
    assert_eq!(i["definition"]["extent"]["distance"], "10", "{i}");
    assert_eq!(i["definition"]["operation"], "new_body", "{i}");
    assert!(i["definition"].get("type").is_none() && i["definition"].get("param_names").is_none(), "{i}");
    assert_eq!(i["inputs"][0]["label"], "Distance", "{i}");
    assert_eq!(i["inputs"][0]["unit"], "mm", "{i}");
    let d = i["inputs"][0]["param"].as_str().unwrap().to_string();
    // The definition's field names are what timeline.edit takes.
    run(&mut s, "timeline.edit", json!({"feature": "Slab", "set": {"extent": {"distance": "12"}}}));
    let i = run(&mut s, "timeline.inspect", json!({"feature": i["id"]}));
    assert_eq!(i["definition"]["extent"]["distance"], "12", "{i}");
    assert_eq!(i["inputs"][0]["param"], d.as_str(), "{i}");
    let f = run(&mut s, "timeline.inspect", json!({"feature": "Round"}));
    assert_eq!(f["definition"]["radius"], "2", "{f}");
    run(&mut s, "timeline.edit", json!({"feature": "Round", "set": {"radius": "3"}}));
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Round"}))["definition"]["radius"], "3");
    // A sketch leaves its geometry out (sketch.inspect has it) and says so.
    let k = run(&mut s, "timeline.inspect", json!({"feature": "Base"}));
    assert!(k["definition"].get("sketch").is_none() && k["definition"].get("plane").is_some(), "{k}");
    assert_eq!(k["omitted"][0]["field"], "sketch", "{k}");
    // Read-only: no undo step; bad input is refused.
    let undo = s.undo.len();
    run(&mut s, "timeline.inspect", json!({"feature": "Slab"}));
    assert_eq!(s.undo.len(), undo);
    for bad in [json!({}), json!({"feature": "Nope"}), json!({"feature": [1]}), json!({"feature": 1e300}), json!({"feature": null})] {
        assert!(s.execute("timeline.inspect", &bad).is_err(), "{bad}");
    }
}

#[test]
fn timeline_edits_reresolve_references() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Base"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 3, "name": "Round"}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 6, "name": "Bore"}));
    let fillet = |l: f64| (9.0 - 9.0 * PI / 4.0) * l;
    let expect = |l: f64, h: f64| l * 30.0 * h - fillet(l) - PI * 9.0 * h;
    assert!(rel(volume(&mut s), expect(40.0, 20.0)) < 1e-3);
    // Taller box: the fillet's edge point is now 5 mm below the edge; the edge is found by its
    // name (no warning) and the hole moves up with the top face.
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "25"}}));
    assert!(rel(volume(&mut s), expect(40.0, 25.0)) < 1e-3, "{}", volume(&mut s));
    let round = s.doc.find_feature("Round").map(|f| f.id).unwrap();
    assert_eq!(s.model.result(round).and_then(|r| r.warning.clone()), None);
    // Longer box: the point still lies on the (longer) edge.
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"length": "60"}}));
    assert!(rel(volume(&mut s), expect(60.0, 25.0)) < 1e-3, "{}", volume(&mut s));
    // Reorder: the fillet can't go before the box; the hole can go before the fillet.
    let e = s.execute("timeline.reorder", &json!({"feature": "Round", "position": 0})).unwrap_err().to_string();
    assert!(e.contains("breaks"), "{e}");
    run(&mut s, "timeline.reorder", json!({"feature": "Bore", "position": 1}));
    let names: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Base", "Bore", "Round"]);
    assert!(rel(volume(&mut s), expect(60.0, 25.0)) < 1e-3);
    // Redefine the fillet in place with a new radius; it keeps its name and position.
    run(&mut s, "timeline.redefine", json!({"feature": "Round", "command": "solid.fillet", "params": {"edges": [[30, 0, 25]], "radius": 4}}));
    let f4 = (16.0 - 16.0 * PI / 4.0) * 60.0;
    assert!(rel(volume(&mut s), 60.0 * 30.0 * 25.0 - f4 - PI * 9.0 * 25.0) < 1e-3);
    assert_eq!(s.doc.features.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Base", "Bore", "Round"]);
    // Dependents and roll back.
    let d = run(&mut s, "timeline.dependents", json!({"feature": "Base"}));
    assert_eq!(d["would_fail"].as_array().map(|a| a.len()), Some(2), "{d}");
    run(&mut s, "timeline.roll_to", json!({"feature": "Base"}));
    assert!(rel(volume(&mut s), 60.0 * 30.0 * 25.0) < 1e-6);
    run(&mut s, "timeline.roll_to", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), 60.0 * 30.0 * 25.0 - f4 - PI * 9.0 * 25.0) < 1e-3);
}

/// A 40 × 30 × 20 box exported to a STEP file in a fresh temp directory.
fn step_box_file(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let p = dir.join("Block.step");
    run(&mut s, "file.export", json!({"path": p.to_string_lossy()}));
    p
}

/// #15111: a STEP file just opened is a design never saved, yet closing it loses nothing the file
/// doesn't hold: `unchanged_import` says so until the design changes, a body is hidden or it is
/// saved as a design. A design file opened is never one.
#[test]
fn an_opened_step_file_is_an_unchanged_import_until_it_changes() {
    let p = step_box_file("unchanged");
    let open = || {
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": p.to_string_lossy()}));
        s
    };
    let mut s = open();
    assert!(s.is_dirty() && s.unchanged_import());
    run(&mut s, "inspect.measure", json!({}));
    assert!(s.unchanged_import(), "measuring changes nothing");
    let body = s.model.state().bodies[0].name.clone();
    run(&mut s, "browser.visibility", json!({"items": [body], "visible": false}));
    assert!(!s.unchanged_import(), "a hidden body is a change to save");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.unchanged_import(), "undone, the design is the file again");
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0]}));
    assert!(!s.unchanged_import(), "a new feature is a change");

    let mut s = open();
    let saved = p.with_extension("sc");
    run(&mut s, "file.save_as", json!({"path": saved.to_string_lossy()}));
    assert!(!s.is_dirty() && !s.unchanged_import(), "saved, it is a design like any other");
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": saved.to_string_lossy()}));
    assert!(!again.unchanged_import(), "a design file is not an import");
    let _ = std::fs::remove_dir_all(p.parent().unwrap());
}

/// File → Open of a STEP file gives an Import base feature, and features work on its faces.
#[test]
fn step_open_then_model_on_it() {
    let p = step_box_file("open");
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": p.to_string_lossy()}));
    assert_eq!(r["features"], 1, "{r}");
    assert_eq!(s.doc.name, "Block");
    assert_eq!(s.doc.features[0].kind.type_name(), "BaseFeature");
    assert!(matches!(&s.doc.features[0].kind, doc::FeatureKind::Import { file, .. } if file == "Block.step"));
    assert!(s.is_dirty() && s.path.is_none() && s.undo.is_empty());
    assert!(rel(volume(&mut s), 24000.0) < 1e-6);
    let corner = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"]["min"].clone();
    let (x0, y0, z0) = (corner[0].as_f64().unwrap(), corner[1].as_f64().unwrap(), corner[2].as_f64().unwrap());
    let at = |x: f64, y: f64, z: f64| json!([x0 + x, y0 + y, z0 + z]);

    // Fillet a vertical edge, drill a through hole, cut a pocket sketched on the top face.
    run(&mut s, "solid.fillet", json!({"edges": [at(0.0, 0.0, 10.0)], "radius": 3}));
    let mut want = 24000.0 - (9.0 - PI * 9.0 / 4.0) * 20.0;
    assert!(rel(volume(&mut s), want) < 2e-4);
    run(&mut s, "solid.hole", json!({"position": at(28.0, 15.0, 20.0), "diameter": 6}));
    want -= PI * 9.0 * 20.0;
    assert!(rel(volume(&mut s), want) < 5e-4, "{} vs {want}", volume(&mut s));
    // The top face is modified by the fillet and hole but keeps its imported identity
    // (FaceSource::Imported carried through booleans, #25067), so the sketch attaches by its
    // imported certificate.
    let top = run(&mut s, "sketch.create", json!({"plane": {"face": at(10.0, 15.0, 20.0)}}))["sketch"].as_u64().unwrap();
    let attachment = s.placed_document().sketch_face_attachment(top, &s.model);
    assert!(
        matches!(
            attachment,
            doc::FaceAttachmentStatus::Healthy {
                target: doc::config::ConfigFaceTarget { certificate: Some(doc::config::FaceCertificate::Imported { .. }), .. },
                ..
            }
        ),
        "expected Imported certificate on modified imported top face, got {attachment:?}"
    );
    let c = [x0 + 10.0, y0 + 15.0];
    // Sketch coordinates on the face are relative to the model origin projected onto it.
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [c[0] - 4.0, c[1] - 4.0], "p1": [c[0] + 4.0, c[1] + 4.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": -5, "operation": "cut"}));
    want -= 64.0 * 5.0;
    assert!(rel(volume(&mut s), want) < 5e-4, "{} vs {want}", volume(&mut s));
    assert_eq!(s.model.results.iter().filter(|r| r.error.is_some()).count(), 0);

    // The design saves and reopens without the STEP file.
    let before = volume(&mut s);
    let design = p.with_extension("solidcraft");
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
    std::fs::remove_file(&p).unwrap();
    let mut s2 = Session::default();
    run(&mut s2, "doc.open", json!({"path": design.to_string_lossy()}));
    assert!(rel(volume(&mut s2), before) < 1e-6);
}

/// A join onto an imported body of thousands of planar faces (a converted mesh, say): each face of
/// the result was compared with every planar face of the inputs whose source is unknown, and the
/// join was refused past the comparison budget.
#[test]
fn join_onto_a_finely_faceted_import() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-faceted-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let n = 4000;
    let mut pts: Vec<[f64; 2]> =
        (0..n).map(|i| std::f64::consts::TAU * f64::from(i) / f64::from(n)).map(|a| [20.0 * a.det_cos(), 20.0 * a.det_sin()]).collect();
    pts.push(pts[0]);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.line", json!({"points": pts}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "distance": 10}));
    let p = dir.join("Faceted.step");
    run(&mut s, "file.export", json!({"path": p.to_string_lossy()}));
    let prism = volume(&mut s);

    let mut d = Session::default();
    // The import is a component (#1386): the pin is made in it to join its body.
    let r = run(&mut d, "file.insert_step", json!({"path": p.to_string_lossy()}));
    run(&mut d, "component.activate", json!({"component": r["component"]}));
    run(&mut d, "sketch.create", json!({"plane": "XY", "name": "Pin"}));
    run(&mut d, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [5, 5]}));
    run(&mut d, "sketch.finish", json!({}));
    run(&mut d, "solid.extrude", json!({"sketch": "Pin", "distance": 25, "operation": "join"}));
    assert_eq!(d.model.state().bodies.len(), 1);
    assert!(rel(volume(&mut d), prism + 10.0 * 10.0 * 15.0) < 1e-6, "{}", volume(&mut d));
}

/// #8192: `file.insert_step`'s `matrix` translation takes length expressions. The import keeps the
/// ones that name parameters and follows them, through undo, a save and an open; numbers keep
/// working; a bad expression, or one outside the translation column, is refused before the file is
/// read and leaves the design as it was.
#[test]
fn step_insert_matrix_translation_follows_its_parameters() {
    let p = step_box_file("insert-expr");
    let mut d = Session::default();
    run(&mut d, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0]}));
    run(&mut d, "parameters.add", json!({"name": "station", "expression": "10 mm"}));
    let r = run(&mut d, "file.insert_step", json!({"path": p.to_string_lossy(), "matrix": [1, 0, 0, "station", 0, 1, 0, "2 mm", 0, 0, 1, 0]}));
    let occ = r["occurrence"].as_u64().unwrap();
    // A grounded occurrence stays put (its expressions keep up), so the import is let go.
    run(&mut d, "occurrence.ground", json!({"occurrence": occ, "grounded": false}));
    let x = |d: &Session| d.doc.occurrences.iter().find(|o| o.id == occ).unwrap().transform[3];
    assert_eq!(x(&d)[..3], [10.0, 2.0, 0.0], "{r}");
    assert_eq!(r["transform"][3][0], 10.0, "{r}");
    let o = d.doc.occurrences.iter().find(|o| o.id == occ).unwrap();
    assert_eq!(o.expressed_moves.len(), 1);
    assert_eq!(o.expressed_moves[0].translate, [Some("station".to_string()), None, None], "text that names no parameter is a number");

    run(&mut d, "parameters.change", json!({"name": "station", "expression": "25 mm"}));
    assert_eq!(x(&d)[..3], [25.0, 2.0, 0.0]);
    run(&mut d, "edit.undo", json!({}));
    assert_eq!(x(&d)[..3], [10.0, 2.0, 0.0]);
    run(&mut d, "edit.redo", json!({}));
    assert_eq!(x(&d)[..3], [25.0, 2.0, 0.0]);

    // Saved and opened, it still follows.
    let saved = p.with_file_name("placed.sc");
    run(&mut d, "file.save", json!({"path": saved.to_string_lossy()}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": saved.to_string_lossy()}));
    run(&mut opened, "parameters.change", json!({"name": "station", "expression": "40 mm"}));
    let o = opened.doc.occurrences.iter().find(|o| o.id == occ).unwrap();
    assert_eq!(o.transform[3][..3], [40.0, 2.0, 0.0]);

    // Numbers work as they did and keep nothing.
    let mut n = Session::default();
    run(&mut n, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0]}));
    let r = run(&mut n, "file.insert_step", json!({"path": p.to_string_lossy(), "matrix": [1, 0, 0, 10, 0, 1, 0, 2, 0, 0, 1, 0]}));
    assert_eq!(r["transform"][3][0], 10.0, "{r}");
    assert!(n.doc.occurrences.iter().all(|o| o.expressed_moves.is_empty()));

    // Refused: the design is as it was, and the file is not read for a bad matrix.
    let before = d.doc.clone();
    for (matrix, expected) in [
        (json!([1, 0, 0, "nope", 0, 1, 0, 0, 0, 0, 1, 0]), "matrix translation `nope`"),
        (json!([1, 0, 0, "30 deg", 0, 1, 0, 0, 0, 0, 1, 0]), "matrix translation `30 deg`"),
        (json!([1, 0, 0, 0, 0, "station", 0, 0, 0, 0, 1, 0]), "only its translation column"),
    ] {
        let e = d.execute("file.insert_step", &json!({"path": p.to_string_lossy(), "matrix": matrix})).unwrap_err().to_string();
        assert!(e.contains(expected), "{e}");
        assert_eq!(d.doc, before);
    }
}

/// Shell an imported body; insert STEP into an existing design; extension case; bad files.
#[test]
fn step_insert_shell_and_errors() {
    let p = step_box_file("insert");
    let upper = p.with_file_name("BLOCK.STP");
    std::fs::copy(&p, &upper).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": upper.to_string_lossy()}));
    let top = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"]["max"].clone();
    let (x1, y1, z1) = (top[0].as_f64().unwrap(), top[1].as_f64().unwrap(), top[2].as_f64().unwrap());
    run(&mut s, "solid.shell", json!({"faces": [[x1 - 20.0, y1 - 15.0, z1]], "thickness": 2}));
    let walls = 24000.0 - 36.0 * 26.0 * 18.0;
    assert!(rel(volume(&mut s), walls) < 5e-4, "{}", volume(&mut s));

    let mut d = Session::default();
    run(&mut d, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0]}));
    let r = run(&mut d, "file.insert_step", json!({"path": p.to_string_lossy()}));
    assert_eq!(r["bodies"].as_array().unwrap().len(), 1, "{r}");
    run(&mut d, "file.insert_step", json!({"path": p.to_string_lossy()}));
    let names: Vec<String> = d.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 3);
    let mut uniq = names.clone();
    uniq.dedup();
    assert_eq!(uniq.len(), 3, "{names:?}");
    assert!(rel(volume(&mut d), 125.0 + 48000.0) < 1e-6);
    run(&mut d, "edit.undo", json!({}));
    assert_eq!(d.model.state().bodies.len(), 2);

    let junk = p.with_file_name("junk.step");
    std::fs::write(&junk, "ISO-10303-21;\nDATA;\n#1=CARTESIAN_POINT('',(0.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n").unwrap();
    let before = d.doc.clone();
    assert!(d.execute("file.insert_step", &json!({"path": junk.to_string_lossy()})).is_err());
    assert!(d.execute("doc.open", &json!({"path": junk.to_string_lossy()})).is_err());
    assert!(d.execute("file.insert_step", &json!({"path": "/nonexistent/a.step"})).is_err());
    assert!(d.execute("file.insert_step", &json!({"path": p.with_extension("stl").to_string_lossy()})).is_err());
    assert_eq!(*d.doc, *before);
}

fn body_volume(st: &solidcraft_doc::ModelState) -> f64 {
    st.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum()
}

/// What an import found wrong is told where it is (`document.inspect`'s `defects`, the Browser's
/// marks): a part whose shell lacks a face on its body, a part that could not be read on
/// the component that would have held it. The bodies that read are all there.
#[test]
fn step_insert_tells_which_body_and_component_its_problems_are_in() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-defects-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("parts.step");
    let mut source = Session::default();
    run(&mut source, "component.create", json!({"name": "Left"}));
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "Torn"}));
    run(&mut source, "component.activate", json!({"component": "root"}));
    run(&mut source, "component.create", json!({"name": "Right"}));
    for (name, x) in [("Kept", 20), ("Lost", 40)] {
        run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": name}));
    }
    // Pin, whose only part is lost, is placed in Left and again in Right.
    run(&mut source, "component.create", json!({"name": "Pin", "parent": "Left"}));
    run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [60, 0, 0], "operation": "new", "body_name": "Gone"}));
    run(&mut source, "component.activate", json!({"component": "root"}));
    run(&mut source, "occurrence.copy", json!({"component": "Pin", "parent": "Right", "translate": [0, 20, 0]}));
    run(&mut source, "file.export", json!({"path": path.to_string_lossy()}));
    let text = std::fs::read_to_string(&path).unwrap();
    // The solid `name` and its shell's entity line.
    let solid = |name: &str| {
        let line = text.lines().find(|l| l.contains("MANIFOLD_SOLID_BREP") && l.contains(&format!("'{name}'"))).unwrap_or_else(|| panic!("{text}"));
        let shell = line.rsplit_once('#').unwrap().1.trim_end_matches([')', ';']).to_string();
        (line.to_string(), shell)
    };
    // Torn: its shell loses a face. Lost: its shell is not in the file.
    let (_, torn) = solid("Torn");
    let shell = text.lines().find(|l| l.starts_with(&format!("#{torn}="))).unwrap();
    let (head, faces) = shell.rsplit_once(",#").unwrap();
    let torn_shell = format!("{head}{}", &faces[faces.find(')').unwrap()..]);
    let (lost, _) = solid("Lost");
    let lost_line = format!("{},#999999);", lost.rsplit_once(",#").unwrap().0);
    let (gone, _) = solid("Gone");
    let gone_line = format!("{},#999998);", gone.rsplit_once(",#").unwrap().0);
    let text = text.replacen(shell, &torn_shell, 1).replacen(&lost, &lost_line, 1).replacen(&gone, &gone_line, 1);
    std::fs::write(&path, &text).unwrap();

    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy(), "name": "Imported"}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    let inspect = run(&mut s, "document.inspect", json!({"timeline": false, "bodies": "names"}));
    let defects = inspect["defects"].as_array().cloned().unwrap_or_default();
    // A shell short of a face is no solid: the part came in as surfaces.
    let torn = defects.iter().find(|d| d["body"] == "Torn" && d["kind"] == "imported_as_surfaces");
    assert!(torn.is_some(), "{defects:#?}");
    let right = s.doc.components.iter().find(|c| c.name == "Right").unwrap().id;
    let lost = defects.iter().find(|d| d["component"] == right && d["body"].is_null());
    assert!(lost.is_some_and(|d| d["kind"] == "not_imported" || d["kind"] == "refused"), "{defects:#?}");
    // Pin was not made: each component it is placed in is told, not only the first.
    let left = s.doc.components.iter().find(|c| c.name == "Left").unwrap().id;
    assert!(!s.doc.components.iter().any(|c| c.name == "Pin"), "{:?}", s.doc.components);
    for at in [left, right] {
        assert!(defects.iter().any(|d| d["component"] == at && d["detail"].as_str().is_some_and(|t| t.contains("Gone"))), "{at}: {defects:#?}");
    }
    // Kept read cleanly: nothing is said of it.
    assert!(!defects.iter().any(|d| d["body"] == "Kept"), "{defects:#?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Deleting an inserted assembly keeps the names of the bodies that remain, and leaves no assembly
/// ownership behind.
#[test]
fn step_insert_delete_removes_assembly_and_undo_restores_it() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-delete-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("parts.step");
    let mut source = Session::default();
    for (name, x) in [("Part", 0), ("Other", 20)] {
        run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": name}));
    }
    run(&mut source, "component.from_bodies", json!({"bodies": ["Part", "Other"]}));
    run(&mut source, "file.export", json!({"path": path.to_string_lossy()}));

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Part"}));
    let kept = s.doc_mut().add_component(Some("Kept"), 0).unwrap();
    let kept_occurrence = s.doc.occurrence_of(kept).unwrap().clone();
    let imported = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy(), "name": "Imported"}))["component"].as_u64().unwrap();
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.find_feature("Imported").unwrap().made_component, Some(imported), "the insert keeps the component it made through save");
    run(&mut s, "solid.mirror", json!({"bodies": ["Part"], "plane": {"origin": [0, 30, 0], "normal": [0, 1, 0]}}));
    assert!(s.model.state().body("Part (3)").is_some());
    assert!(!s.doc.assembly.rigid_groups.is_empty());
    assert!(!s.doc.body_components.is_empty());
    let before = s.doc.clone();
    let history = s.undo.len();

    run(&mut s, "timeline.delete", json!({"feature": "Imported"}));
    assert_eq!(s.undo.len(), history + 1);
    assert_eq!(s.doc.components.iter().map(|c| c.id).collect::<Vec<_>>(), [kept]);
    assert_eq!(s.doc.occurrences, [kept_occurrence]);
    assert!(s.doc.assembly.joints.is_empty() && s.doc.assembly.rigid_groups.is_empty());
    assert!(s.doc.body_components.is_empty());
    assert!(s.doc.body_offsets.is_empty());
    let state = s.model.state();
    let mirrored = state.body("Part (3)").unwrap();
    assert_eq!(s.doc.model_body_component(mirrored), 0);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0], "operation": "new", "body_name": "Other"}));
    assert_eq!(s.doc.model_body_component(s.model.state().body("Other").unwrap()), 0);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before);
    assert!(s.model.state().body("Part (3)").is_some());
    run(&mut s, "edit.redo", json!({}));
    assert!(s.doc.body_components.is_empty());
    assert!(s.doc.assembly.joints.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Previews evaluate on a scratch copy: the document, undo history and model are untouched.
#[test]
fn preview_has_no_side_effects() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    let doc = s.doc.clone();
    let (undo, rev) = (s.undo.len(), s.revision);
    let p = s.preview(&[("solid.extrude".into(), json!({"distance": 15}))]).unwrap();
    assert!(p.before.bodies.is_empty());
    assert!(rel(body_volume(&p.after), 40.0 * 30.0 * 15.0) < 1e-9);
    assert!(Arc::ptr_eq(&doc, &s.doc));
    assert_eq!((s.undo.len(), s.revision), (undo, rev));
    assert!(s.model.state().bodies.is_empty());
    // Errors come back as errors and change nothing either.
    assert!(s.preview(&[("solid.extrude".into(), json!({"distance": "nonsense"}))]).is_err());
    assert!(Arc::ptr_eq(&doc, &s.doc));

    // Fillet preview on a real body.
    run(&mut s, "solid.extrude", json!({"distance": 20}));
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    let p = s.preview(&[("solid.fillet".into(), json!({"edges": [[0, 0, 10]], "radius": 3}))]).unwrap();
    let filleted = 24000.0 - (9.0 - PI * 9.0 / 4.0) * 20.0;
    assert!(rel(body_volume(&p.after), filleted) < 2e-4);
    assert!(rel(body_volume(&p.before), 24000.0) < 1e-9);
    assert!(Arc::ptr_eq(&doc, &s.doc));
    assert_eq!(s.undo.len(), undo);
}

/// Previewing an edit shows the rebuilt feature although the timeline is rolled back to it.
#[test]
fn preview_of_an_edit() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "solid.extrude", json!({"distance": 20}));
    let fid = r["feature"].as_u64().unwrap();
    let idx = s.doc.feature_index(fid).unwrap();
    run(&mut s, "timeline.roll_to", json!({"position": idx}));
    assert!(s.model.state().bodies.is_empty());
    let doc = s.doc.clone();
    let p = s.preview(&[("timeline.redefine".into(), json!({"feature": fid, "command": "solid.extrude", "params": {"distance": 10}}))]).unwrap();
    assert!(rel(body_volume(&p.after), 12000.0) < 1e-9);
    assert!(Arc::ptr_eq(&doc, &s.doc));
}

/// An extrusion too long says so and gives the limit, not `end = 1000000000` (#9625), whether
/// the distance is typed as text or as a number inside the parameter range.
#[test]
fn an_extrude_too_long_says_so() {
    for distance in [json!("1e9 mm"), json!(5e8), json!("-2e7")] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        let e = s.execute("solid.extrude", &json!({"distance": distance})).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(
            e.contains("the extrusion is too long: its end is") && e.contains("past the limit of 10000000 mm") && !e.contains("end ="),
            "{distance}: {e}"
        );
        assert!(s.model.state().bodies.is_empty(), "{distance}");
    }
    // The Edit Extrude dialog previews a redefinition of the feature: the same message.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    let fid = run(&mut s, "solid.extrude", json!({"distance": 10}))["feature"].as_u64().unwrap();
    let idx = s.doc.feature_index(fid).unwrap();
    run(&mut s, "timeline.roll_to", json!({"position": idx}));
    let redefine = json!({"feature": fid, "command": "solid.extrude", "params": {"distance": "1e9 mm"}});
    let e = s.preview(&[("timeline.redefine".into(), redefine)]).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("the extrusion is too long: its end is 1000000000 mm from the sketch plane, past the limit of 10000000 mm"), "{e}");
    // The kernel's limit on a cylinder, a torus or a revolve is not an extrusion's.
    let mut s = Session::default();
    let e = s.execute("solid.cylinder", &json!({"radius": 2e7, "height": 10})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(!e.is_empty() && !e.contains("extrusion"), "{e}");
}

/// `operation: "auto"`: into a body cuts; additions default to Join when a solid exists.
#[test]
fn extrude_auto_operation() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    // A face pushed in (negative distance) cuts.
    let p = json!({"face": [20, 15, 20], "distance": -5, "operation": "auto"});
    assert_eq!(auto_operation(&s, &p).unwrap(), Some("cut"));
    run(&mut s, "solid.extrude", p);
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 15.0) < 1e-6);
    // Pulled out, it joins.
    assert_eq!(auto_operation(&s, &json!({"face": [20, 15, 15], "distance": 5})).unwrap(), Some("join"));
    // Pushed in far past the bottom (halfway is below the box), it still cuts (#1257).
    assert_eq!(auto_operation(&s, &json!({"face": [20, 15, 15], "distance": -50})).unwrap(), Some("cut"));
    assert_eq!(auto_operation(&s, &json!({"face": [20, 15, 15], "distance": 50, "direction": "negative"})).unwrap(), Some("cut"));
    // A sketch on XY under the box: up goes into it (cut), down grows out of it (join), and a
    // profile beside the box still defaults to Join (New Body remains explicit).
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [60, 5], "p1": [70, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    let at = |x: f64, d: f64| json!({"profiles": [{"point": [x, 10]}], "distance": d});
    assert_eq!(auto_operation(&s, &at(10.0, 8.0)).unwrap(), Some("cut"));
    assert_eq!(auto_operation(&s, &at(10.0, -8.0)).unwrap(), Some("join"));
    assert_eq!(auto_operation(&s, &at(65.0, 8.0)).unwrap(), Some("join"));
    run(&mut s, "solid.extrude", json!({"profiles": [{"point": [10, 10]}], "distance": 8, "operation": "auto"}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 15.0 - 100.0 * 8.0) < 1e-6);
}

/// Owner report 2026-11-28: dragging an extrude's distance in a design of thousands of bodies took
/// about a second an update, as `auto` classified its probes against every body. Only bodies
/// whose exact box holds a probe are asked now: a handful of point tests an update, whatever
/// the number of bodies, and the same operation as before.
#[test]
fn extrude_auto_operation_asks_only_the_bodies_at_its_probes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Target"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [100, 0, 0], "body_name": "Cell"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Cell"], "dir1": [1, 0, 0], "count1": 50, "spacing1": 4, "dir2": [0, 1, 0], "count2": 50, "spacing2": 4}),
    );
    let bodies = s.model.state().bodies.len();
    assert!(bodies > 2000, "{bodies} bodies");
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    // The answers of a design holding the target alone, where nothing was ever culled.
    let mut alone = Session::default();
    run(&mut alone, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Target"}));
    let mut asked = Vec::new();
    for d in [-40.0, -19.0, -5.0, -0.05, 0.05, 1.0, 5.0, 30.0, 80.0] {
        for direction in ["positive", "negative", "symmetric"] {
            let p = json!({"face": [20, 15, 20], "distance": d, "direction": direction});
            // The Extrude window names every shown body as a participant.
            let mut named = p.clone();
            named["participants"] = json!(names);
            for p in [&p, &named] {
                let before = crate::cmd::auto_operation_point_tests();
                let op = auto_operation(&s, p).unwrap();
                asked.push(crate::cmd::auto_operation_point_tests() - before);
                assert_eq!(
                    op,
                    auto_operation(&alone, &json!({"face": [20, 15, 20], "distance": d, "direction": direction})).unwrap(),
                    "{d} {direction}"
                );
            }
        }
    }
    // Two probes a side, each in the target alone.
    assert!(asked.iter().all(|&n| n <= 4), "point tests an update: {asked:?}");
    // A cell of the grid is still found: pushed into one, the extrude cuts it.
    assert_eq!(auto_operation(&s, &json!({"face": [141, 41, 2], "distance": -1})).unwrap(), Some("cut"));
    assert_eq!(auto_operation(&s, &json!({"face": [141, 41, 2], "distance": 1})).unwrap(), Some("join"));
}

/// #467: the automatic operation is decided where the extrude starts. A profile on a plate's top
/// going down cuts; started From Object at the plate's bottom (or 15 mm lower by a start offset)
/// the same distance goes out of it, and joins.
#[test]
fn extrude_auto_operation_counts_from_the_start() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    let down = json!({"profiles": [{"point": [10, 10]}], "distance": -5});
    assert_eq!(auto_operation(&s, &down).unwrap(), Some("cut"));
    let mut from = down.clone();
    from["from"] = json!([20, 15, 0]);
    assert_eq!(auto_operation(&s, &from).unwrap(), Some("join"));
    let mut offset = down.clone();
    offset["start_offset"] = json!("-15 mm");
    assert_eq!(auto_operation(&s, &offset).unwrap(), Some("join"));
    // Up from the bottom face into the plate it cuts again.
    let mut up = from.clone();
    up["distance"] = json!(5);
    assert_eq!(auto_operation(&s, &up).unwrap(), Some("cut"));
}

/// #1666: a loft between two 18-point polylines has twisted (bilinear) side faces. Each was
/// meshed as two flat triangles, which cross the surface; the mesh volume was 16 800.6 mm³
/// against the B-rep's 17 884. Divided to the chord tolerance, the mesh matches the B-rep.
#[test]
fn twisted_ruled_faces_are_meshed_to_the_chord_tolerance() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bottom"}));
    run(
        &mut s,
        "sketch.line",
        json!({"closed": true, "infer": false, "connect": false, "points": [[-26,3],[-24.76384,3],[-16.0568,14.97217],[-8,4.90117],[0,14.90117],[8,4.90117],[16.0568,14.97217],[24.76384,3],[26,3],[26,0],[23.23616,0],[15.9432,10.02783],[8,0.09883],[0,10.09883],[-8,0.09883],[-15.9432,10.02783],[-23.23616,0],[-26,0]]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 90.5, "name": "Top"}));
    run(
        &mut s,
        "sketch.line",
        json!({"closed": true, "infer": false, "connect": false, "points": [[-26,3],[-24,3],[-16,3],[-8,3],[0,3],[8,3],[16,3],[24,3],[26,3],[26,0],[24,0],[16,0],[8,0],[0,0],[-8,0],[-16,0],[-24,0],[-26,0]]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Bottom"}, {"sketch": "Top"}], "operation": "new"}));
    let st = s.model.state();
    let body = &st.bodies.first().unwrap().body;
    let exact = solidcraft_kernel::measure(body).unwrap().volume;
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.05)).unwrap();
    let volume: f64 = mesh
        .triangles
        .iter()
        .map(|t| {
            let p = |i: u32| mesh.positions[i as usize];
            p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0
        })
        .sum();
    assert!(mesh.triangles.len() > 72, "the twisted faces are divided: {} triangles", mesh.triangles.len());
    assert!(rel(volume.abs(), exact) < 2e-3, "mesh {volume} against B-rep {exact}");
}

/// #29313: a loft keeps every vertex of a section where the lines turn, however little. K1's
/// vertex at (5, -0.01309) turns by 0.3 degrees; the walls were one face over it (the kernel read a
/// turn under half a degree as carried straight on), so the loft had 6 faces, not the 5 walls and 2
/// caps of vertex-to-vertex ruling, and a volume 2.5e-4 mm³ short.
///
/// The ruled solid joins vertex i of K1 (z = 0) to vertex i of K2 (z = 2), so its section at
/// height 2t is the square with its bottom vertex at y = -0.01309 (1 - t). That section is 100 mm²
/// plus the triangle (0, 0), (5, -d), (10, 0), 10 d / 2 with d = 0.01309 (1 - t), so the volume is
/// 2 * integral over t from 0 to 1 of (100 + 0.06545 (1 - t)) = 2 * (100 + 0.032725) = 200.06545.
#[test]
fn loft_keeps_a_vertex_with_a_small_turn() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "K1"}));
    for points in [
        [[0.0, 0.0], [5.0, -0.01309]],
        [[5.0, -0.01309], [10.0, 0.0]],
        [[10.0, 0.0], [10.0, 10.0]],
        [[10.0, 10.0], [0.0, 10.0]],
        [[0.0, 10.0], [0.0, 0.0]],
    ] {
        run(&mut s, "sketch.line", json!({ "points": points }));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "K2"}));
    for points in
        [[[0.0, 0.0], [5.0, 0.0]], [[5.0, 0.0], [10.0, 0.0]], [[10.0, 0.0], [10.0, 10.0]], [[10.0, 10.0], [0.0, 10.0]], [[0.0, 10.0], [0.0, 0.0]]]
    {
        run(&mut s, "sketch.line", json!({ "points": points }));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "K1"}, {"sketch": "K2"}], "operation": "new", "body_name": "B"}));
    let faces = s.model.state().bodies.iter().find(|b| b.name == "B").map(|b| b.body.face_count());
    assert_eq!(faces, Some(7), "five walls and two caps");
    let got = volume(&mut s);
    assert!((got - 200.06545).abs() < 2e-5, "{got} against 200.06545");
}

/// #1633: to an object, the extrude goes to it on whichever side it is, whatever its
/// `direction`: through the body to its far face is a Cut, out to something above is a Join.
#[test]
fn extrude_auto_operation_follows_the_to_object() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5, "corner": [0, 0, 50], "body_name": "Above"}));
    for direction in ["positive", "negative"] {
        // From the top face to the bottom face: through the body.
        let down = json!({"face": [20, 15, 20], "to": [10, 10, 0], "distance": 19, "direction": direction});
        assert!(extrude_reach(&s, &down).is_some_and(|h| (h + 20.0).abs() < 1e-6), "{down}");
        assert_eq!(auto_operation(&s, &down).unwrap(), Some("cut"), "{down}");
        // From the top face up to the box above: out of the body.
        let up = json!({"face": [20, 15, 20], "to": [10, 10, 50], "distance": 19, "direction": direction});
        assert!(extrude_reach(&s, &up).is_some_and(|h| (h - 30.0).abs() < 1e-6), "{up}");
        assert_eq!(auto_operation(&s, &up).unwrap(), Some("join"), "{up}");
    }
    // Without a To object the direction still counts.
    assert_eq!(extrude_reach(&s, &json!({"face": [20, 15, 20], "distance": 5, "direction": "negative"})), Some(-5.0));
}

/// #1678: a hole's `position` takes length expressions, keeps them and follows the parameters: a
/// hole on a plate's middle line stays there when the plate gets wider. A position of plain
/// numbers is stored as before, with no `at`.
#[test]
fn a_hole_position_of_expressions_follows_the_parameters() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "30 mm"}));
    run(&mut s, "parameters.add", json!({"name": "t", "expression": "4 mm"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": "width", "height": "t", "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": ["40", "width/2", "t"], "clearance": "M5", "name": "Middle"}));
    run(&mut s, "solid.hole", json!({"position": [80, 10, 4], "clearance": "M5", "name": "Fixed"}));
    let centre_y = |s: &Session| {
        let st = s.model.state();
        solidcraft_kernel::measure(&st.body("Plate").unwrap().body).unwrap().centroid.y
    };
    let hole = |s: &Session, name: &str| -> Value {
        let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        saved["features"].as_array().and_then(|f| f.iter().find(|f| f["name"] == name)).cloned().unwrap()
    };
    assert_eq!(hole(&s, "Middle")["at"], json!([40.0, "width/2", "t"]), "the expressions are kept");
    assert!(hole(&s, "Fixed").get("at").is_none(), "plain numbers are stored as before");
    // The fixed hole sits off the middle line, so it alone moves the centre; widen the plate.
    let before = centre_y(&s);
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "40 mm"}));
    let after = centre_y(&s);
    // The middle hole is at y = 20 now (the plate's middle); the fixed one stays at y = 10. With
    // the middle hole left at y = 15 the centre would sit lower still.
    let plate = 100.0 * 40.0 * 4.0;
    let hole_v = std::f64::consts::PI * (5.5f64 / 2.0).det_powi(2) * 4.0;
    let want = (plate * 20.0 - hole_v * 20.0 - hole_v * 10.0) / (plate - 2.0 * hole_v);
    assert!((after - want).abs() < 1e-3, "centre y {after}, want {want} (was {before})");
    // A bad expression is refused.
    assert!(s.execute("solid.hole", &json!({"position": ["40", "nope/2", "t"], "diameter": 3})).is_err());
}

/// #9088: an unreadable hole direction must not silently drill along the face normal.
#[test]
fn hole_direction_rejects_malformed_vectors_without_changing_the_design() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    let before = (*s.doc).clone();
    for direction in [json!("sideways"), json!([0, -1]), json!([0, 0, -1, 0]), json!({"x": 1}), json!(false), json!(2)] {
        let err =
            s.execute("solid.hole", &json!({"position": [10, 10, 10], "diameter": 5, "depth": 5, "direction": direction})).unwrap_err().to_string();
        assert!(err.contains("`direction`"), "{direction}: {err}");
        assert_eq!(*s.doc, before, "{direction} changed the design");
        assert_eq!(s.model.state().body("Plate").unwrap().body.face_count(), 6);
        assert!((volume(&mut s) - 12_000.0).abs() < 1e-6);
    }
}

/// The default normal and the accepted numeric vector forms still make the same blind hole.
#[test]
fn hole_direction_accepts_numeric_vectors_and_the_default() {
    for direction in [None, Some(Value::Null), Some(json!([0, 0, -2])), Some(json!({"x": 0, "y": 0, "z": -2}))] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
        let mut params = json!({"position": [10, 10, 10], "diameter": 5, "depth": 5, "name": "Hole"});
        if let Some(direction) = direction {
            params["direction"] = direction;
        }
        run(&mut s, "solid.hole", params);
        let hole = run(&mut s, "timeline.inspect", json!({"feature": "Hole"}));
        assert_eq!(hole["definition"]["direction"], json!([0.0, 0.0, -1.0]));
        assert!((volume(&mut s) - (12_000.0 - PI * 2.5 * 2.5 * 5.0)).abs() < 1e-6);
    }
}

/// Sketch-point holes ignore `direction` unless they use the Single hole mode.
#[test]
fn hole_direction_is_checked_for_single_sketch_holes() {
    for single in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Points"}));
        run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 2, "id": "c1"}));
        run(&mut s, "sketch.finish", json!({}));
        let before = (*s.doc).clone();
        let result = s.execute(
            "solid.hole",
            &json!({"sketch": "Points", "points": ["c1.center"], "single": single, "diameter": 5, "depth": 5, "direction": "sideways"}),
        );
        if single {
            assert!(result.unwrap_err().to_string().contains("`direction`"));
            assert_eq!(*s.doc, before);
        } else {
            result.unwrap();
            assert!((volume(&mut s) - (12_000.0 - PI * 2.5 * 2.5 * 5.0)).abs() < 1e-6);
        }
    }
}

/// Additive extrusions default to joining even when only a profile side touches material.
#[test]
fn auto_extrude_joins_side_contact_elbow_and_keeps_new_body_explicit() {
    for operation in ["auto", "new"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 30}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [10, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 20], "p1": [30, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        // The profile centre is outside the vertical arm. Contact is along its
        // y=10 side, not behind the centre along the extrusion's X direction.
        let p = json!({"distance": 10, "to": [0, 15, 25], "operation": operation});
        assert_eq!(auto_operation(&s, &p).unwrap(), Some("join"));
        run(&mut s, "solid.extrude", p);
        assert!((volume(&mut s) - 5000.0).abs() < 1e-6);
        let st = s.model.state();
        assert_eq!(st.bodies.len(), if operation == "auto" { 1 } else { 2 });
        if operation == "auto" {
            let body = &st.bodies.first().unwrap().body;
            assert!(body.validity().is_empty());
            assert_eq!(body.lumps().unwrap().len(), 1);
            assert_eq!(body.face_count(), 8, "the two flat elbow sides must be single faces");
            assert_eq!(body.classify_point(cad_values::Vec3::new(5.0, 10.0, 25.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
        }
    }
}

#[test]
fn auto_extrude_joins_corner_screw_boss() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 30}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 4}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    let p = json!({"profiles": [{"point": [12, 10]}], "distance": 5, "operation": "auto"});
    assert_eq!(auto_operation(&s, &p).unwrap(), Some("join"));
    run(&mut s, "solid.extrude", p);
    assert!(rel(volume(&mut s), 3000.0 + PI * 15.0 * 5.0) < 1e-3);
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    let body = &st.bodies.first().unwrap().body;
    assert_eq!(body.lumps().unwrap().len(), 1);
    assert!(body.validity().is_empty());
    assert_eq!(
        body.classify_point(cad_values::Vec3::new(10.0, 10.0, 32.0)).unwrap(),
        solidcraft_kernel::PointClass::Outside,
        "the screw hole stays open"
    );
}

#[test]
fn auto_extrude_starts_new_body_in_empty_component() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.create", json!({"name": "Other"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(auto_operation(&s, &json!({"distance": 5})).unwrap(), Some("new"));
    assert_eq!(auto_operation(&s, &json!({"distance": 5, "participants": ["missing"]})).unwrap(), Some("new"));
}

/// Measuring picked geometry: distance between faces, angle, edge length.
#[test]
fn measure_origin_planes_axes_and_points() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let at = |p: [f64; 3]| json!({"type": "vertex", "body": "Body1", "point": p});
    // A point 10 above the XY plane.
    let r = run(&mut s, "inspect.measure", json!({"items": [{"type": "plane", "name": "XY"}, at([5.0, 5.0, 10.0])]}));
    assert!((r["distance_mm"].as_f64().unwrap() - 10.0).abs() < 1e-9, "{r}");
    assert_eq!(r["from"], json!([5.0, 5.0, 0.0]));
    // The point's distance from the Z axis.
    let r = run(&mut s, "inspect.measure", json!({"items": [{"type": "axis", "name": "Z"}, at([3.0, 4.0, 7.0])]}));
    assert!((r["distance_mm"].as_f64().unwrap() - 5.0).abs() < 1e-9, "{r}");
    // The XY plane and the Z axis meet: nothing between them.
    let r = run(&mut s, "inspect.measure", json!({"items": [{"type": "plane", "name": "XY"}, {"type": "axis", "name": "Z"}]}));
    assert!(r["distance_mm"].as_f64().unwrap().abs() < 1e-9, "{r}");
    // An axis runs on for ever: it meets a plane past the ends of the segment it is drawn as.
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 2e6, "name": "Far"}));
    let r = run(&mut s, "inspect.measure", json!({"items": [{"type": "axis", "name": "Z"}, {"type": "plane", "name": "Far"}]}));
    assert!(r["distance_mm"].as_f64().unwrap().abs() < 1e-9, "{r}");
    // An axis parallel to a tilted plane, 5 off it: its ends' heights differ only by rounding,
    // which is no crossing.
    for (i, (a, b)) in [(0.3, 0.7), (1.1, -0.45), (0.123, 2.5), (-0.77, 0.31)].into_iter().enumerate() {
        let k = (1.0f64 + a * a + b * b).sqrt();
        let n = [-a / k, -b / k, 1.0 / k];
        let o = [7.0 + 5.0 * n[0], -3.0 + 5.0 * n[1], 10.0 + 7.0 * a - 3.0 * b + 5.0 * n[2]];
        run(
            &mut s,
            "construct.plane.three_points",
            json!({"a": {"point": [0, 0, 10]}, "b": {"point": [1, 0, 10.0 + a]}, "c": {"point": [0, 1, 10.0 + b]}, "name": format!("Tilt{i}")}),
        );
        run(
            &mut s,
            "construct.axis.two_points",
            json!({"a": {"point": o}, "b": {"point": [o[0] + 1.0, o[1] + 2.0, o[2] + a + 2.0 * b]}, "name": format!("Along{i}")}),
        );
        let r = run(
            &mut s,
            "inspect.measure",
            json!({"items": [{"type": "axis", "name": format!("Along{i}")}, {"type": "plane", "name": format!("Tilt{i}")}]}),
        );
        assert!((r["distance_mm"].as_f64().unwrap() - 5.0).abs() < 1e-6, "tilt {a} {b}: {r}");
    }
}

#[test]
fn measure_items() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let st = s.model.state();
    let m = st.body("Body1").unwrap().mesh();
    // Find the faces by their centroid: top (z = 20), bottom (z = 0), front (y = 0).
    let face_at = |z: Option<f64>, y: Option<f64>| -> usize {
        (0..6)
            .find(|f| {
                let tris: Vec<_> = m.triangles.iter().zip(&m.tri_face).filter(|(_, tf)| **tf as usize == *f).filter_map(|(t, _)| m.tri(t)).collect();
                tris.iter().all(|t| t.iter().all(|p| z.is_none_or(|z| (p.z - z).abs() < 1e-9) && y.is_none_or(|y| (p.y - y).abs() < 1e-9)))
            })
            .unwrap()
    };
    let (ft, fb, ff) = (face_at(Some(20.0), None), face_at(Some(0.0), None), face_at(None, Some(0.0)));
    let face = |i: usize, p: [f64; 3]| json!({"type": "face", "body": "Body1", "index": i, "point": p});
    let r = run(&mut s, "inspect.measure", json!({"items": [face(ft, [20.0, 15.0, 20.0]), face(fb, [20.0, 15.0, 0.0])]}));
    assert!((r["distance_mm"].as_f64().unwrap() - 20.0).abs() < 1e-9, "{r}");
    assert!((r["angle_deg"].as_f64().unwrap() - 180.0).abs() < 1e-6, "{r}");
    // The ends of a distance are real points (#11833: NaN ends hid the Distance row): one on
    // each face, straight across.
    let end = |k: &str| -> Vec3 { serde_json::from_value(r[k].clone()).unwrap_or_else(|e| panic!("{k}: {e} in {r}")) };
    let (from, to) = (end("from"), end("to"));
    assert!((from.z - 20.0).abs() < 1e-9 && to.z.abs() < 1e-9 && (to - from).cross(Vec3::Z).len() < 1e-9, "{r}");
    let r = run(&mut s, "inspect.measure", json!({"items": [face(ft, [20.0, 15.0, 20.0]), face(ff, [20.0, 0.0, 10.0])]}));
    assert!(r["distance_mm"].as_f64().unwrap() < 1e-9);
    assert!((r["angle_deg"].as_f64().unwrap() - 90.0).abs() < 1e-6);
    for k in ["from", "to"] {
        assert!(serde_json::from_value::<Vec3>(r[k].clone()).is_ok_and(|p| p.is_finite()), "{k} in {r}");
    }
    let r = run(&mut s, "inspect.measure", json!({"items": [face(ft, [20.0, 15.0, 20.0])]}));
    assert!((r["items"][0]["area_mm2"].as_f64().unwrap() - 1200.0).abs() < 1e-6, "{r}");
    let v = json!({"type": "vertex", "body": "Body1", "point": [0, 0, 0]});
    let w = json!({"type": "vertex", "body": "Body1", "point": [40, 30, 20]});
    let r = run(&mut s, "inspect.measure", json!({"items": [v, w]}));
    assert!((r["distance_mm"].as_f64().unwrap() - (1600.0f64 + 900.0 + 400.0).sqrt()).abs() < 1e-9);
    assert!(s.execute("inspect.measure", &json!({"items": []})).is_err());
    assert!(s.execute("inspect.measure", &json!({"items": [{"type": "nonsense"}]})).is_err());
}

/// Three or more round items measure as a row or a bolt circle (#10170): the gaps centre to
/// centre in order along the row, the span and whether the spacing is even. A 400 × 40 × 5 panel
/// with 3 mm holes at x = 22.5, 111.25, 200 and 377.5 on y = 20: three at a pitch of 88.75 and
/// one 177.5 further, where a hole is left out.
#[test]
fn measure_items_reports_row_spacing_of_holes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 400, "width": 40, "height": 5, "corner": [0, 0, 0], "body_name": "Panel"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Holes"}));
    for x in [22.5, 111.25, 200.0, 377.5] {
        run(&mut s, "sketch.circle.center", json!({"center": [x, 20], "diameter": 3}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "cut"}));
    let hole = |x: f64| json!({"type": "face", "body": "Panel", "point": [x + 1.5, 20.0, 2.5]});
    let floats = |v: &Value| -> Vec<f64> { v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect() };
    let near = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9);

    // Picked out of order: the row runs from the end hole picked first.
    let r = run(&mut s, "inspect.measure", json!({"items": [hole(200.0), hole(22.5), hole(111.25)]}));
    let sp = &r["spacing"];
    assert_eq!(sp["pattern"], "line", "{r}");
    assert_eq!(sp["order"], json!([0, 2, 1]), "{r}");
    assert!(near(&floats(&sp["gaps"]), &[88.75, 88.75]), "{r}");
    assert!((sp["span"].as_f64().unwrap() - 177.5).abs() < 1e-9, "{r}");
    assert_eq!(sp["even"], true, "{r}");
    assert!((sp["pitch"].as_f64().unwrap() - 88.75).abs() < 1e-9, "{r}");
    assert_eq!(sp["odd_gaps"], json!([]), "{r}");
    assert!(sp.get("pcd").is_none(), "{r}");
    assert_eq!(r["items"].as_array().unwrap().len(), 3, "{r}");
    // Each gap lies between two hole centres.
    let ends: Vec<Vec<Vec3>> = serde_json::from_value(sp["gap_points"].clone()).unwrap();
    assert!(ends[0][0].dist(Vec3::new(200.0, 20.0, 2.5)) < 1e-9 && ends[0][1].dist(Vec3::new(111.25, 20.0, 2.5)) < 1e-9, "{r}");
    // A pair's own figures are not a row's.
    assert!(r.get("center_distance").is_none() && r.get("distance_mm").is_none(), "{r}");

    // The hole left out shows as the odd gap, beside the pitch of the others.
    let r = run(&mut s, "inspect.measure", json!({"items": [hole(22.5), hole(111.25), hole(200.0), hole(377.5)]}));
    let sp = &r["spacing"];
    assert!(near(&floats(&sp["gaps"]), &[88.75, 88.75, 177.5]), "{r}");
    assert_eq!((&sp["even"], &sp["odd_gaps"]), (&json!(false), &json!([2])), "{r}");
    assert!((sp["pitch"].as_f64().unwrap() - 88.75).abs() < 1e-9 && (sp["span"].as_f64().unwrap() - 355.0).abs() < 1e-9, "{r}");

    // Two holes measure as before, with no spacing; so do two picks of one hole and another.
    let r = run(&mut s, "inspect.measure", json!({"items": [hole(22.5), hole(111.25)]}));
    assert!((r["center_distance"].as_f64().unwrap() - 88.75).abs() < 1e-9 && r.get("spacing").is_none(), "{r}");
    let r = run(&mut s, "inspect.measure", json!({"items": [hole(22.5), hole(22.5), hole(111.25)]}));
    assert!((r["center_distance"].as_f64().unwrap() - 88.75).abs() < 1e-9 && r.get("spacing").is_none(), "{r}");

    // Three items that are not all round are still refused, and so are holes across each other.
    let flat = json!({"type": "face", "body": "Panel", "point": [300.0, 20.0, 5.0]});
    let e = s.execute("inspect.measure", &json!({"items": [hole(22.5), flat, hole(111.25)]})).unwrap_err().to_string();
    assert!(e.contains("measure one or two items, or three or more round edges or holes"), "{e}");
    let too_many: Vec<Value> = (0..65).map(|_| hole(22.5)).collect();
    let e = s.execute("inspect.measure", &json!({"items": too_many})).unwrap_err().to_string();
    assert!(e.contains("measure at most 64 items"), "{e}");
}

/// Holes round a bolt circle (#10170): six 4 mm holes on a 60 mm pitch circle in a disc give the
/// pitch-circle diameter, the 60° between holes and the chord between neighbours (30 mm). A
/// hole's rim picked beside its own wall is refused in the kernel's words: two items, one centre.
#[test]
fn measure_items_reports_a_bolt_circle() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 6, "body_name": "Flange"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bolts"}));
    let at = |k: u32| {
        let t = (f64::from(k) * 60.0).to_radians();
        (30.0 * t.det_cos(), 30.0 * t.det_sin())
    };
    for k in 0..6 {
        let (x, y) = at(k);
        run(&mut s, "sketch.circle.center", json!({"center": [x, y], "diameter": 4}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 6, "operation": "cut"}));
    // A point on each hole's wall, on the side away from the disc's axis.
    let hole = |k: u32| {
        let (x, y) = at(k);
        json!({"type": "face", "body": "Flange", "point": [x * 32.0 / 30.0, y * 32.0 / 30.0, 3.0]})
    };
    let r = run(&mut s, "inspect.measure", json!({"items": [hole(0), hole(3), hole(1), hole(5), hole(2), hole(4)]}));
    let sp = &r["spacing"];
    assert_eq!(sp["pattern"], "circle", "{r}");
    assert_eq!(sp["order"], json!([0, 2, 4, 1, 5, 3]), "{r}");
    assert!((sp["pcd"].as_f64().unwrap() - 60.0).abs() < 1e-6, "{r}");
    let centre: Vec3 = serde_json::from_value(sp["pcd_center"].clone()).unwrap();
    assert!(centre.dist(Vec3::new(0.0, 0.0, 3.0)) < 1e-6, "{r}");
    let gaps = sp["gaps"].as_array().unwrap();
    assert!(gaps.len() == 6 && gaps.iter().all(|g| (g.as_f64().unwrap() - 30.0).abs() < 1e-6), "{r}");
    let angles = sp["angle_deg"].as_array().unwrap();
    assert!(angles.len() == 6 && angles.iter().all(|a| (a.as_f64().unwrap() - 60.0).abs() < 1e-6), "{r}");
    assert_eq!(sp["even"], true, "{r}");
    assert!((sp["angle_pitch_deg"].as_f64().unwrap() - 60.0).abs() < 1e-12 && (sp["pitch"].as_f64().unwrap() - 30.0).abs() < 1e-6, "{r}");

    let (x, y) = at(0);
    let rim = json!({"type": "edge", "body": "Flange", "point": [x, y + 2.0, 6.0]});
    let e = s.execute("inspect.measure", &json!({"items": [hole(0), hole(1), rim]})).unwrap_err().to_string();
    assert!(e.ends_with("`inspect.measure`: two of the round items share one centre"), "{e}");
    // Bodies and vertices are never round: three of them are refused as a third item always was.
    let corner = json!({"type": "vertex", "body": "Flange", "point": [40, 0, 0]});
    let e = s.execute("inspect.measure", &json!({"items": [hole(0), hole(1), corner]})).unwrap_err().to_string();
    assert!(e.contains("measure one or two items, or three or more round edges or holes"), "{e}");
}

/// The closest distance between a face and an edge, line or face that ends (#16270, #16271): a
/// line is not counted as running on to the face's plane, and two faces meet where they cross
/// or come nearest along an edge, not only at a corner. Values worked out by hand on a
/// 60 × 40 × 10 block whose top face is z = 10, x from -30 to 30, y from -20 to 20.
#[test]
fn measure_closest_between_items_that_end() {
    let block = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [-30, -20, 0], "name": "Block", "body_name": "Block"}));
    };
    let top = json!({"type": "face", "body": "Block", "point": [20, 15, 10]});
    let min = |r: &Value| r["min"].as_f64().unwrap_or(f64::NAN);
    let at = |r: &Value, k: &str| -> Vec3 { serde_json::from_value(r[k].clone()).unwrap_or_else(|e| panic!("{k}: {e} in {r}")) };
    // A sketch line on the YZ plane (sketch y is world z): above the face, beside it, past its edge.
    for (points, want) in [
        (json!([[10, 25], [10, 50]]), 15.0),
        (json!([[10, 25], [30, 45]]), 15.0),
        (json!([[30, 25], [30, 50]]), (10.0f64 * 10.0 + 15.0 * 15.0).sqrt()),
        (json!([[30, 0], [30, 50]]), 10.0),
        (json!([[10, 0], [10, 50]]), 0.0),
        (json!([[-10, 30], [10, 30]]), 20.0),
    ] {
        let mut s = Session::default();
        block(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Line"}));
        run(&mut s, "sketch.line", json!({"points": points}));
        let r = run(&mut s, "inspect.measure", json!({"items": [{"type": "sketch_curve", "sketch": 2, "id": "l1"}, top]}));
        assert!((min(&r) - want).abs() < 1e-9, "{points}: want {want}, {r}");
        assert!((at(&r, "from").dist(at(&r, "to")) - want).abs() < 1e-9, "{points}: {r}");
    }
    // A body's straight edge 15 above the face: from its lower end straight down.
    let mut s = Session::default();
    block(&mut s);
    run(
        &mut s,
        "solid.box",
        json!({"length": 1, "width": 1, "height": 25, "corner": [0, 10, 25], "operation": "new", "name": "Probe", "body_name": "Probe"}),
    );
    let r = run(&mut s, "inspect.measure", json!({"items": [{"type": "edge", "body": "Probe", "point": [0, 10, 40]}, top]}));
    assert!((min(&r) - 15.0).abs() < 1e-9 && at(&r, "from").dist(Vec3::new(0.0, 10.0, 25.0)) < 1e-9, "{r}");
    // The side face (x = 1) of a 2 wide fin, against the block's top face.
    for (width, corner, pick, want) in [
        (20, [-1, -10, -15], [1, 0, 5], 0.0),
        (60, [-1, -30, -15], [1, 0, 5], 0.0),
        (60, [-1, -30, 10], [1, 0, 30], 0.0),
        (60, [-1, -30, 13], [1, 0, 33], 3.0),
        (20, [-1, -10, 13], [1, 0, 33], 3.0),
    ] {
        let mut s = Session::default();
        block(&mut s);
        run(
            &mut s,
            "solid.box",
            json!({"length": 2, "width": width, "height": 40, "corner": corner, "operation": "new", "name": "Fin", "body_name": "Fin"}),
        );
        let r = run(&mut s, "inspect.measure", json!({"items": [{"type": "face", "body": "Fin", "point": pick}, top]}));
        assert!((min(&r) - want).abs() < 1e-9, "fin {width} at {corner:?}: want {want}, {r}");
        let (from, to) = (at(&r, "from"), at(&r, "to"));
        assert!((from.x - 1.0).abs() < 1e-9 && (to.z - 10.0).abs() < 1e-9 && to.y.abs() <= 20.0 + 1e-9, "fin {width} at {corner:?}: {r}");
    }
}

/// The one plane of the session's section (origin, normal).
fn only_cut(s: &Session) -> (Vec3, Vec3) {
    let [c] = s.section[..] else { panic!("one section plane: {:?}", s.section) };
    (c.origin, c.normal)
}

/// Section Analysis sets and clears the view cut without touching the design.
#[test]
fn section_analysis() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    s.mark_saved();
    let doc = s.doc.clone();
    let r = run(&mut s, "inspect.section", json!({"plane": "XZ", "offset": 15}));
    let (o, n) = only_cut(&s);
    assert!((o + n * 15.0).len() < 1e-12 && (n.y.abs() - 1.0).abs() < 1e-12);
    // The cut faces are hatched unless `hatch` says otherwise.
    assert!(s.section_hatch && r["section"]["hatch"] == true, "{r}");
    let r = run(&mut s, "inspect.section", json!({"plane": "XZ", "offset": 15, "hatch": false}));
    assert!(!s.section_hatch && r["section"]["hatch"] == false, "{r}");
    run(&mut s, "inspect.section", json!({"plane": "XZ", "offset": 15}));
    assert!(s.section_hatch);
    run(&mut s, "inspect.section", json!({"plane": {"origin": [0, 0, 5], "normal": [0, 0, 2]}, "flip": true}));
    let (o, n) = only_cut(&s);
    assert!((o.z - 5.0).abs() < 1e-12 && (n.z + 1.0).abs() < 1e-12);
    assert!(s.execute("inspect.section", &json!({"plane": {"normal": [0, 0, 0]}})).is_err());
    run(&mut s, "inspect.section", json!({"clear": true}));
    assert!(s.section.is_empty());
    // XZ's normal is +Y: an offset moves the cut against it, to -Y, `at` places it at a world Y,
    // and the result says where the cut landed either way.
    let r = run(&mut s, "inspect.section", json!({"plane": "XZ", "offset": 10}));
    assert_eq!((r["section"]["axis"].as_str(), r["section"]["at"].as_f64()), (Some("Y"), Some(-10.0)), "{r}");
    for (plane, at, flip) in [("XZ", -282.5, false), ("XZ", 7.0, true), ("XY", 3.0, false), ("YZ", -4.0, true)] {
        let r = run(&mut s, "inspect.section", json!({"plane": plane, "at": at, "flip": flip}));
        assert_eq!(r["section"]["at"].as_f64(), Some(at), "{plane} {r}");
        let (o, _) = only_cut(&s);
        assert!(((o.x + o.y + o.z) - at).abs() < 1e-12, "{plane} {o:?}");
    }
    assert!(s.execute("inspect.section", &json!({"plane": "XZ", "at": 1, "offset": 1})).is_err());
    assert!(s.execute("inspect.section", &json!({"plane": {"normal": [0, 1, 0]}, "at": 1})).is_err());
    run(&mut s, "inspect.section", json!({"clear": true}));
    assert!(Arc::ptr_eq(&doc, &s.doc) && !s.is_dirty());
}

/// A section's distance is positive into the part: from a face's outward plane a positive
/// offset cuts more of the part away, a negative one moves the cut out of it, and Flip keeps the
/// plane where it is, hiding the other side.
#[test]
fn section_distance_is_positive_into_the_part() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let hidden = |s: &Session, p: Vec3| !s.section.iter().any(|c| c.keeps(p, 0.0));
    // The top face's outward plane (z 20, normal +Z): 5 mm in, the top 5 mm are cut away.
    let top = json!({"origin": [20, 15, 20], "normal": [0, 0, 1]});
    run(&mut s, "inspect.section", json!({"plane": top, "offset": 5}));
    let (o, n) = only_cut(&s);
    assert!((o.z - 15.0).abs() < 1e-12 && (n - Vec3::Z).len() < 1e-12, "{o:?} {n:?}");
    assert!(hidden(&s, Vec3::new(20.0, 15.0, 17.0)) && !hidden(&s, Vec3::new(20.0, 15.0, 13.0)));
    // Further in cuts more; negative moves the cut out, above the part.
    run(&mut s, "inspect.section", json!({"plane": top, "offset": 12}));
    assert!(hidden(&s, Vec3::new(20.0, 15.0, 10.0)));
    run(&mut s, "inspect.section", json!({"plane": top, "offset": -3}));
    assert!((only_cut(&s).0.z - 23.0).abs() < 1e-12 && !hidden(&s, Vec3::new(20.0, 15.0, 19.0)));
    // Flipped, the plane stays 5 mm in and the part below it is hidden.
    run(&mut s, "inspect.section", json!({"plane": top, "offset": 5, "flip": true}));
    let (o, n) = only_cut(&s);
    assert!((o.z - 15.0).abs() < 1e-12 && (n + Vec3::Z).len() < 1e-12, "{o:?} {n:?}");
    // A named plane: positive cuts more of what its normal points at away (XY hides +Z).
    run(&mut s, "inspect.section", json!({"plane": "XY", "offset": 4}));
    assert!((only_cut(&s).0.z + 4.0).abs() < 1e-12 && hidden(&s, Vec3::new(1.0, 1.0, -2.0)));
    // `at` is a world coordinate either way.
    let r = run(&mut s, "inspect.section", json!({"plane": "XY", "at": 4}));
    assert!((only_cut(&s).0.z - 4.0).abs() < 1e-12 && r["section"]["at"] == 4.0, "{r}");
}

/// In an inch design a section's bare `offset`, `at` and `slice` are inches, as a typed length
/// is everywhere else; a unit written out keeps its own.
#[test]
fn section_lengths_are_in_the_design_units() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    let r = run(&mut s, "inspect.section", json!({"plane": "XY", "at": 1}));
    assert!((only_cut(&s).0.z - 25.4).abs() < 1e-9 && r["section"]["at"] == 25.4, "{r}");
    run(&mut s, "inspect.section", json!({"plane": "XY", "offset": "2", "slice": 0.5}));
    assert!((only_cut(&s).0.z + 50.8).abs() < 1e-9, "{:?}", only_cut(&s));
    assert!((s.section_slices[&1] - 12.7).abs() < 1e-9, "{:?}", s.section_slices);
    run(&mut s, "inspect.section", json!({"plane": "XY", "at": "5 mm"}));
    assert!((only_cut(&s).0.z - 5.0).abs() < 1e-9, "{:?}", only_cut(&s));
}

/// Each plane of a section has its own flip: flipping one leaves the others as they are, and a
/// plane added at a face's outward plane cuts nothing more until it moves in, then cuts the
/// corner both planes hide.
#[test]
fn section_planes_flip_on_their_own() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let hidden = |s: &Session, p: [f64; 3]| !s.section.iter().any(|c| c.keeps(Vec3::new(p[0], p[1], p[2]), 0.0));
    // The front face (y 0, outward -Y) 10 mm in, then the end face (x 40, outward +X) added.
    let front = json!({"origin": [20, 0, 10], "normal": [0, -1, 0]});
    let end = json!({"origin": [40, 15, 10], "normal": [1, 0, 0]});
    run(&mut s, "inspect.section", json!({"plane": front, "offset": 10}));
    let r = run(&mut s, "inspect.section", json!({"plane": end, "add": true}));
    let id = r["section"]["id"].as_u64().unwrap();
    assert!(!hidden(&s, [39.0, 5.0, 10.0]), "at the face, the added plane hides nothing of the part");
    run(&mut s, "inspect.section", json!({"plane": end, "offset": 18, "replace": id}));
    assert!(hidden(&s, [30.0, 5.0, 10.0]), "the corner both planes hide is cut");
    assert!(!hidden(&s, [10.0, 5.0, 10.0]) && !hidden(&s, [30.0, 20.0, 10.0]), "nothing else is");
    let first = s.section[0];
    run(&mut s, "inspect.section", json!({"plane": end, "offset": 18, "flip": true, "replace": id}));
    assert_eq!(s.section[0], first, "the first plane keeps its side");
    assert!((s.section[1].normal + Vec3::X).len() < 1e-12 && (s.section[1].origin.x - 22.0).abs() < 1e-12, "{:?}", s.section[1]);
    assert!(hidden(&s, [10.0, 5.0, 10.0]) && !hidden(&s, [30.0, 5.0, 10.0]));
}

/// Every change to a section is one undo step, undone and redone like any other, and none
/// touches the design or marks it changed.
#[test]
fn section_changes_undo_and_redo() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    s.mark_saved();
    let doc = s.doc.clone();
    let mut states = vec![s.section_state()];
    for p in [
        json!({"plane": "XZ", "offset": -15}),
        json!({"plane": "YZ", "at": 20, "add": true}),
        json!({"plane": "YZ", "at": 25, "replace": 2}),
        json!({"plane": "YZ", "at": 25, "flip": true, "replace": 2}),
        json!({"hide": 1}),
        json!({"show": [1]}),
        json!({"folder": false}),
        json!({"hide": 2}),
        json!({"folder": true}),
        json!({"plane": "XZ", "offset": -15, "hatch": false, "replace": 1}),
        json!({"remove": 2}),
        json!({"plane": "XY", "add": true}),
        json!({"clear": true}),
    ] {
        let steps = s.undo.len();
        run(&mut s, "inspect.section", p.clone());
        assert_eq!(s.undo.len(), steps + 1, "one step: {p}");
        assert_eq!(s.undo.last().map(|u| u.label.as_str()), Some("Section Analysis"));
        states.push(s.section_state());
    }
    assert!(states.windows(2).all(|w| w[0] != w[1]), "every step changed the section");
    for want in states.iter().rev().skip(1) {
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(&s.section_state(), want);
    }
    for want in states.iter().skip(1) {
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(&s.section_state(), want);
    }
    assert!(Arc::ptr_eq(&doc, &s.doc) && !s.is_dirty(), "the design is untouched");
    // A refused change and one that changes nothing take no step.
    let steps = s.undo.len();
    assert!(s.execute("inspect.section", &json!({"remove": 7})).is_err());
    run(&mut s, "inspect.section", json!({"clear": true}));
    assert_eq!(s.undo.len(), steps);
    // Undoing a modelling step leaves the section as it is now.
    run(&mut s, "inspect.section", json!({"plane": "XZ", "offset": -15}));
    let cut = s.section_state();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0]}));
    run(&mut s, "inspect.section", json!({"hide": 1}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.section_state(), cut);
    run(&mut s, "edit.undo", json!({}));
    assert!(Arc::ptr_eq(&doc, &s.doc) && s.section_state() == cut, "the box undone, the section kept");
    // A checkpoint brings back the section with the history that matches it.
    let steps = s.undo.len();
    let id = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    run(&mut s, "inspect.section", json!({"plane": "XY", "at": 5, "add": true}));
    run(&mut s, "inspect.section", json!({"hide": 1}));
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": id}));
    assert_eq!((s.section_state(), s.undo.len()), (cut.clone(), steps));
    let id = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    run(&mut s, "inspect.section", json!({"clear": true}));
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": id}));
    assert_eq!(s.section_state(), cut);
}

/// A section changed while Edit Sketch is open stays undoable once the sketch is finished: the
/// one Edit Sketch step brings it back, alone or with the sketch's own changes.
#[test]
fn a_section_changed_inside_edit_sketch_is_undone_with_its_step() {
    for drawn in [false, true] {
        let mut s = Session::default();
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10}));
        let (doc, before, steps) = (s.doc.to_json(), s.section_state(), s.undo.len());
        run(&mut s, "sketch.edit", json!({"sketch": sketch, "restore_marker": null}));
        run(&mut s, "inspect.section", json!({"plane": "XZ", "offset": -15}));
        if drawn {
            run(&mut s, "sketch.line", json!({"points": [[0, 40], [10, 40]]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let cut = s.section_state();
        assert_ne!(cut, before, "drawn={drawn}");
        assert_eq!(s.undo.len(), steps + 1, "drawn={drawn}: one Edit Sketch step");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!((s.section_state(), s.doc.to_json()), (before, doc), "drawn={drawn}: the section is back");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.section_state(), cut, "drawn={drawn}");
    }
}

/// A section of several planes: `add` puts a plane beside the others (or starts the section),
/// `remove` takes one out by its id, the last one turning the section off, and a plane without
/// `add` replaces them all, as one plane always did. None of it touches the design.
#[test]
fn section_analysis_with_several_planes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let doc = s.doc.clone();
    let r = run(&mut s, "inspect.section", json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}, "add": true}));
    assert_eq!((r["section"]["id"].as_u64(), r["planes"].as_array().map(Vec::len)), (Some(1), Some(1)), "{r}");
    let r = run(&mut s, "inspect.section", json!({"plane": "YZ", "at": 20, "flip": true, "add": true, "hatch": false}));
    assert_eq!((r["section"]["id"].as_u64(), r["section"]["axis"].as_str(), r["section"]["at"].as_f64()), (Some(2), Some("X"), Some(20.0)), "{r}");
    assert_eq!(r["planes"][0]["normal"], json!([0.0, -1.0, 0.0]), "{r}");
    assert_eq!(r["planes"][1]["normal"], json!([-1.0, 0.0, 0.0]), "{r}");
    assert!(!s.section_hatch, "`hatch` applies to the whole section");
    // Each plane hides its own side (y < 15, x < 20): a quarter of the box is kept.
    let kept = |s: &Session, p: Vec3| s.section.iter().all(|c| c.keeps(p, 0.0));
    assert!(kept(&s, Vec3::new(30.0, 20.0, 10.0)));
    for p in [Vec3::new(10.0, 5.0, 10.0), Vec3::new(10.0, 20.0, 10.0), Vec3::new(30.0, 5.0, 10.0)] {
        assert!(!kept(&s, p), "{p:?}");
    }
    // Adding keeps the hatch unless it is given.
    run(&mut s, "inspect.section", json!({"plane": "XY", "at": 18, "add": true}));
    assert!(!s.section_hatch && s.section.len() == 3);
    // The same plane twice is refused, and so is a seventh plane.
    let twice = s.execute("inspect.section", &json!({"plane": "XY", "at": 18, "add": true})).unwrap_err();
    assert!(twice.to_string().contains("already cuts with this plane"), "{twice}");
    for z in [1, 2, 3] {
        run(&mut s, "inspect.section", json!({"plane": {"origin": [0, 0, z], "normal": [0, 0, -1]}, "add": true}));
    }
    assert_eq!(s.section.len(), crate::view::MAX_SECTION_PLANES);
    let full = s.execute("inspect.section", &json!({"plane": "XY", "at": 4, "add": true})).unwrap_err();
    assert!(full.to_string().contains("at most 6 planes"), "{full}");
    assert_eq!(s.section.len(), 6);
    // Removing by id leaves the others, and their ids, as they were.
    let r = run(&mut s, "inspect.section", json!({"remove": 2}));
    let ids: Vec<u64> = s.section.iter().map(|c| c.id).collect();
    assert_eq!(ids, [1, 3, 4, 5, 6]);
    assert_eq!(r["planes"].as_array().map(Vec::len), Some(5), "{r}");
    // A new plane takes the id removed, so no two planes share a hatch (plane 7 had plane 1's).
    let r = run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 9, "add": true}));
    assert_eq!(r["section"]["id"].as_u64(), Some(2), "a new plane takes the lowest free id: {r}");
    let ids: Vec<u64> = s.section.iter().map(|c| c.id).collect();
    assert_eq!(ids, [1, 2, 3, 4, 5, 6]);
    let hatches: std::collections::BTreeSet<usize> = s.section.iter().map(SectionPlane::hatch).collect();
    assert_eq!(hatches.len(), 6, "each plane is hatched its own way: {hatches:?}");
    // Replace moves one plane in place: its id, its place in the list and the others stay.
    let r = run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 12, "replace": 3}));
    let ids: Vec<u64> = s.section.iter().map(|c| c.id).collect();
    assert_eq!((ids, r["section"]["id"].as_u64(), r["section"]["at"].as_f64()), (vec![1, 2, 3, 4, 5, 6], Some(3), Some(12.0)), "{r}");
    assert!((s.section[2].origin.y - 12.0).abs() < 1e-12 && (s.section[2].normal - Vec3::Y).len() < 1e-12, "{:?}", s.section[2]);
    assert!(!s.section_hatch, "replacing keeps the hatch unless it is given");
    let onto = s.execute("inspect.section", &json!({"plane": "XZ", "at": 9, "replace": 3})).unwrap_err();
    assert!(onto.to_string().contains("already cuts with this plane"), "onto another plane: {onto}");
    run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 12, "replace": 3}));
    // A plane without `add` replaces the section, as before.
    let r = run(&mut s, "inspect.section", json!({"plane": "XZ", "offset": 15}));
    assert_eq!((s.section.len(), r["section"]["id"].as_u64()), (1, Some(1)), "{r}");
    assert!(s.section_hatch, "a new section is hatched by default");
    // Removing the last plane turns the section off.
    let r = run(&mut s, "inspect.section", json!({"remove": 1}));
    assert!(s.section.is_empty() && r["section"].is_null() && r["planes"] == json!([]), "{r}");
    // Clear takes every plane.
    run(&mut s, "inspect.section", json!({"plane": "XZ", "add": true}));
    run(&mut s, "inspect.section", json!({"plane": "XY", "add": true}));
    let r = run(&mut s, "inspect.section", json!({"clear": true}));
    assert!(s.section.is_empty() && r["section"].is_null(), "{r}");
    assert!(Arc::ptr_eq(&doc, &s.doc));
}

/// A plane hidden with its eye stays in the section, cutting nothing, with its id: shown again
/// it cuts as before, it counts toward the six, and Edit (`replace`) on it shows it moved.
#[test]
fn section_planes_hide_and_show() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 15}));
    run(&mut s, "inspect.section", json!({"plane": "YZ", "at": 20, "add": true}));
    let both = s.section.clone();
    let r = run(&mut s, "inspect.section", json!({"hide": 1}));
    assert_eq!((s.section.iter().map(|c| c.id).collect::<Vec<_>>(), s.section_hidden.iter().map(|c| c.id).collect::<Vec<_>>()), (vec![2], vec![1]));
    assert_eq!((r["planes"][0]["hidden"].as_bool(), r["planes"][1]["hidden"].as_bool()), (Some(true), Some(false)), "{r}");
    let r = run(&mut s, "inspect.section", json!({"plane": "XY", "add": true}));
    assert_eq!(r["section"]["id"].as_u64(), Some(3), "a hidden plane keeps its id: {r}");
    let twice = s.execute("inspect.section", &json!({"plane": "XZ", "at": 15, "add": true})).unwrap_err();
    assert!(twice.to_string().contains("already cuts"), "{twice}");
    run(&mut s, "inspect.section", json!({"remove": 3}));
    run(&mut s, "inspect.section", json!({"show": 1}));
    assert!(s.section == both && s.section_hidden.is_empty(), "{:?}", s.section);
    run(&mut s, "inspect.section", json!({"hide": [1, 2]}));
    assert!(s.section.is_empty() && s.section_hidden.len() == 2, "every plane hidden: the view is whole");
    let r = run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 10, "replace": 1}));
    assert_eq!(r["section"]["id"].as_u64(), Some(1));
    assert!(s.section.len() == 1 && (s.section[0].origin.y - 10.0).abs() < 1e-12 && s.section_hidden.len() == 1, "moved and shown");
    for z in [1, 2, 3, 4] {
        run(&mut s, "inspect.section", json!({"plane": "XY", "at": z, "add": true}));
    }
    assert!(s.execute("inspect.section", &json!({"plane": "XY", "at": 5, "add": true})).is_err(), "six, the hidden one included");
    run(&mut s, "inspect.section", json!({"remove": 2}));
    assert!(s.section_hidden.is_empty());
    run(&mut s, "inspect.section", json!({"hide": 1}));
    run(&mut s, "inspect.section", json!({"plane": "XZ"}));
    assert!(s.section.len() == 1 && s.section_hidden.is_empty(), "a new section replaces hidden planes too");
    run(&mut s, "inspect.section", json!({"hide": 1}));
    run(&mut s, "inspect.section", json!({"clear": true}));
    assert!(s.section.is_empty() && s.section_hidden.is_empty());
}

/// A design keeps several named sections and switches between them; they are saved with the
/// design, and a design without any saves nothing for them (#20649).
#[test]
fn saved_sections_are_kept_switched_and_saved_with_the_design() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    assert!(s.execute("inspect.section.save", &json!({"name": "Nothing yet"})).is_err(), "no section to keep");
    assert!(!serde_json::to_string(&*s.doc).unwrap().contains("saved_sections"), "nothing saved, nothing written");
    run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 15}));
    assert_eq!(run(&mut s, "inspect.section.save", json!({"name": " Wall "}))["section"], "Wall");
    run(&mut s, "inspect.section", json!({"plane": "YZ", "at": 20, "hatch": false}));
    run(&mut s, "inspect.section.save", json!({"name": "End"}));
    let listed = run(&mut s, "inspect.section.list", json!({}));
    assert_eq!(listed["sections"].as_array().map(Vec::len), Some(2));
    assert_eq!(listed["shown"], "End");

    // Showing one puts its plane on show; undo brings the other back.
    let shown = run(&mut s, "inspect.section.show", json!({"section": "Wall"}));
    assert_eq!(shown["section"], "Wall");
    assert!(s.section.len() == 1 && (s.section[0].origin.y - 15.0).abs() < 1e-9 && s.section_hatch);
    assert_eq!(run(&mut s, "inspect.section.list", json!({}))["shown"], "Wall");
    run(&mut s, "inspect.section.show", json!({"section": "End"}));
    assert!(s.section.len() == 1 && (s.section[0].origin.x - 20.0).abs() < 1e-9 && !s.section_hatch);
    run(&mut s, "edit.undo", json!({}));
    assert!((s.section[0].origin.y - 15.0).abs() < 1e-9, "undo shows the earlier section again");

    // Bad names and unknown sections are refused and change nothing.
    assert!(s.execute("inspect.section.show", &json!({"section": "Missing"})).is_err());
    assert!(s.execute("inspect.section.save", &json!({"name": "  "})).is_err());
    assert!(s.execute("inspect.section.rename", &json!({"section": "Wall", "name": "End"})).is_err());
    run(&mut s, "inspect.section.rename", json!({"section": "Wall", "name": "Inner wall"}));

    // Saved and reopened, both are there and still show.
    let reopened: solidcraft_doc::Document = serde_json::from_str(&serde_json::to_string(&*s.doc).unwrap()).unwrap();
    assert_eq!(reopened.saved_sections.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Inner wall", "End"]);
    let mut again = Session::new(reopened);
    assert_eq!(run(&mut again, "inspect.section.list", json!({}))["shown"], Value::Null);
    run(&mut again, "inspect.section.show", json!({"section": "End"}));
    assert!((again.section[0].origin.x - 20.0).abs() < 1e-9);
    // #32599: a deleted section's plane leaves the section on show with it, and undo brings both
    // back; a plane on show that is no saved section's stays when a section not on show goes.
    run(&mut again, "inspect.section.delete", json!({"section": "End"}));
    assert!(again.section.is_empty() && again.section_cuts().is_empty(), "{:?}", again.section);
    run(&mut again, "edit.undo", json!({}));
    assert!(again.section.len() == 1 && again.doc.saved_sections.len() == 2, "{:?}", again.section);
    // A plane on show that is the saved one but for a rounding (1e-12 on its origin) goes too:
    // the browser shows it as the saved section's.
    let saved = again.doc.saved_sections.iter().find(|x| x.name == "End").unwrap().planes[0].clone();
    let nearly = [saved.origin.x + 1e-12, saved.origin.y, saved.origin.z];
    run(&mut again, "inspect.section", json!({"plane": {"origin": nearly, "normal": saved.normal}}));
    assert!(again.section.len() == 1 && again.section[0].origin.x != saved.origin.x, "{:?}", again.section);
    run(&mut again, "inspect.section.delete", json!({"section": "End"}));
    assert!(again.section.is_empty(), "{:?}", again.section);
    run(&mut again, "inspect.section", json!({"plane": "XY", "at": 5}));
    run(&mut again, "inspect.section.delete", json!({"section": "Inner wall"}));
    assert!(again.section.len() == 1 && (again.section[0].origin.z - 5.0).abs() < 1e-9, "{:?}", again.section);
    assert!(again.doc.saved_sections.is_empty());
    assert!(!serde_json::to_string(&*again.doc).unwrap().contains("saved_sections"));
}

/// Two cuts far from the origin that differ by 0.05 are told apart: only the one on show is shown.
#[test]
fn saved_sections_far_from_the_origin_are_told_apart() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "inspect.section", json!({"plane": {"origin": [100000000.0, 0.0, 0.0], "normal": [0.0, 0.0, 1.0]}}));
    run(&mut s, "inspect.section.save", json!({"name": "A"}));
    run(&mut s, "inspect.section", json!({"plane": {"origin": [100000000.0, 0.0, 0.05], "normal": [0.0, 0.0, 1.0]}}));
    run(&mut s, "inspect.section.save", json!({"name": "B"}));
    assert_eq!(run(&mut s, "inspect.section.list", json!({}))["shown"], "B");
    run(&mut s, "inspect.section.show", json!({"section": "A"}));
    assert_eq!(run(&mut s, "inspect.section.list", json!({}))["shown"], "A");
    run(&mut s, "inspect.section.show", json!({"section": "B"}));
    assert_eq!(run(&mut s, "inspect.section.list", json!({}))["shown"], "B");
}

/// A saved section from a damaged file is refused rather than shown.
#[test]
fn saved_section_with_a_bad_plane_is_not_shown() {
    let mut doc = solidcraft_doc::Document::new("Damaged");
    let plane = |id: u64, normal: cad_values::Vec3| solidcraft_doc::SavedSectionPlane {
        id,
        origin: cad_values::Vec3::ZERO,
        normal,
        hidden: false,
        slice: None,
    };
    for (name, planes) in [
        ("zero normal", vec![plane(1, cad_values::Vec3::ZERO)]),
        ("id zero", vec![plane(0, cad_values::Vec3::X)]),
        ("same id twice", vec![plane(1, cad_values::Vec3::X), plane(1, cad_values::Vec3::Y)]),
        ("too many", (1..=9).map(|i| plane(i, cad_values::Vec3::X)).collect()),
    ] {
        doc.saved_sections.push(solidcraft_doc::SavedSection { name: name.into(), planes, hatch: true });
    }
    let mut s = Session::new(doc);
    for name in ["zero normal", "id zero", "same id twice", "too many"] {
        assert!(s.execute("inspect.section.show", &json!({"section": name})).is_err(), "{name}");
        assert!(s.section.is_empty(), "{name}");
    }
}

/// The Analysis folder's eye: hiding it hides the planes on show and remembers them; a plane's
/// own eye meanwhile changes only whether it comes back; showing it, or a plane added or moved,
/// brings them back.
#[test]
fn section_folder_hides_and_shows_its_planes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let ids = |v: &[SectionPlane]| v.iter().map(|c| c.id).collect::<Vec<_>>();
    for p in [json!({"plane": "XZ", "at": 15}), json!({"plane": "YZ", "at": 20, "add": true}), json!({"plane": "XY", "at": 5, "add": true})] {
        run(&mut s, "inspect.section", p);
    }
    run(&mut s, "inspect.section", json!({"hide": 3}));
    let r = run(&mut s, "inspect.section", json!({"folder": false}));
    assert_eq!((ids(&s.section), s.section_folder.clone()), (vec![], Some(vec![1, 2])));
    assert_eq!(r["folder"], json!([1, 2]));
    run(&mut s, "inspect.section", json!({"hide": 1}));
    run(&mut s, "inspect.section", json!({"show": 3}));
    assert_eq!((ids(&s.section), s.section_folder.clone()), (vec![], Some(vec![2, 3])), "only what comes back changes");
    run(&mut s, "inspect.section", json!({"folder": true}));
    assert_eq!((ids(&s.section), ids(&s.section_hidden), s.section_folder.clone()), (vec![2, 3], vec![1], None));
    // A plane added while the folder is hidden shows it, with the planes it hid.
    run(&mut s, "inspect.section", json!({"folder": false}));
    run(&mut s, "inspect.section", json!({"plane": "XY", "at": 2, "add": true}));
    assert_eq!((ids(&s.section), ids(&s.section_hidden), s.section_folder.clone()), (vec![2, 3, 4], vec![1], None));
    // Undo and redo bring the folder back as it was.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((ids(&s.section), s.section_folder.clone()), (vec![], Some(vec![2, 3])));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.section_folder, None);
    // Removing a plane it hid, or the last plane, forgets it.
    run(&mut s, "inspect.section", json!({"folder": false}));
    run(&mut s, "inspect.section", json!({"remove": 2}));
    assert_eq!(s.section_folder, Some(vec![3, 4]));
    run(&mut s, "inspect.section", json!({"clear": true}));
    assert_eq!(s.section_folder, None);
    assert!(s.execute("inspect.section", &json!({"folder": false, "hide": 1})).is_err());
    assert!(s.execute("inspect.section", &json!({"folder": "no"})).is_err());
    // A plane the hidden folder would bring back cuts nothing: adding it again shows the folder,
    // with it, and adds no plane (#29123). A plane hidden with its own eye is still refused.
    run(&mut s, "inspect.section", json!({"plane": "YZ", "offset": "0 mm"}));
    run(&mut s, "inspect.section", json!({"plane": "XY", "at": 7, "add": true}));
    run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 9, "add": true}));
    run(&mut s, "inspect.section", json!({"hide": 3}));
    run(&mut s, "inspect.section", json!({"folder": false}));
    assert_eq!((ids(&s.section), ids(&s.section_hidden), s.section_folder.clone()), (vec![], vec![1, 2, 3], Some(vec![1, 2])));
    let own_eye = s.execute("inspect.section", &json!({"plane": "XZ", "at": 9, "add": true})).unwrap_err();
    assert!(own_eye.to_string().contains("already cuts"), "{own_eye}");
    // A hatch given with it is the section's, as for a plane added (review of #29158).
    assert!(s.section_hatch);
    let r = run(&mut s, "inspect.section", json!({"plane": "YZ", "offset": "0 mm", "add": true, "hatch": false}));
    assert_eq!((ids(&s.section), ids(&s.section_hidden), s.section_folder.clone()), (vec![1, 2], vec![3], None));
    assert_eq!((s.section_hatch, r["section"]["hatch"].as_bool()), (false, Some(false)), "{r}");
    assert_eq!(
        (r["section"]["id"].as_u64(), r["section"]["axis"].as_str(), r["planes"].as_array().map(Vec::len)),
        (Some(1), Some("X"), Some(3)),
        "{r}"
    );
    assert_eq!(r["folder"], Value::Null, "{r}");
    let shown = s.execute("inspect.section", &json!({"plane": "YZ", "offset": "0 mm", "add": true})).unwrap_err();
    assert!(shown.to_string().contains("already cuts"), "on show, it does cut: {shown}");
}

/// `inspect.face_kernel_info` names the label the kernel stores a face on, its surface data, the
/// curves its edges lie on, its exact area, and the feature that made it with that feature's build
/// time; a face or body that is not there is refused.
#[test]
fn face_kernel_info_names_a_face_s_kind_data_and_the_feature_that_made_it() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 12, "body_name": "Rod"}));
    let faces = run(&mut s, "model.faces", json!({"body": "Rod"}));
    let faces = faces["faces"].as_array().unwrap();
    let index = |kind: &str| faces.iter().find(|f| f["surface_type"] == kind).and_then(|f| f["index"].as_u64()).unwrap();
    let wall = run(&mut s, "inspect.face_kernel_info", json!({"body": "Rod", "face": index("cylinder")}));
    assert_eq!(wall["kind"], "cylinder");
    assert!((wall["cylinder"]["radius"].as_f64().unwrap() - 5.0).abs() < 1e-9, "{wall}");
    let area = 2.0 * std::f64::consts::PI * 5.0 * 12.0;
    assert!((wall["area"].as_f64().unwrap() - area).abs() < 1e-6, "{wall}");
    assert!(wall["edge_curves"].as_array().unwrap().iter().any(|c| c["curve"] == "circle"), "{wall}");
    assert!(wall["loops"].as_u64().unwrap() >= 1 && wall["edges"].as_u64().unwrap() >= 2, "{wall}");
    assert!(wall["tolerance"].as_f64().is_some_and(|t| t > 0.0), "{wall}");
    let made = &wall["made_by"];
    assert_eq!(made["id"], wall["body_built_by"]["id"], "one feature made the body and the wall: {wall}");
    assert!(made["name"].as_str().is_some_and(|n| !n.is_empty()) && made["ms"].as_f64().is_some_and(|ms| ms >= 0.0), "{wall}");
    let cap = run(&mut s, "inspect.face_kernel_info", json!({"body": "Rod", "face": index("plane")}));
    assert_eq!(cap["kind"], "plane");
    assert!(cap.get("cylinder").is_none() && cap.get("net").is_none(), "{cap}");
    assert!((cap["area"].as_f64().unwrap() - std::f64::consts::PI * 25.0).abs() < 1e-6, "{cap}");
    assert!(s.execute("inspect.face_kernel_info", &json!({"body": "Rod", "face": faces.len()})).is_err());
    assert!(s.execute("inspect.face_kernel_info", &json!({"body": "Nothing", "face": 0})).is_err());
    assert!(s.execute("inspect.face_kernel_info", &json!({"body": "Rod", "face": -1})).is_err());
}

/// Switching linked views restores every section plane, its hidden-folder state and hatch,
/// without turning a passive paint swap into a model, history or display edit.
#[test]
fn inspect_snapshots_keep_independent_multi_plane_sections_without_refreshing_display() {
    let mut s = Session::default();
    for params in [
        json!({"plane": "XZ", "at": 15, "hatch": false}),
        json!({"plane": "YZ", "at": 20, "add": true}),
        json!({"plane": "XY", "at": 5, "add": true}),
        json!({"hide": 3}),
        json!({"folder": false}),
    ] {
        run(&mut s, "inspect.section", params);
    }
    s.colored_components = Some(());
    let hidden_section = s.section_state();
    assert!(hidden_section.planes.is_empty());
    assert_eq!(hidden_section.hidden.len(), 3);
    assert_eq!(hidden_section.folder, Some(vec![1, 2]));
    assert!(!hidden_section.hatch);
    let hidden_view = s.inspect();

    for params in [
        json!({"plane": "XZ", "at": -7, "hatch": true}),
        json!({"plane": "YZ", "at": 11, "add": true}),
        json!({"plane": "XY", "at": 2, "add": true}),
        json!({"hide": 2}),
    ] {
        run(&mut s, "inspect.section", params);
    }
    s.colored_components = None;
    let shown_section = s.section_state();
    assert_eq!((shown_section.planes.len(), shown_section.hidden.len()), (2, 1));
    assert_eq!(shown_section.folder, None);
    assert!(shown_section.hatch);
    let shown_view = s.inspect();
    let doc = s.doc.clone();
    let world = s.model.state();
    let unchanged = (s.revision, s.visibility_revision, s.undo.len(), s.redo.len());
    for _ in 0..3 {
        s.set_inspect(hidden_view.clone());
        assert_eq!(s.section_state(), hidden_section);
        assert_eq!(s.inspect(), hidden_view);
        s.set_inspect(shown_view.clone());
        assert_eq!(s.section_state(), shown_section);
        assert_eq!(s.inspect(), shown_view);
        assert!(std::sync::Arc::ptr_eq(&s.doc, &doc));
        assert!(std::sync::Arc::ptr_eq(&s.model.state(), &world));
        assert_eq!((s.revision, s.visibility_revision, s.undo.len(), s.redo.len()), unchanged);
    }
}

/// Hostile `inspect.section` parameters are refused and leave the section as it was.
#[test]
fn section_analysis_refuses_hostile_params() {
    let mut s = Session::default();
    run(&mut s, "inspect.section", json!({"plane": "XZ", "offset": 5}));
    let before = s.section.clone();
    for p in [
        json!({"remove": 9}),
        json!({"remove": -1}),
        json!({"remove": 1.5}),
        json!({"remove": "1"}),
        json!({"remove": 1, "plane": "XY"}),
        json!({"remove": 1, "add": true}),
        json!({"plane": "XY", "replace": 9}),
        json!({"plane": "XY", "replace": -1}),
        json!({"plane": "XY", "replace": "1"}),
        json!({"plane": "XY", "replace": 1, "add": true}),
        json!({"plane": "XY", "replace": 1, "remove": 1}),
        json!({"replace": 1}),
        json!({"plane": {"origin": [0, 0, 0], "normal": [1e308, 1e308, 1e308]}, "replace": 1}),
        json!({"plane": "XY", "add": "yes"}),
        json!({"plane": "XY", "add": 1}),
        json!({"plane": {"origin": [0, 0, 0], "normal": [1e308, 1e308, 1e308]}, "add": true}),
        json!({"plane": {"origin": "here", "normal": [1, 0, 0]}, "add": true}),
        json!({"plane": {"origin": [0, 0, 0], "normal": [0, 0, 0]}, "add": true}),
        json!({"plane": null, "add": true}),
        json!({"add": true}),
        json!({"plane": [1, 2, 3], "add": true}),
        json!({"hide": 9}),
        json!({"hide": [1, 9]}),
        json!({"hide": "1"}),
        json!({"hide": -1}),
        json!({"hide": [1.5]}),
        json!({"show": {"id": 1}}),
        json!({"hide": 1, "show": 1}),
        json!({"hide": 1, "plane": "XY"}),
        json!({"hide": 1, "add": true}),
        json!({"show": 1, "remove": 1}),
        json!({"show": 1, "replace": 1}),
    ] {
        assert!(s.execute("inspect.section", &p).is_err(), "{p}");
        assert_eq!(s.section, before, "{p}");
    }
}

/// A section index finds the same cut segments, in the same order and to the bit, as cutting
/// every triangle: one index for every normal (tilting a Section Analysis turns it every frame,
/// #10373), axis and tilted, cuts through vertices, at the ends and beyond the part, and a
/// triangle with a corner that is not a number.
#[test]
fn section_index_cuts_like_every_triangle() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 12, "height": 30}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 8, "operation": "join"}));
    let st = s.model.state();
    let m = st.bodies.first().unwrap().mesh();
    assert!(m.triangles.len() > 64, "enough triangles for several cells: {}", m.triangles.len());
    let bits = |v: Vec<(Vec3, Vec3)>| v.iter().flat_map(|(a, b)| [a.x, a.y, a.z, b.x, b.y, b.z].map(f64::to_bits)).collect::<Vec<_>>();
    let mut hostile = (*m).clone();
    hostile.positions.push(Vec3::new(f64::NAN, 0.0, 0.0));
    let nan = u32::try_from(hostile.positions.len() - 1).unwrap();
    hostile.triangles.extend([[0, 1, nan], [0, 1, u32::MAX]]);
    for m in [&*m, &hostile] {
        let index = view::SectionIndex::new(m);
        let mut normals = vec![Vec3::Z, -Vec3::Y, Vec3::new(1.0, 2.0, 3.0).normalized().unwrap(), Vec3::new(-0.3, 0.1, 0.9).normalized().unwrap()];
        // A tilt drag: the normal turns a little every frame.
        normals.extend((0..30).map(|k| {
            let a = (5.0 + 3.0 * k as f64).to_radians();
            Vec3::new(0.1, a.det_sin(), a.det_cos()).normalized().unwrap()
        }));
        for n in normals {
            let heights: Vec<f64> = m.positions.iter().map(|p| n.dot(*p)).filter(|h| h.is_finite()).collect();
            let (lo, hi) = heights.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), h| (a.min(*h), b.max(*h)));
            let mut cuts: Vec<f64> = (0..=40).map(|k| lo - 1.0 + (hi - lo + 2.0) * k as f64 / 40.0).collect();
            cuts.extend(heights.iter().step_by(7).copied());
            cuts.extend([lo, hi]);
            for at in cuts {
                let o = n * at;
                assert_eq!(bits(index.segments(m, o, n)), bits(view::section_segments(m, o, n)), "{n:?} at {at}");
            }
        }
    }
}

/// Where two planes' cut faces meet inside the body, the picture draws the line between them,
/// as wide as the cut outline: along the line the planes cross on, only through the material
/// and where every other plane keeps it. A third plane shortens it and meets both cuts; planes
/// crossing outside the body draw none.
#[test]
fn section_creases_are_drawn_where_two_cuts_meet() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "inspect.section", json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}}));
    run(&mut s, "inspect.section", json!({"plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}, "add": true}));
    // How much of the cut-width lines lies along `a`-`b`.
    let along = |s: &Session, a: Vec3, b: Vec3| -> f64 {
        let cam = view::home_camera(s).unwrap();
        let near = |p: Vec3| p.dist_to_segment(a, b) < 0.02;
        let lines = view::scene_with_section(s, &cam, &s.section).unwrap().lines;
        let on: Vec<&[Vec3]> = lines.iter().filter(|l| l.width == 1.6 && l.points.iter().all(|p| near(*p))).map(|l| &l.points[..]).collect();
        on.iter().flat_map(|p| p.windows(2)).map(|w| w[0].dist(w[1])).sum()
    };
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    assert!((along(&s, v(20.0, 15.0, 0.0), v(20.0, 15.0, 20.0)) - 20.0).abs() < 0.05, "the two cuts' shared edge");
    run(&mut s, "inspect.section", json!({"plane": {"origin": [0, 0, 14], "normal": [0, 0, 1]}, "add": true}));
    for (a, b, length) in [
        (v(20.0, 15.0, 0.0), v(20.0, 15.0, 20.0), 14.0),
        (v(-5.0, 15.0, 14.0), v(25.0, 15.0, 14.0), 20.0),
        (v(20.0, 10.0, 14.0), v(20.0, 35.0, 14.0), 15.0),
    ] {
        let drawn = along(&s, a, b);
        assert!((drawn - length).abs() < 0.05, "{a:?} to {b:?}: {drawn} mm drawn, {length} mm wanted");
    }
    run(&mut s, "inspect.section", json!({"plane": {"origin": [0, -5, 0], "normal": [0, -1, 0]}}));
    run(&mut s, "inspect.section", json!({"plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}, "add": true}));
    assert_eq!(along(&s, v(20.0, -5.0, -10.0), v(20.0, -5.0, 30.0)), 0.0, "no crease outside the body");
    // Parallel planes have no line in common.
    let parallel = [Vec3::X, -Vec3::X].map(|normal| SectionPlane { id: 1, origin: Vec3::new(20.0, 0.0, 0.0), normal });
    let segments = view::section_segments(&s.model.state().bodies[0].mesh(), parallel[0].origin, parallel[0].normal);
    assert!(view::section_creases(&segments, &parallel, 0, 1e-3).is_empty());
}

/// Press Pull: positive pulls a face out, negative pushes it in (a cut), edges get a fillet.
#[test]
fn press_pull() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.press_pull", json!({"face": [20, 15, 20], "distance": 5}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 25.0) < 1e-6);
    run(&mut s, "solid.press_pull", json!({"face": [20, 15, 25], "distance": "-10"}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 15.0) < 1e-6);
    assert!(s.execute("solid.press_pull", &json!({"face": [20, 15, 15], "distance": 0})).is_err());
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.press_pull", json!({"edges": [[0, 0, 7]], "distance": 3}));
    assert!(rel(volume(&mut s), 24000.0 - (9.0 - PI * 9.0 / 4.0) * 20.0) < 2e-4);
}

/// Press Pull takes a distance typed as a formula (`=-w`, #4681) when it pushes a face in, as it
/// does when it pulls one out: the cut it makes reads the same expression without the `=`.
#[test]
fn press_pull_pushes_in_by_a_formula() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "4", "unit": "mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.press_pull", json!({"face": [20, 15, 20], "distance": "=-w"}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 16.0) < 1e-6);
    run(&mut s, "solid.press_pull", json!({"face": [20, 15, 16], "distance": "= w / 2"}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 18.0) < 1e-6);
}

/// A sketch pasted from another design into a component takes a number when that component has
/// a sketch of the name in other letter case. Only the root component was looked at.
#[test]
fn a_sketch_pasted_into_a_component_skips_a_name_it_has_in_other_case() {
    let mut source = Session::default();
    run(&mut source, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut source, "sketch.rectangle.two_point", json!({"p0": [0.0, 0.0], "p1": [10.0, 5.0]}));
    run(&mut source, "sketch.finish", json!({}));
    run(&mut source, "timeline.copy", json!({"features": ["Outline"]}));
    let mut s = Session { foreign_copy: source.foreign_copy.clone(), ..Default::default() };
    run(&mut s, "component.create", json!({"name": "A"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "outline"}));
    run(&mut s, "sketch.finish", json!({}));
    let out = run(&mut s, "timeline.paste", json!({"from_design": true, "component": "A"}));
    assert_eq!(out["pasted"][0]["name"], "Outline (2)", "{out}");
}

/// Press Pull picks cut or join from the distance as the extrude reads it. In an inch design
/// `=1-w` with `w` = 10 mm is 15.4 mm out; it was read as 9 mm in and cut.
#[test]
fn press_pull_reads_a_formula_in_the_designs_units() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm", "unit": "mm"}));
    run(&mut s, "solid.box", json!({"length": "40 mm", "width": "30 mm", "height": "20 mm"}));
    run(&mut s, "solid.press_pull", json!({"face": [20, 15, 20], "distance": "=1-w"}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 35.4) < 1e-6);
}

/// Press Pull on a blend keeps the stored radius in millimetres when the distance is a formula
/// without a unit. After a switch to inches a stored `4` became 4 in.
#[test]
fn press_pull_on_a_blend_keeps_its_stored_radius_in_millimetres() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "1", "unit": ""}));
    run(&mut s, "solid.box", json!({"length": 400, "width": 300, "height": 200}));
    let id = run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 100]], "radius": 4}))["feature"].as_u64().unwrap();
    run(&mut s, "document.units", json!({"units": "in"}));
    let off = 4.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let out = run(&mut s, "solid.press_pull", json!({"face": [off, off, 100], "distance": "=w"}));
    let radius = out["radius"].as_str().unwrap();
    let mm = Document::eval_as_features(&s.doc.evaluation_values(), radius, solidcraft_doc::expr::Kind::Length).unwrap();
    assert!((mm - 29.4).abs() < 1e-9, "{radius} = {mm}");
    assert_eq!(s.model.result(id).and_then(|r| r.error.clone()), None);
}

/// Press Pull on a face of a fillet with a radius per edge changes those radii. It set only
/// `radius`, which such a fillet is not built from, and reported success.
#[test]
fn press_pull_on_a_fillet_with_a_radius_per_edge_changes_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "3 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    // The two top edges along X, each at its own radius.
    let edges = json!([[20, 0, 10], [20, 30, 10]]);
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 1, "edge_radii": [1, "w"], "tangent_chain": false, "name": "Round"}));
    let left = |a: f64, b: f64| 12000.0 - (1.0 - PI / 4.0) * (a * a + b * b) * 40.0;
    assert!(rel(volume(&mut s), left(1.0, 3.0)) < 1e-6, "{}", volume(&mut s));
    // The middle of each round, `a` the first's radius and `b` the second's.
    let at = |y: f64, r: f64| {
        let off = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        json!([20.0, (y - off).abs(), 10.0 - off])
    };
    // Only the pressed round grows.
    let out = run(&mut s, "solid.press_pull", json!({"face": at(30.0, 3.0), "distance": 1}));
    assert_eq!(out["edited"], "Round", "{out}");
    assert!(rel(volume(&mut s), left(1.0, 4.0)) < 1e-6, "{}", volume(&mut s));
    let radius = out["radius"].as_str().unwrap();
    let mm = Document::eval_as_features(&s.doc.evaluation_values(), radius, solidcraft_doc::expr::Kind::Length).unwrap();
    assert!((mm - 4.0).abs() < 1e-9, "the changed radius: {radius}");
    run(&mut s, "solid.press_pull", json!({"face": at(0.0, 1.0), "distance": 1}));
    assert!(rel(volume(&mut s), left(2.0, 4.0)) < 1e-6, "{}", volume(&mut s));
    // A radius given by a parameter still follows it.
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "4 mm"}));
    assert!(rel(volume(&mut s), left(2.0, 5.0)) < 1e-6, "{}", volume(&mut s));
    // Too far in: refused, the fillet as it was.
    assert!(s.execute("solid.press_pull", &json!({"face": at(0.0, 2.0), "distance": -3})).is_err());
    assert!(rel(volume(&mut s), left(2.0, 5.0)) < 1e-6, "{}", volume(&mut s));
    // Edges that meet at corners, all round the top: each round is still told apart, though
    // rounds blended together share a name.
    let off = 1.0 - std::f64::consts::FRAC_1_SQRT_2;
    let rounds: [fn(f64) -> [f64; 3]; 4] =
        [|o| [20.0, o, 10.0 - o], |o| [40.0 - o, 15.0, 10.0 - o], |o| [20.0, 30.0 - o, 10.0 - o], |o| [o, 15.0, 10.0 - o]];
    for (pressed, at) in rounds.iter().enumerate() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
        let edges = json!([[20, 0, 10], [40, 15, 10], [20, 30, 10], [0, 15, 10]]);
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 1, "edge_radii": [1, 3, 2, 4], "tangent_chain": false}));
        let r = [1.0, 3.0, 2.0, 4.0][pressed];
        run(&mut s, "solid.press_pull", json!({"face": at(r * off), "distance": 0.5}));
        let solidcraft_doc::FeatureKind::Fillet { radius, edge_radii, .. } = &s.doc.features[1].kind else { panic!("a fillet") };
        let mm = |e: &solidcraft_doc::Expr| Document::eval_as_features(&s.doc.evaluation_values(), e, solidcraft_doc::expr::Kind::Length).unwrap();
        let mut want = vec![1.0, 3.0, 2.0, 4.0];
        want[pressed] += 0.5;
        assert_eq!(edge_radii.iter().map(mm).collect::<Vec<_>>(), want, "pressed {pressed}");
        assert_eq!(mm(radius), want[0], "pressed {pressed}");
    }
}

/// Press Pull on a vertex chamfer's face changes its distances. It was refused: "that face is not a
/// fillet's or a chamfer's".
#[test]
fn press_pull_on_a_vertex_chamfer_face_changes_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[40, 0, 20]], "distance": 6, "name": "Tip"}));
    let cut = |a: f64, b: f64, c: f64| 24000.0 - a * b * c / 6.0;
    assert!(rel(volume(&mut s), cut(6.0, 6.0, 6.0)) < 1e-6, "{}", volume(&mut s));
    let out = run(&mut s, "solid.press_pull", json!({"face": [38, 2, 18], "distance": 1}));
    assert_eq!(out["edited"], "Tip", "{out}");
    assert!(rel(volume(&mut s), cut(7.0, 7.0, 7.0)) < 1e-6, "{}", volume(&mut s));
    // Its own distance along each edge grows too.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[40, 0, 20]], "distance": 6, "distance2": 3, "distance3": "9 mm"}));
    let out = run(&mut s, "solid.press_pull", json!({"face": [38, 1, 17], "distance": -1}));
    assert!(out.get("edited").is_some(), "{out}");
    assert!(rel(volume(&mut s), cut(5.0, 2.0, 8.0)) < 1e-6, "{}", volume(&mut s));
}

/// Extruding a planar body face (press-pull style): the face boundary becomes a sketch profile.
#[test]
fn extrude_a_body_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.extrude", json!({"face": [20, 15, 20], "distance": 15, "operation": "join"}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 35.0) < 1e-6);
    assert!(s.active_sketch.is_none());
    // A face with a round hole: the hole stays open (a new body: joins of curved bodies on a
    // shared face are a kernel gap for now).
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "operation": "cut"}));
    let before = volume(&mut s);
    run(&mut s, "solid.extrude", json!({"face": [5, 5, 20], "distance": 10, "operation": "new"}));
    let v = volume(&mut s);
    assert!(rel(v - before, (1200.0 - PI * 25.0) * 10.0) < 1e-3, "{v} {before}");
    assert!(s.execute("solid.extrude", &json!({"face": [500, 5, 20], "distance": 10})).is_err());
}

/// Export 3MF; open and insert it as mesh bodies; mesh bodies move and export but refuse
/// solid features.
#[test]
fn threemf_export_open_insert() {
    let dir = std::env::temp_dir().join(format!("solidcraft-3mf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [100, 0, 0]}));
    let p = dir.join("Parts.3MF");
    run(&mut s, "file.export", json!({"path": p.to_string_lossy()}));
    let want = volume(&mut s);
    // With face tags it is still a 3MF any reader opens, with the same bodies.
    let tagged = dir.join("tagged.3mf");
    let r = run(&mut s, "file.export", json!({"path": tagged.to_string_lossy(), "format": "3mf-tagged"}));
    assert_eq!(r["format"], "ThreeMfTagged", "{r}");
    let mut t = Session::default();
    let r = run(&mut t, "doc.open", json!({"path": tagged.to_string_lossy()}));
    assert_eq!(r["bodies"].as_array().unwrap().len(), 2, "{r}");
    assert!(rel(volume(&mut t), want) < 2e-3, "{} vs {want}", volume(&mut t));

    let mut m = Session::default();
    let r = run(&mut m, "doc.open", json!({"path": p.to_string_lossy()}));
    assert_eq!(r["bodies"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(m.doc.features[0].kind.type_name(), "MeshFeature");
    assert!(rel(volume(&mut m), want) < 2e-3, "{} vs {want}", volume(&mut m));
    let meas = run(&mut m, "inspect.measure", json!({}));
    assert!(meas["bodies"][0]["face_types"]["mesh"].as_u64().unwrap() >= 12, "{meas}");
    let e = m.execute("solid.fillet", &json!({"edges": [[0, 0, 10]], "radius": 2})).unwrap_err().to_string();
    assert!(e.contains("mesh"), "{e}");
    assert!(m.execute("file.export", &json!({"path": dir.join("x.step").to_string_lossy()})).is_err());
    let stl = dir.join("again.stl");
    run(&mut m, "file.export", json!({"path": stl.to_string_lossy()}));

    // Insert the STL into the solid design; names stay unique.
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    assert_eq!(s.model.state().bodies.len(), 3);
    assert!(rel(volume(&mut s), 2.0 * want) < 2e-3);
    // A STEP of solids beside a mesh, hidden or not, writes the solids and names the mesh it
    // left out (#24825); in a design with components too, where it is a STEP assembly.
    let mesh = s.model.state().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).unwrap();
    run(&mut s, "browser.visibility", json!({"items": [mesh.clone()], "visible": false}));
    for assembly in [false, true] {
        if assembly {
            run(&mut s, "component.create", json!({"name": "Pin"}));
            run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10, "base": [5, 5, 5]}));
        }
        let out = dir.join(format!("mix-{assembly}.step"));
        let r = run(&mut s, "file.export", json!({"path": out.to_string_lossy()}));
        assert_eq!(r["skipped"], json!([mesh.clone()]), "{r}");
        let imp = solidcraft_kernel::step_import(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(imp.bodies.len(), if assembly { 3 } else { 2 }, "{r}");
    }
    assert!(s.execute("file.insert_mesh", &json!({"path": dir.join("x.step").to_string_lossy()})).is_err());
    // An STL's unit scales it to millimetres as it is read: inches are 25.4 mm each. 3MF states its own.
    let mut inch = Session::default();
    let r = run(&mut inch, "file.insert_mesh", json!({"path": stl.to_string_lossy(), "units": "in"}));
    assert_eq!(r["units"], "in", "{r}");
    assert!(rel(volume(&mut inch), want * 25.4f64.det_powi(3)) < 2e-3);
    for bad_units in [json!("furlong"), json!(7), json!("")] {
        assert!(inch.execute("file.insert_mesh", &json!({"path": stl.to_string_lossy(), "units": bad_units})).is_err());
    }
    assert!(inch.execute("file.insert_mesh", &json!({"path": p.to_string_lossy(), "units": "in"})).is_err());
    let junk = dir.join("junk.3mf");
    std::fs::write(&junk, b"PK\x03\x04 not really").unwrap();
    let before = s.doc.clone();
    assert!(s.execute("file.insert_mesh", &json!({"path": junk.to_string_lossy()})).is_err());
    assert!(s.execute("doc.open", &json!({"path": junk.to_string_lossy()})).is_err());
    assert_eq!(*s.doc, *before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A cube one unit across comes in as that unit in millimetres, for every unit: the sizes are
/// written out here, not read from the table that scales the file.
#[test]
fn stl_cube_of_one_unit_comes_in_as_that_many_millimetres() {
    let dir = std::env::temp_dir().join(format!("solidcraft-stl-units-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("one.stl");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
    run(&mut s, "file.save_mesh", json!({"path": stl.to_string_lossy()}));
    for (units, edge) in [("mm", 1.0_f64), ("cm", 10.0), ("m", 1000.0), ("in", 25.4), ("ft", 304.8)] {
        let mut t = Session::default();
        let r = run(&mut t, "file.insert_mesh", json!({"path": stl.to_string_lossy(), "units": units}));
        assert_eq!(r["units"], units, "{r}");
        let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &t.doc.features[0].kind else { panic!("{units}: not a mesh import") };
        for axis in 0..3 {
            let along: Vec<f64> = meshes[0].positions.chunks(3).map(|p| p[axis]).collect();
            let (lo, hi) = (along.iter().cloned().fold(f64::MAX, f64::min), along.iter().cloned().fold(f64::MIN, f64::max));
            assert!(((hi - lo) - edge).abs() <= edge * 1e-12, "{units}: edge {} along axis {axis}, want {edge}", hi - lo);
        }
        assert!(rel(volume(&mut t), edge.det_powi(3)) < 1e-9, "{units}: volume {}", volume(&mut t));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A unit given on import and a Scale feature after an import in millimetres make the same body,
/// within floating-point precision, for each unitless mesh format: STL, OBJ and PLY (with faces).
#[test]
fn a_unit_on_import_matches_importing_in_millimetres_then_scaling() {
    let dir = std::env::temp_dir().join(format!("solidcraft-unit-vs-scale-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A cube one unit across, as the three formats write it.
    let corners = [[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0], [0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]];
    let triangles =
        [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [3, 7, 6], [3, 6, 2], [0, 4, 7], [0, 7, 3], [1, 2, 6], [1, 6, 5]];
    let vertex = |i: usize| format!("{} {} {}", corners[i][0], corners[i][1], corners[i][2]);
    let mut stl = String::from("solid cube\n");
    for t in triangles {
        stl += "facet normal 0 0 0\nouter loop\n";
        for i in t {
            stl += &format!("vertex {}\n", vertex(i));
        }
        stl += "endloop\nendfacet\n";
    }
    stl += "endsolid cube\n";
    let mut obj = String::from("o Cube\n");
    for i in 0..8 {
        obj += &format!("v {}\n", vertex(i));
    }
    for t in triangles {
        obj += &format!("f {} {} {}\n", t[0] + 1, t[1] + 1, t[2] + 1);
    }
    let mut ply = String::from("ply\nformat ascii 1.0\nelement vertex 8\nproperty float x\nproperty float y\nproperty float z\n");
    ply += "element face 12\nproperty list uchar int vertex_indices\nend_header\n";
    for i in 0..8 {
        ply += &format!("{}\n", vertex(i));
    }
    for t in triangles {
        ply += &format!("3 {} {} {}\n", t[0], t[1], t[2]);
    }
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * b.abs().max(1.0);
    for (extension, text) in [("stl", stl), ("obj", obj), ("ply", ply)] {
        let path = dir.join(format!("cube.{extension}"));
        std::fs::write(&path, text).unwrap();
        for (units, mm) in [("mm", 1.0_f64), ("cm", 10.0), ("m", 1000.0), ("in", 25.4), ("ft", 304.8)] {
            let mut with_unit = Session::default();
            run(&mut with_unit, "file.insert_mesh", json!({"path": path.to_string_lossy(), "units": units}));
            let mut scaled = Session::default();
            let inserted = run(&mut scaled, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
            let body = inserted["bodies"][0].as_str().unwrap().to_string();
            run(&mut scaled, "solid.scale", json!({"bodies": [body], "factor": mm.to_string()}));
            let (a, b) = (with_unit.model.state().bodies[0].mesh().bounds(), scaled.model.state().bodies[0].mesh().bounds());
            let (a, b) = ([a.min.x, a.min.y, a.min.z, a.max.x, a.max.y, a.max.z], [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]);
            for (x, y) in a.into_iter().zip(b) {
                assert!(close(x, y), "{extension} {units}: bounds {a:?} against {b:?}");
            }
            let (va, vb) = (volume(&mut with_unit), volume(&mut scaled));
            assert!(rel(va, vb) < 1e-9, "{extension} {units}: volume {va} against {vb}");
            assert!(rel(va, mm.det_powi(3)) < 1e-9, "{extension} {units}: volume {va}, want {}", mm.det_powi(3));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #31568: a Hole at every point of a sketch (no `points` named, as the Hole window's All Sketch
/// Points sends it) on a sketch with only a line, whose ends are no hole sites, was refused with
/// "`points` must list 1…10000 sketch point ids", naming a list the caller never gave. The message
/// says the sketch has nothing to drill at. An explicit empty list is still refused as before, and
/// a sketch past the history marker or suppressed (not built, so its points are not read) says
/// which.
#[test]
fn a_hole_at_a_sketch_with_no_points_says_the_sketch_has_none() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [30, 20, 10]}, "name": "Lines"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [50, 10]]}));
    run(&mut s, "sketch.finish", json!({}));
    let hole = json!({"type": "drilled", "depth": "5 mm", "sketch": "Lines", "diameter": "6 mm"});
    let err = s.execute("solid.hole", &hole).unwrap_err().to_string();
    assert!(err.contains("the sketch has no points or circle centres to drill at"), "{err}");
    assert!(!err.contains("`points`"), "{err}");
    let mut listed = hole.clone();
    listed["points"] = json!([]);
    let err = s.execute("solid.hole", &listed).unwrap_err().to_string();
    assert!(err.contains("`points` must list 1…10000 sketch point ids"), "{err}");
    assert_eq!(s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Hole { .. })).count(), 0);
    // A sketch with a point but past the history marker is not built: it is not said to have none.
    run(&mut s, "sketch.edit", json!({"sketch": "Lines"}));
    run(&mut s, "sketch.point", json!({"point": [30, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    let err = s.execute("solid.hole", &hole).unwrap_err().to_string();
    assert!(err.contains("the sketch is past the history marker"), "{err}");
    run(&mut s, "timeline.rollback", json!({}));
    // A suppressed sketch is not built either, and is said to be suppressed, not past the marker.
    run(&mut s, "timeline.suppress", json!({"feature": "Lines", "suppressed": true}));
    let err = s.execute("solid.hole", &hole).unwrap_err().to_string();
    assert!(err.contains("the sketch is suppressed: unsuppress it"), "{err}");
    assert!(!err.contains("history marker"), "{err}");
    run(&mut s, "timeline.suppress", json!({"feature": "Lines", "suppressed": false}));
    s.execute("solid.hole", &hole).unwrap();
}

#[test]
fn holes_at_sketch_points_threads_and_components() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [30, 20, 10]}, "name": "HolePoints"}));
    let mut ids = Vec::new();
    for (k, (x, y)) in [(10.0, 10.0), (50.0, 10.0), (50.0, 30.0), (10.0, 30.0)].into_iter().enumerate() {
        let id = format!("h{k}");
        run(&mut s, "sketch.point", json!({ "point": [x, y], "id": id }));
        ids.push(id);
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "HolePoints", "points": ids, "diameter": 5, "thread": "M6", "name": "Holes"}));
    let v = volume(&mut s);
    assert!(rel(v, 60.0 * 40.0 * 10.0 - 4.0 * PI * 6.25 * 10.0) < 1e-3, "{v}");
    let t = run(&mut s, "model.threads", json!({}));
    let threads = t["threads"].as_array().unwrap();
    assert_eq!(threads.len(), 4, "{t}");
    assert_eq!(threads[0]["designation"], "M6");
    assert_eq!(threads[0]["internal"], true);
    // A cosmetic thread on a shaft; designation from its size.
    run(&mut s, "solid.cylinder", json!({"base": [100, 0, 0], "radius": 4, "height": 20, "name": "Shaft", "body_name": "Shaft"}));
    let th = run(&mut s, "solid.thread", json!({"face": [104, 0, 10], "length": 12, "from": [100, 0, 0]}));
    assert_eq!(th["thread"]["designation"], "M8", "{th}");
    assert!((th["thread"]["end"].as_f64().unwrap() - th["thread"]["start"].as_f64().unwrap() - 12.0).abs() < 1e-6, "{th}");
    assert!(s.execute("solid.thread", &json!({"face": [104, 0, 10], "designation": "M20"})).is_err());
    // Components: features made while one is active belong to it.
    let c = run(&mut s, "component.create", json!({"name": "Bracket"}));
    let cid = c["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [0, 60, 0], "length": 10, "width": 10, "height": 10, "name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let l = run(&mut s, "component.list", json!({}));
    let comps = l["components"].as_array().unwrap();
    let bracket = comps.iter().find(|x| x["id"] == cid).unwrap();
    assert_eq!(bracket["features"], json!(["Block"]), "{l}");
    assert_eq!(bracket["bodies"].as_array().map(|a| a.len()), Some(1), "{l}");
    let r = run(&mut s, "component.from_bodies", json!({"bodies": ["Shaft"]}));
    assert_eq!(r["components"].as_array().map(|a| a.len()), Some(1));
    // Saved and loaded with the components.
    let text = s.doc.to_json();
    let back = solidcraft_doc::Document::from_json(&text).unwrap();
    assert_eq!(back.components.len(), 2);
    let assigned = r["components"][0]["component"].as_u64().unwrap();
    let transfer = r["components"][0]["feature"].as_u64().unwrap();
    assert!(
        matches!(&back.feature(transfer).unwrap().kind, solidcraft_doc::FeatureKind::BodyTransfer { bodies, to, .. } if bodies == &["Shaft"] && *to == assigned)
    );
    let reopened = Session::new(back);
    assert_eq!(reopened.model.state().body("Shaft").unwrap().component, assigned);
    assert_eq!(reopened.world_state().unwrap().threads.len(), s.world_state().unwrap().threads.len());
}

#[test]
fn pipe_scale_offset_bounding_and_materials() {
    let mut s = Session::default();
    // Pipe along an L path (line, arc, line) on XZ.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [30, 10], "start": "l1.end", "end": [40, 10], "id": "a1"}));
    run(&mut s, "sketch.line", json!({"points": ["a1.end", [40, 40]], "ids": ["l2"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.pipe", json!({"path_sketch": "Path", "path": ["l1", "a1", "l2"], "diameter": 4, "wall": 1, "body_name": "Tube"}));
    let len = 30.0 + PI * 10.0 / 2.0 + 30.0;
    let v = volume(&mut s);
    assert!(rel(v, PI * (4.0 - 1.0) * len) < 2e-3, "{v} vs {}", PI * 3.0 * len);
    // Bounding solid around it; then scale a box and push one of its faces.
    run(&mut s, "solid.bounding_solid", json!({"bodies": ["Tube"], "margin": 1, "body_name": "Stock"}));
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["Stock"]}));
    let bb = &m["bodies"][0]["bbox"];
    assert!((bb["min"][1].as_f64().unwrap() + 3.0).abs() < 1e-6 && (bb["max"][1].as_f64().unwrap() - 41.0).abs() < 1e-6, "{bb}");
    // A margin per side (#17043): none at the bottom, more on top, one side set into the tube.
    let tube = run(&mut s, "inspect.measure", json!({"bodies": ["Tube"]}))["bodies"][0]["bbox"].clone();
    let at = |b: &Value, end: &str, axis: usize| b[end][axis].as_f64().unwrap();
    run(&mut s, "solid.bounding_solid", json!({"bodies": ["Tube"], "margin": 9, "margins": [1, 2, "-1 mm", 3, 0, "2 * 2"], "body_name": "Sided"}));
    let sided = run(&mut s, "inspect.measure", json!({"bodies": ["Sided"]}))["bodies"][0]["bbox"].clone();
    for (axis, lo, hi) in [(0, 1.0, 2.0), (1, -1.0, 3.0), (2, 0.0, 4.0)] {
        assert!((at(&tube, "min", axis) - lo - at(&sided, "min", axis)).abs() < 1e-6, "{axis}: {sided} around {tube}");
        assert!((at(&tube, "max", axis) + hi - at(&sided, "max", axis)).abs() < 1e-6, "{axis}: {sided} around {tube}");
    }
    let features = s.doc.features.len();
    for margins in [json!([1, 2, 3]), json!([0, 0, 0, 0, -50, -50])] {
        let refused = s.execute("solid.bounding_solid", &json!({"bodies": ["Tube"], "margins": margins}));
        assert!(refused.is_err() || s.model.results.last().is_some_and(|r| r.error.is_some()), "{margins}: {refused:?}");
        if refused.is_ok() {
            run(&mut s, "edit.undo", json!({}));
        }
    }
    assert_eq!(s.doc.features.len(), features);
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut s, "solid.scale", json!({"bodies": ["Cube"], "factor": 2, "origin": [100, 0, 0]}));
    let vc = run(&mut s, "inspect.measure", json!({"bodies": ["Cube"]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(vc, 8000.0) < 1e-9, "{vc}");
    run(&mut s, "solid.offset_face", json!({"faces": [[110, 10, 20]], "distance": 5}));
    let vc = run(&mut s, "inspect.measure", json!({"bodies": ["Cube"]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(vc, 20.0 * 20.0 * 25.0) < 1e-9, "{vc}");
    // Materials and mass.
    run(&mut s, "material.assign", json!({"bodies": ["Cube"], "material": "aluminum"}));
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["Cube"]}));
    assert!((m["bodies"][0]["mass_g"].as_f64().unwrap() - 10_000.0 * 2.7 / 1000.0).abs() < 1e-6, "{m}");
    assert_eq!(m["bodies"][0]["material"], "Aluminum");
    assert!(s.execute("material.assign", &json!({"bodies": ["Cube"], "material": "unobtainium"})).is_err());
}

/// #18344: a wall is a thickness. A user who wants a hollow pipe typed "hollow" into the Wall
/// field, and the refusal says what a wall is.
#[test]
fn a_pipe_wall_that_is_not_a_thickness_says_what_a_wall_is() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.pipe", &json!({"path_sketch": "Path", "path": ["l1"], "diameter": 8, "wall": "hollow"})).unwrap_err().to_string();
    assert!(e.contains("must be a thickness"), "{e}");
    assert!(!e.contains("unknown parameter"), "{e}");
}

/// A Bounding Solid of listed bodies (no `contents`), as every saved design has it, keeps the box
/// it always built: around the bodies' display meshes, not their exact bounds, so a design saved
/// before component envelopes rebuilds at the same size.
#[test]
fn a_bounding_solid_without_contents_keeps_its_mesh_bound_size() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 10, "body_name": "Rod"}));
    // Turned 7 degrees about Z, the rim's mesh points no longer reach the exact circle's extremes.
    run(&mut s, "solid.move", json!({"bodies": ["Rod"], "axis": [0, 0, 1], "angle": "7 deg"}));
    let st = s.model.state();
    let rod = st.body("Rod").unwrap();
    let (mesh, exact) = (rod.mesh().bounds(), rod.body.exact_bounds().unwrap());
    drop(st);
    assert!((exact.max.x - mesh.max.x).abs() > 1e-6 || (exact.max.y - mesh.max.y).abs() > 1e-6, "{mesh:?} vs {exact:?}");
    run(&mut s, "solid.bounding_solid", json!({"bodies": ["Rod"], "margin": 1, "body_name": "Stock"}));
    let stock = s.model.state().body("Stock").unwrap().body.exact_bounds().unwrap();
    for (got, want) in
        [(stock.min.x, mesh.min.x - 1.0), (stock.min.y, mesh.min.y - 1.0), (stock.max.x, mesh.max.x + 1.0), (stock.max.y, mesh.max.y + 1.0)]
    {
        assert!((got - want).abs() < 1e-9, "{stock:?} around mesh {mesh:?}");
    }
}

/// A component's envelope (`solid.bounding_solid` with `component`) bounds every body placed inside
/// it, its subcomponents' and each placement of a part placed twice, in its own frame: it moves
/// with the component and is built again when a part inside it moves.
#[test]
fn a_components_envelope_bounds_its_parts_where_they_are_placed() {
    let mut s = Session::default();
    let bought = run(&mut s, "component.create", json!({"name": "Bought", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
    let pin = run(&mut s, "component.create", json!({"name": "Pin"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 2, "width": 2, "height": 4, "body_name": "Peg"}));
    // The pin placed again 20 mm along X: only an occurrence, no body of its own in the model.
    let copy = run(&mut s, "occurrence.copy", json!({"component": pin, "translate": [20, 0, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let bounds = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Bought Envelope"]}));
        let bb = &m["bodies"][0]["bbox"];
        let v = |k: &str, i: usize| bb[k][i].as_f64().unwrap();
        [v("min", 0), v("min", 1), v("min", 2), v("max", 0), v("max", 1), v("max", 2)]
    };
    let close = |a: [f64; 6], b: [f64; 6]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-9);
    let out = run(&mut s, "solid.bounding_solid", json!({"component": "Bought", "body_name": "Bought Envelope"}));
    assert_eq!(out["created_bodies"], json!(["Bought Envelope"]), "{out}");
    let f = s.doc.features.last().unwrap();
    assert!(matches!(f.kind, solidcraft_doc::FeatureKind::BoundingSolid { contents: true, .. }) && f.component == bought);
    assert!(s.active_component == 0, "the active component is left as it was");
    let b = bounds(&mut s);
    assert!(close(b, [0.0, 0.0, 0.0, 22.0, 10.0, 14.0]), "{b:?}");
    // The whole component moves: the envelope goes with it.
    let occurrence = s.doc.occurrence_of(bought).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [100, 0, 0]}));
    let b = bounds(&mut s);
    assert!(close(b, [100.0, 0.0, 0.0, 122.0, 10.0, 14.0]), "{b:?}");
    // A part inside it moves: the envelope is built again around where it now stands.
    run(&mut s, "occurrence.move", json!({"occurrence": copy, "translate": [5, 0, 3]}));
    let b = bounds(&mut s);
    assert!(close(b, [100.0, 0.0, 0.0, 127.0, 10.0, 17.0]), "{b:?}");
    // It survives saving and opening, and `bodies` with `component` is refused.
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert!(matches!(back.features.last().unwrap().kind, solidcraft_doc::FeatureKind::BoundingSolid { contents: true, .. }));
    assert!(Session::new(back).model.state().body("Bought Envelope").is_some());
    let e = s.execute("solid.bounding_solid", &json!({"component": "Bought", "bodies": ["Plate"]})).unwrap_err().to_string();
    assert!(e.contains("not both"), "{e}");
    // A second envelope of the same component is refused: each would stand in for the other.
    let e = s.execute("solid.bounding_solid", &json!({"component": "Bought"})).unwrap_err().to_string();
    assert!(e.contains("already has an envelope"), "{e}");
    // A feature of the component that names no bodies works on its parts, never on its envelope.
    let volume = |s: &mut Session, b: &str| run(s, "inspect.measure", json!({"bodies": [b]}))["total"]["volume_mm3"].as_f64().unwrap();
    let envelope = volume(&mut s, "Bought Envelope");
    run(&mut s, "component.activate", json!({"component": "Bought"}));
    run(&mut s, "solid.box", json!({"corner": [108, 8, 8], "length": 4, "width": 4, "height": 4, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = volume(&mut s, "Plate");
    assert!((plate - 992.0).abs() < 1e-6, "the plate is cut: {plate}, envelope {envelope} -> {}", volume(&mut s, "Bought Envelope"));
    assert!((volume(&mut s, "Bought Envelope") - envelope).abs() < 1e-6, "the envelope is left alone");
    // A cut from the root, which has no body of its own, takes part in every body (`*`): the
    // parts, never the envelope.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [102, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "cut"}));
    assert_eq!(s.doc.features.last().unwrap().participants, vec!["*".to_string()]);
    let plate = volume(&mut s, "Plate");
    assert!((plate - 972.0).abs() < 1e-6, "the plate is cut from the root: {plate}");
    assert!((volume(&mut s, "Bought Envelope") - envelope).abs() < 1e-6, "the envelope is left alone by `*`");
}

/// An envelope smaller than its contents could miss a contact: a negative margin, single or for
/// one side, is refused for an envelope.
#[test]
fn an_envelope_refuses_a_negative_margin() {
    for margins in [json!({"margin": -1}), json!({"margins": [0, 0, 0, 0, "-0.5 mm", 0]})] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Bought"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let mut p = json!({"component": "Bought", "body_name": "Envelope"});
        p.as_object_mut().unwrap().extend(margins.as_object().unwrap().clone());
        let refused = s.execute("solid.bounding_solid", &p);
        assert!(
            refused.is_err() || s.model.results.last().is_some_and(|r| r.error.as_deref().is_some_and(|e| e.contains("negative"))),
            "{margins}: {refused:?}"
        );
        assert!(s.model.state().body("Envelope").is_none(), "{margins}");
    }
}

#[cfg(feature = "solidcore")]
/// A body stretched by a non-uniform `solid.scale` keeps its flat faces flat, so a boolean whose
/// tool crosses a stretched side wall comes out right (#14409). The faces used to become free-form
/// surfaces, and then a cylinder standing on the x side wall made the join and the cut fail SMLib's
/// check and the intersect silently return the whole cylinder segment, twice the volume.
#[test]
fn booleans_across_the_walls_of_a_non_uniformly_scaled_body() {
    let planes = |s: &Session, name: &str| {
        let st = s.model.state();
        let body = st.bodies.iter().find(|b| b.name == name).unwrap();
        body.body.record().faces.iter().all(|f| matches!(f.surface, solidcraft_kernel::api::record::brep::Surface::Plane { .. }))
    };
    let measured = |s: &mut Session, name: &str| run(s, "inspect.measure", json!({"bodies": [name]}))["total"]["volume_mm3"].as_f64().unwrap();
    // A 20 x 20 x 10 box scaled by [a, b, c], and a cylinder r5 from z = -5 to 35, its axis at
    // (x, 10 b): on the scaled box's x = 20 a wall for x = 20 a, through the middle for x = 10 a.
    let combined = |factors: [f64; 3], x: f64, operation: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "X"}));
        run(&mut s, "solid.scale", json!({"bodies": ["X"], "factors": factors}));
        assert!(planes(&s, "X"), "{factors:?}: the scaled box's faces are not all planes");
        let base = [x, 10.0 * factors[1], -5.0];
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 40, "base": base, "axis": "Z", "body_name": "Z"}));
        run(&mut s, "solid.combine", json!({"target": "X", "tools": ["Z"], "operation": operation}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{factors:?} {operation}: {:?}", s.model.results);
        let st = s.model.state();
        let body = st.bodies.iter().find(|b| b.name == "X").unwrap();
        assert!(body.body.validity().is_empty(), "{factors:?} {operation}: {:?}", body.body.validity());
        let faces = body.body.face_count();
        (measured(&mut s, "X"), faces)
    };
    // The cylinder through the middle crosses only the top and bottom.
    let (got, _) = combined([1.0, 1.0, 2.0], 10.0, "join");
    assert!(rel(got, 8000.0 + 500.0 * PI) < 1e-5, "{got}");
    for factors in [[1.0, 1.0, 0.5], [1.0, 1.0, 2.0], [2.0, 1.0, 1.0], [1.0, 2.0, 1.0], [2.0, 2.0, 1.0], [1.5, 1.5, 0.4], [1.5, 1.5, 1.0]] {
        let [a, b, c] = factors;
        let (stretched, cylinder, inside) = (4000.0 * a * b * c, 1000.0 * PI, 125.0 * PI * c);
        let x = 20.0 * a;
        let (got, _) = combined(factors, x, "join");
        assert!(rel(got, stretched + cylinder - inside) < 1e-5, "{factors:?} join: {got} vs {}", stretched + cylinder - inside);
        let (got, faces) = combined(factors, x, "intersect");
        assert!(rel(got, inside) < 1e-5, "{factors:?} intersect: {got} vs {inside}");
        // A flat side, the wall (one face or two, by where the cylinder's seams fall), top and
        // bottom; the whole cylinder segment that came out before had three.
        assert!(faces >= 4, "{factors:?} intersect: {faces} faces, the flat side is missing");
        let (got, _) = combined(factors, x, "cut");
        assert!(rel(got, stretched - inside) < 1e-5, "{factors:?} cut: {got} vs {}", stretched - inside);
    }
    // An L prism extruded 12 and scaled to 24 tall joins a cylinder as the same prism extruded 24.
    let l_prism = |distance: f64, factors: Option<[f64; 3]>| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 10], [10, 10], [10, 40], [0, 40]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "L", "distance": distance, "body_name": "X"}));
        if let Some(factors) = factors {
            run(&mut s, "solid.scale", json!({"bodies": ["X"], "factors": factors}));
            assert!(planes(&s, "X"), "the scaled L prism's faces are not all planes");
        }
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 30, "base": [8, 12, -5], "axis": "Z", "body_name": "Z"}));
        run(&mut s, "solid.combine", json!({"target": "X", "tools": ["Z"], "operation": "join"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "L prism {factors:?}: {:?}", s.model.results);
        measured(&mut s, "X")
    };
    let (scaled, built) = (l_prism(12.0, Some([1.0, 1.0, 2.0])), l_prism(24.0, None));
    assert!(rel(scaled, built) < 1e-6, "{scaled} vs {built}");
    assert!(scaled > 700.0 * 24.0, "{scaled}");
}

/// Regression: deleting a pipe's path sketch left the pipe in the timeline ("unknown sketch").
#[test]
fn deleting_a_path_sketch_deletes_its_pipe() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    let pipe = run(&mut s, "solid.pipe", json!({"path_sketch": "Path", "path": ["l1"], "diameter": 4}));
    let deps = run(&mut s, "timeline.dependents", json!({"feature": "Path"}));
    assert_eq!(deps["deleted_with_it"].as_array().map(Vec::len), Some(1), "{deps} (pipe {pipe})");
    let r = run(&mut s, "timeline.delete", json!({"features": ["Path"]}));
    assert_eq!(r["deleted"].as_array().map(Vec::len), Some(2), "{r}");
    assert!(s.doc.features.is_empty(), "{:?}", s.doc.features.iter().map(|f| &f.name).collect::<Vec<_>>());
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
}

/// #16084: a pipe follows a chain of a body's edges, as a sweep does. Along two edges of a
/// 40 x 20 x 10 block meeting square at its corner (40 along X, then 10 up Z) a 4 mm pipe is
/// pi * 2^2 * 50: the mitre at the corner adds as much as it takes. Its open ends are square to
/// the edges, at x = 0 and z = 10, and its mitred corner reaches 2 past the block's corner.
#[test]
fn a_pipe_follows_a_chain_of_a_bodys_edges() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.pipe", json!({"path_body": "Block", "path_edges": [[20, 0, 0], [40, 0, 5]], "diameter": 4, "body_name": "Tube"}));
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["Tube"]}));
    let v = m["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(v, PI * 4.0 * 50.0) < 1e-4, "{v} vs {}", PI * 200.0);
    let bb = &m["bodies"][0]["bbox"];
    let at = |k: &str, i: usize| bb[k][i].as_f64().unwrap();
    for (got, want) in
        [(at("min", 0), 0.0), (at("max", 0), 42.0), (at("min", 1), -2.0), (at("max", 1), 2.0), (at("min", 2), -2.0), (at("max", 2), 10.0)]
    {
        assert!((got - want).abs() < 1e-6, "{bb}");
    }
    // The path is saved as the body and its points, and comes back the same.
    let saved = s.doc.to_json();
    assert!(saved.contains("\"path_body\"") && saved.contains("\"path_edges\""), "{saved}");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    let v2 = run(&mut reopened, "inspect.measure", json!({"bodies": ["Tube"]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(v2, v) < 1e-9, "{v2} vs {v}");
}

/// #16084: a pipe round the closed circular edge of a cylinder is a torus: 2 pi^2 R r^2 with
/// R = 10 and r = 2. The pipe uses the cylinder, so deleting the cylinder would fail the pipe.
#[test]
fn a_pipe_round_a_closed_edge_is_a_torus() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 10, "height": 5, "body_name": "Can", "name": "Can"}));
    run(&mut s, "solid.pipe", json!({"path_body": "Can", "path_edges": [[10, 0, 5]], "diameter": 4, "body_name": "Ring"}));
    let v = run(&mut s, "inspect.measure", json!({"bodies": ["Ring"]}))["total"]["volume_mm3"].as_f64().unwrap();
    let want = 2.0 * PI * PI * 10.0 * 4.0;
    assert!(rel(v, want) < 1e-4, "{v} vs {want}");
    let deps = run(&mut s, "timeline.dependents", json!({"feature": "Can"}));
    assert_eq!(deps["would_fail"].as_array().map(Vec::len), Some(1), "{deps}");
}

/// #14418: a pipe of diameter 6 (A) and a sweep of a circle of radius 3 (B) along one 90 degree
/// arc of radius 20 are one body, pi 3^2 (20 pi / 2) = 90 pi^2 = 888.2644 mm^3 of three faces,
/// three edges and two vertices. So their intersection and their join are that body, and A cut
/// by B (B kept) leaves nothing of A: only B is left, the same body. With the path on XZ (the
/// issue's script) the intersection was refused ("Face Loop has bad orientation", later "Edge
/// endpoints within face domain"); on XY (its control) it worked and still does.
#[test]
fn a_pipe_intersected_with_a_sweep_of_the_same_arc_on_xz_or_xy_is_the_body_itself() {
    let script = |path_y: [i32; 3], prof_x: [i32; 3], prof_y: [i32; 3], operation: &str| {
        json!({"commands": [
            {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": path_y}, "name": "Path"}},
            {"command": "sketch.arc.center_point", "params": {"center": [0, 20], "start": [0, 0], "sweep": 90}},
            {"command": "sketch.finish", "params": {}},
            {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 0], "x_dir": prof_x, "y_dir": prof_y}, "name": "Prof"}},
            {"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 3}},
            {"command": "sketch.finish", "params": {}},
            {"command": "solid.pipe", "params": {"path_sketch": "Path", "path": ["a1"], "diameter": 6, "body_name": "A"}},
            {"command": "solid.sweep", "params": {"sketch": "Prof", "path_sketch": "Path", "path": ["a1"], "body_name": "B"}},
            {"command": "solid.combine", "params": {"target": "A", "tools": ["B"], "operation": operation, "keep_tools": operation == "cut"}}
        ]})
    };
    let want = 90.0 * PI * PI;
    for (what, path_y, prof_x, prof_y) in
        [("XZ (the issue)", [0, 0, 1], [0, 0, 1], [0, -1, 0]), ("XY (its control)", [0, 1, 0], [0, 1, 0], [0, 0, 1])]
    {
        for (operation, left) in [("intersect", "A"), ("join", "A"), ("cut", "B")] {
            let what = format!("{what}, {operation}");
            let mut s = Session::default();
            s.run_script(&script(path_y, prof_x, prof_y, operation)).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}: {:?}", s.model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
            let m = run(&mut s, "inspect.measure", json!({}));
            assert_eq!(m["bodies"].as_array().map(Vec::len), Some(1), "{what}: {m}");
            assert_eq!(m["bodies"][0]["name"], left, "{what}: {m}");
            let v = m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
            assert!(rel(v, want) < 1e-6, "{what}: {v} vs {want}");
            let counts = (m["total"]["faces"].as_u64(), m["total"]["edges"].as_u64(), m["total"]["vertices"].as_u64());
            assert_eq!(counts, (Some(3), Some(3), Some(2)), "{what}: {m}");
        }
    }
}

/// Regression: batches were rolled back by undoing as many steps as the undo history grew,
/// which is none once the history is full, leaving their sketches behind.
#[test]
fn checkpoint_restores_with_a_full_undo_history() {
    let mut s = Session::default();
    for i in 0..MAX_UNDO + 5 {
        run(&mut s, "parameters.add", json!({"name": format!("p{i}"), "expression": "1 mm"}));
    }
    assert_eq!(s.undo.len(), MAX_UNDO);
    let labels: Vec<String> = s.undo.iter().map(|u| u.label.clone()).collect();
    let doc = s.doc.clone();
    let id = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "TapHole"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2}));
    assert!(s.active_sketch.is_some());
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": id}));
    assert!(Arc::ptr_eq(&s.doc, &doc) && s.active_sketch.is_none());
    assert!(s.doc.find_feature("TapHole").is_none());
    assert_eq!(s.undo.iter().map(|u| u.label.clone()).collect::<Vec<_>>(), labels);
    // Used up: a second restore is an error, not a jump somewhere else.
    assert!(s.execute("edit.restore_checkpoint", &json!({"checkpoint": id})).is_err());
    // Forgetting one leaves the design alone.
    let id = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Kept"}));
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": id, "forget": true}));
    assert!(s.doc.find_feature("Kept").is_some());
    assert!(s.execute("edit.restore_checkpoint", &json!({"checkpoint": id})).is_err());
}

/// #27921: with `keep`, a restore leaves its checkpoint and the later ones in place, so a caller
/// can build two alternatives and go back to either.
#[test]
fn a_kept_checkpoint_can_be_restored_again_and_so_can_the_later_ones() {
    let mut s = Session::default();
    let take = |s: &mut Session| run(s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    let has = |s: &Session, name: &str| s.doc.find_feature(name).is_some();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.finish", json!({}));
    let base = take(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "One"}));
    run(&mut s, "sketch.finish", json!({}));
    let one = take(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Two"}));
    run(&mut s, "sketch.finish", json!({}));
    let two = take(&mut s);
    let undo_at_one = s.checkpoints.iter().find(|c| c.id == one).map(|c| c.undo.len());
    // Back to the base, then on to each alternative, in any order and more than once.
    for (id, there) in [(base, [false, false]), (two, [true, true]), (one, [true, false]), (two, [true, true]), (base, [false, false])] {
        let back = run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": id, "keep": true}));
        assert_eq!(back["restored"], true, "{back}");
        assert_eq!([has(&s, "One"), has(&s, "Two")], there, "after checkpoint {id}");
        assert!(has(&s, "Base"));
        assert_eq!(s.checkpoints.iter().map(|c| c.id).collect::<Vec<_>>(), [base, one, two]);
    }
    // The undo history goes back with it, as without `keep`.
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": one, "keep": true}));
    assert_eq!(Some(s.undo.len()), undo_at_one);
    // Without `keep` the restore still uses up its checkpoint and the later one.
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": one}));
    assert_eq!(s.checkpoints.iter().map(|c| c.id).collect::<Vec<_>>(), [base]);
    assert!(s.execute("edit.restore_checkpoint", &json!({"checkpoint": two, "keep": true})).is_err());
    // `keep` and `forget` contradict each other: refused, and nothing is dropped.
    let both = s.execute("edit.restore_checkpoint", &json!({"checkpoint": base, "keep": true, "forget": true})).unwrap_err().to_string();
    assert!(both.contains("`forget`") && both.contains("`keep`"), "{both}");
    assert_eq!(s.checkpoints.len(), 1);
}

/// Regression (#9746): a checkpoint restored already, or one of more than the 16 kept, was
/// refused with only "no checkpoint N", so a script that restores twice could not tell why.
#[test]
fn a_used_up_or_dropped_checkpoint_says_why() {
    let mut s = Session::default();
    let id = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": id}));
    let used = s.execute("edit.restore_checkpoint", &json!({"checkpoint": id})).unwrap_err().to_string();
    assert!(used.contains("used up") && used.contains("16"), "{used}");
    let first = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    for _ in 0..MAX_CHECKPOINTS {
        run(&mut s, "edit.checkpoint", json!({}));
    }
    let dropped = s.execute("edit.restore_checkpoint", &json!({"checkpoint": first})).unwrap_err().to_string();
    assert!(dropped.contains("16"), "{dropped}");
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": first + 1}));
}

/// Regression (#15865): forgetting a checkpoint dropped every later one too, so a batch that
/// forgot its own rollback checkpoint took the checkpoint one of its steps had returned with it.
#[test]
fn forgetting_a_checkpoint_keeps_the_later_ones() {
    let mut s = Session::default();
    let empty = s.doc.clone();
    let earlier = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    let outer = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"name": "Kept", "length": 10, "width": 10, "height": 10}));
    let inner = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    let doc = s.doc.clone();
    let undo = s.undo.len();
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": outer, "forget": true}));
    assert!(s.execute("edit.restore_checkpoint", &json!({"checkpoint": outer})).is_err());
    run(&mut s, "solid.box", json!({"name": "Later", "length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]}));
    let back = run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": inner}));
    assert_eq!(back["restored"], true, "{back}");
    assert!(Arc::ptr_eq(&s.doc, &doc) && s.doc.find_feature("Kept").is_some() && s.doc.find_feature("Later").is_none());
    assert_eq!(s.undo.len(), undo);
    // Restoring still uses up every later checkpoint: they hold states after the one restored.
    let first = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    let second = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": first}));
    assert!(s.execute("edit.restore_checkpoint", &json!({"checkpoint": second})).is_err());
    // Neither forgetting a later checkpoint nor restoring one used up the earlier one.
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": earlier}));
    assert!(Arc::ptr_eq(&s.doc, &empty) && s.undo.is_empty());
}

/// Regression (#3242): `file.new` replaced the session and its checkpoints with it, so a
/// batch that failed after `file.new` could not go back to the design it began in.
#[test]
fn a_checkpoint_survives_file_new() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1.0, "width": 1.0, "height": 1.0}));
    let original_token = s.design_token();
    let original_bytes = s.doc.to_json();
    let id = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    run(&mut s, "file.new", json!({"name": "Replacement"}));
    // The volume as SMLib integrates it, to rounding (a unit box measures 1 + 2e-16).
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    run(&mut s, "solid.box", json!({"length": 2.0, "width": 2.0, "height": 2.0}));
    assert!((volume(&mut s) - 8.0).abs() < 1e-12);
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": id}));
    assert_eq!(s.design_token().document_id, original_token.document_id);
    assert_ne!(s.design_token().revision, original_token.revision);
    assert_eq!(s.doc.to_json(), original_bytes);
    assert_eq!(run(&mut s, "document.revision", json!({}))["document_id"], original_token.document_id);
    assert!((volume(&mut s) - 1.0).abs() < 1e-12);
    // The undo history is the restored design's own: one step back is the empty design.
    run(&mut s, "edit.undo", json!({}));
    assert!(volume(&mut s).abs() < 1e-12);
}

#[test]
fn components_occurrences_and_world_placement() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
    // A component, active: its box is authored in its frame.
    let c = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    let (cid, occ) = (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 4, "height": 4, "body_name": "ArmBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let bbox = |s: &mut Session, b: &str| run(s, "inspect.measure", json!({ "bodies": [b] }))["bodies"][0]["bbox"].clone();
    assert_eq!(bbox(&mut s, "ArmBody")["min"][0], 20.0);
    // Move the occurrence: the world placement follows, the authoring model doesn't change.
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [0, 50, 0]}));
    assert!((bbox(&mut s, "ArmBody")["min"][1].as_f64().unwrap() - 50.0).abs() < 1e-9);
    assert_eq!(s.model.state().body("ArmBody").unwrap().mesh().bounds().min.y, 0.0);
    // A fillet picked in the world, while the component is active, lands on its edge.
    run(&mut s, "component.activate", json!({"component": "Arm"}));
    run(&mut s, "solid.fillet", json!({"edges": [[25, 54, 4]], "radius": 1}));
    let v = run(&mut s, "inspect.measure", json!({"bodies": ["ArmBody"]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(v, 160.0 - (1.0 - PI / 4.0) * 10.0) < 1e-4, "{v}");
    run(&mut s, "component.activate", json!({"component": 0}));
    // Instances share the contents; a copy is independent.
    run(&mut s, "occurrence.copy", json!({"component": cid, "translate": [0, 20, 0]}));
    let w = s.world_state().unwrap();
    assert_eq!(w.bodies.len(), 3, "{:?}", w.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    let pn = run(&mut s, "component.paste_new", json!({"component": cid, "translate": [0, -30, 0]}));
    assert_eq!(pn["features"].as_array().map(|a| a.len()), Some(2));
    assert_eq!(s.world_state().unwrap().bodies.len(), 4);
    // Ground stops moves; pending moves show until captured or reverted.
    run(&mut s, "occurrence.ground", json!({"occurrence": occ}));
    assert!(s.execute("occurrence.move", &json!({"occurrence": occ, "translate": [1, 0, 0]})).is_err());
    run(&mut s, "occurrence.ground", json!({"occurrence": occ, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [0, 0, 5], "capture": false}));
    assert!((bbox(&mut s, "ArmBody")["min"][2].as_f64().unwrap() - 5.0).abs() < 1e-9);
    run(&mut s, "component.revert_position", json!({}));
    assert!(bbox(&mut s, "ArmBody")["min"][2].as_f64().unwrap().abs() < 1e-9);
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [0, 0, 5], "capture": false}));
    run(&mut s, "component.capture_position", json!({}));
    assert!(s.pending_moves.is_empty());
    assert!((bbox(&mut s, "ArmBody")["min"][2].as_f64().unwrap() - 5.0).abs() < 1e-9);
    // A component placed twice gets a body in both instances, placed by the placement named or
    // active: with neither, the move is refused and names the parameter that would settle it.
    let document = s.doc.to_json();
    let pending = s.pending_moves.clone();
    let error = s.execute("component.move_bodies", &json!({"bodies": ["Base"], "component": "Arm"})).unwrap_err();
    assert!(error.to_string().contains("placed more than once") && error.to_string().contains("`component_path`"), "{error}");
    assert_eq!(s.doc.to_json(), document);
    assert_eq!(s.pending_moves, pending);
    // Placed by the first placement, the body stays where it is in the world there.
    run(&mut s, "component.move_bodies", json!({"bodies": ["Base"], "component": "Arm", "component_path": [occ]}));
    assert_eq!(s.world_state().unwrap().body("Base").unwrap().component, cid);
    assert_eq!(bbox(&mut s, "Base")["min"], json!([0.0, 0.0, 0.0]));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), document);
    // The independent Paste New result has one placement and can receive it.
    let copied = pn["component"].as_u64().unwrap();
    run(&mut s, "component.move_bodies", json!({"bodies": ["Base"], "component": copied}));
    let l = run(&mut s, "component.list", json!({}));
    let arm = l["components"].as_array().unwrap().iter().find(|x| x["id"] == cid).unwrap().clone();
    assert!(!arm["bodies"].as_array().unwrap().iter().any(|b| b == "Base"), "{arm}");
    let receiver = l["components"].as_array().unwrap().iter().find(|x| x["id"] == copied).unwrap();
    assert!(receiver["bodies"].as_array().unwrap().iter().any(|b| b == "Base"), "{receiver}");
    assert_eq!(bbox(&mut s, "Base")["min"], json!([0.0, 0.0, 0.0]));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.move_sketches", json!({"sketches": ["S1"], "component": cid}));
    assert_eq!(s.doc.find_feature("S1").unwrap().component, cid);
    // Undo/redo and the timeline work with features in components.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.find_feature("S1").unwrap().component, 0);
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    // The ownership boundary is later: before it Base remains the sole root body.
    assert_eq!(s.world_state().unwrap().bodies.len(), 1);
    assert_eq!(s.world_state().unwrap().body("Base").unwrap().component, 0);
    run(&mut s, "timeline.roll_to", json!({}));
    // Saved and loaded; older designs get occurrences.
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(back.occurrences.len(), s.doc.occurrences.len());
    let mut old: serde_json::Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    old.as_object_mut().unwrap().remove("occurrences");
    let migrated = solidcraft_doc::Document::from_json(&old.to_string()).unwrap();
    assert_eq!(migrated.occurrences.len(), migrated.components.len());
}

#[test]
fn feature_inputs_are_parameters() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "15 mm", "comment": "width"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": "w", "height": "1 in", "name": "B"}));
    let l = run(&mut s, "parameters.list", json!({}));
    let rows = l["parameters"].as_array().unwrap();
    let feat: Vec<&Value> = rows.iter().filter(|r| r["source"] == "feature").collect();
    assert_eq!(feat.len(), 3, "{l}");
    let height = feat.iter().find(|r| r["input"] == "Height").unwrap();
    assert!((height["value"].as_f64().unwrap() - 25.4).abs() < 1e-9);
    let length_name = feat.iter().find(|r| r["input"] == "Length").unwrap()["name"].as_str().unwrap().to_string();
    // A feature parameter changes the feature; other expressions can use it.
    run(&mut s, "parameters.change", json!({"name": length_name, "expression": "2 * w"}));
    assert!(rel(volume(&mut s), 30.0 * 15.0 * 25.4) < 1e-9);
    run(&mut s, "parameters.change", json!({"name": "t", "expression": format!("{length_name} / 3")}));
    let t = run(&mut s, "parameters.list", json!({}))["parameters"].as_array().unwrap().iter().find(|r| r["name"] == "t").unwrap()["value"]
        .as_f64()
        .unwrap();
    assert!((t - 10.0).abs() < 1e-9);
    // Cycles are refused.
    assert!(s.execute("parameters.change", &json!({"name": "w", "expression": "t"})).is_err());
    // Favourites, export and import.
    run(&mut s, "parameters.favorite", json!({"name": "w"}));
    assert_eq!(run(&mut s, "parameters.list", json!({"favorites": true}))["parameters"].as_array().unwrap().len(), 1);
    let csv = run(&mut s, "parameters.export", json!({}))["text"].as_str().unwrap().to_string();
    assert!(csv.contains("w,mm,15 mm,15,width,true"), "{csv}");
    run(&mut s, "parameters.import", json!({"text": "name,unit,expression,comment\nw,mm,20 mm,wider\nnew_p,mm,\"w + 1\","}));
    assert!(rel(volume(&mut s), 40.0 * 20.0 * 25.4) < 1e-9);
    run(&mut s, "parameters.import", json!({"text": "[{\"name\": \"w\", \"expression\": \"12\"}]"}));
    assert!(rel(volume(&mut s), 24.0 * 12.0 * 25.4) < 1e-9);
    assert!(s.execute("parameters.import", &json!({"text": "name,expression\nw,1/"})).is_err());
    // Saved and reloaded, the names stay.
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(back.features[0].param_names, s.doc.features[0].param_names);
}

#[test]
fn rolling_back_and_forward_leaves_no_projection_warnings() {
    let mut s = Session::default();
    s.run_script(&crate::sample::script()).unwrap();
    let warnings = |s: &Session| -> Vec<String> {
        s.doc.features.iter().filter_map(|f| s.model.result(f.id).and_then(|r| r.warning.clone()).map(|w| format!("{}: {w}", f.name))).collect()
    };
    assert!(warnings(&s).is_empty(), "{:?}", warnings(&s));
    for pos in 0..s.doc.features.len() {
        run(&mut s, "timeline.roll_to", json!({ "position": pos }));
        run(&mut s, "timeline.roll_to", json!({}));
        assert!(warnings(&s).is_empty(), "after rolling to {pos}: {:?}", warnings(&s));
    }
}

#[cfg(feature = "solidcore")]
/// Export STEP, validate the file, read it back: no warnings, same volume, area and faces.
fn step_round_trip(s: &mut Session, tag: &str) -> solidcraft_kernel::StepImport {
    let p = std::env::temp_dir().join(format!("solidcraft-steprt-{tag}-{}.step", std::process::id()));
    run(s, "file.export", json!({"path": p.to_string_lossy()}));
    let text = std::fs::read_to_string(&p).unwrap();
    let _ = std::fs::remove_file(&p);
    solidcraft_kernel::step_validate(&text).unwrap();
    assert_eq!(solidcraft_kernel::step_orientation_errors(&text).unwrap(), Vec::<String>::new());
    assert!(text.contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF"));
    let imp = solidcraft_kernel::step_import(&text).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    imp
}

#[cfg(feature = "solidcore")]
#[test]
fn sample_plate_step_round_trip() {
    let mut s = Session::default();
    s.run_script(&crate::sample::script()).unwrap();
    let imp = step_round_trip(&mut s, "sample");
    let st = s.world_state().unwrap();
    assert_eq!(imp.bodies.len(), st.bodies.len());
    for (a, b) in st.bodies.iter().zip(&imp.bodies) {
        assert_eq!(a.name, b.name);
        let (ma, mb) = (solidcraft_kernel::measure(&a.body).unwrap(), solidcraft_kernel::measure(&b.body).unwrap());
        assert!(rel(mb.volume, ma.volume) < 1e-4, "{} vs {}", mb.volume, ma.volume);
        assert!(rel(mb.area, ma.area) < 1e-4, "{} vs {}", mb.area, ma.area);
        assert!(b.file_faces <= a.body.face_count() && b.file_faces >= ma.merged.faces.min(a.body.face_count()));
        assert_eq!(mb.merged.faces, ma.merged.faces);
    }
}

/// #22579: a bent strip with two cuts whose slanted sides cross 7e-5 mm inside the strip's
/// outer line (edges about 7e-5 mm long), the lower cut kinked 1.85e-5 mm from the inner arc's
/// end. The body passes SMLib's full check where it is built; read back from SolidCraft's own
/// STEP export it must pass it too, not come back as "needs repair".
#[test]
fn bent_strip_with_micrometre_cuts_passes_the_check_after_a_step_round_trip() {
    let mut s = Session::default();
    let sketch = |s: &mut Session, origin: [f64; 3], x: [f64; 3], y: [f64; 3]| {
        run(s, "sketch.create", json!({"plane": {"origin": origin, "x_dir": x, "y_dir": y}}));
    };
    sketch(&mut s, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    run(&mut s, "sketch.line", json!({"points": [[3.997905609150866, 3.599996344594674], [3.9987782701438714, 3.6999989338393013]]}));
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({"start": [3.956046636329481, 2.3013812901002098], "end": [3.9987782701438714, 3.6999989338393013], "through": [4.699673513585699, 2.9786230407531242]}),
    );
    run(&mut s, "sketch.line", json!({"points": [[3.956046636329481, 2.3013812901002098], [3.9623256882824123, 2.401183962943037]]}));
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({"start": [3.9623256882824123, 2.401183962943037], "end": [3.997905609150866, 3.599996344594674], "through": [4.59973591607163, 2.9822002535489336]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 7.6, "operation": "new", "direction": "symmetric", "name": "Bend"}));
    sketch(&mut s, [0.0, 0.0, 3.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[1.8748913900000002, -1.5999999999999996], [5.0, -1.5999999999999996], [5.0, 5.0], [1.06309139, 5.0], [1.8748913900000002, -1.5999999999999996]]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 1.0, "operation": "cut", "direction": "positive", "name": "CutAbove"}));
    sketch(&mut s, [0.0, 0.0, 2.2], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[1.7, -0.5], [4.0, -0.5], [4.0, 5.0], [1.139459205, 5.0], [1.0030074657591372, 3.962344188282412], [0.7396074657591372, 1.9623441882824122], [1.7, -0.5]]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 0.8, "operation": "cut", "direction": "positive", "name": "CutBelow"}));
    let st = s.world_state().unwrap();
    assert_eq!(st.bodies.len(), 1);
    let source = &st.bodies[0].body;
    assert_eq!(solidcraft_kernel::failing_check(source).unwrap(), solidcraft_kernel::Checked::Passed, "the body as built");
    let p = std::env::temp_dir().join(format!("solidcraft-22579-{}.step", std::process::id()));
    run(&mut s, "file.export", json!({"path": p.to_string_lossy()}));
    let text = std::fs::read_to_string(&p).unwrap();
    let _ = std::fs::remove_file(&p);
    let imp = solidcraft_kernel::step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let back = &imp.bodies[0].body;
    assert_eq!(solidcraft_kernel::failing_check(back).unwrap(), solidcraft_kernel::Checked::Passed, "read back: {:?}", imp.warnings);
    let (ma, mb) = (solidcraft_kernel::measure(source).unwrap(), solidcraft_kernel::measure(back).unwrap());
    assert!(rel(mb.volume, ma.volume) < 1e-6, "{} vs {}", mb.volume, ma.volume);
    assert_eq!(back.face_count(), source.face_count());
}

#[cfg(feature = "solidcore")]
/// Bodies export in the colour they are shown in: a material's look, an appearance over it,
/// none for the default; and colours read from a STEP file survive the next export.
#[test]
fn material_and_appearance_colours_export_to_step() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BrassBox"}));
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "RedAbs"}));
    run(&mut s, "solid.box", json!({"corner": [40, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Plain"}));
    run(&mut s, "material.assign", json!({"bodies": ["BrassBox"], "material": "Brass"}));
    run(&mut s, "material.assign", json!({"bodies": ["RedAbs"], "material": "ABS Plastic"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["RedAbs"], "color": "#d01c1c"}));
    assert!(s.execute("appearance.assign", &json!({"bodies": ["RedAbs"], "color": "#12"})).is_err());
    let rgb = |c: [u8; 3]| c.map(|x| x as f32 / 255.0);
    let want = [("BrassBox", Some(rgb([208, 172, 88]))), ("RedAbs", Some(rgb([0xd0, 0x1c, 0x1c]))), ("Plain", None)];
    let same = |a: Option<[f32; 3]>, b: Option<[f32; 3]>| match (a, b) {
        (Some(a), Some(b)) => a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3),
        (None, None) => true,
        _ => false,
    };
    let check = |imp: &solidcraft_kernel::StepImport| {
        for (name, c) in want {
            let b = imp.bodies.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no body {name}"));
            assert!(same(b.body.color(), c), "{name}: {:?} vs {c:?}", b.body.color());
        }
    };
    check(&step_round_trip(&mut s, "colours"));
    // Open the export and export again: the file's colours are kept.
    let p = std::env::temp_dir().join(format!("solidcraft-colours-{}.step", std::process::id()));
    run(&mut s, "file.export", json!({"path": p.to_string_lossy()}));
    let mut s2 = Session::default();
    run(&mut s2, "doc.open", json!({"path": p.to_string_lossy()}));
    let _ = std::fs::remove_file(&p);
    check(&step_round_trip(&mut s2, "colours2"));
}

/// The OBJ export carries the colours of the bodies: the mesh file names a material library
/// beside it, and the library holds a material per body.
#[test]
fn obj_export_writes_the_colours_of_the_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Red Box"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Red Box"], "color": "#d03030"}));
    let dir = std::env::temp_dir().join(format!("solidcraft-objcolours-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let obj = dir.join("part.obj");
    run(&mut s, "file.export", json!({"path": obj.to_string_lossy(), "format": "obj"}));
    let text = std::fs::read_to_string(&obj).unwrap();
    assert!(text.contains("\nmtllib part.mtl\n"), "{text}");
    let mtl = std::fs::read_to_string(dir.join("part.mtl")).unwrap();
    assert!(mtl.contains("\nnewmtl Red_Box\n"), "{mtl}");
    assert!(mtl.contains("Kd 0.816 0.188 0.188"), "{mtl}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The material library is named after the mesh file. Only an `.obj` extension is replaced: the
/// `.2` of `rev 1.2` is part of the name, and `rev 1.mtl` is another export's library.
#[test]
fn obj_export_keeps_a_dot_of_the_name_in_the_material_library_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Red Box"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Red Box"], "color": "#d03030"}));
    let dir = std::env::temp_dir().join(format!("solidcraft-objdotted-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("rev 1.mtl"), "another export's library").unwrap();
    for (file, library) in [("rev 1.2", "rev 1.2.mtl"), ("part.OBJ", "part.mtl"), ("looks.mtl", "looks.mtl.mtl")] {
        let mesh = dir.join(file);
        run(&mut s, "file.export", json!({"path": mesh.to_string_lossy(), "format": "obj"}));
        let text = std::fs::read_to_string(&mesh).unwrap();
        assert!(text.contains(&format!("\nmtllib {library}\n")), "{file}: {text}");
        assert!(std::fs::read_to_string(dir.join(library)).unwrap().contains("\nnewmtl Red_Box\n"), "{file}");
    }
    assert_eq!(std::fs::read_to_string(dir.join("rev 1.mtl")).unwrap(), "another export's library");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "solidcore")]
/// Face appearances and see-through bodies export: STEP styles on the faces with a
/// transparency, read back as face colours.
#[test]
fn face_colours_and_opacity_export() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Cube"], "color": "#2040c0", "opacity": 0.5}));
    run(&mut s, "appearance.assign", json!({"faces": [[5, 5, 10]], "color": "#ff0000"}));
    let imp = step_round_trip(&mut s, "facecol");
    let b = &imp.bodies[0];
    let paint = b.body.paint().expect("paint read back");
    assert!((paint.opacity - 0.5).abs() < 1e-3, "{paint:?}");
    let faces = b.body.faces(0.01).unwrap();
    let top = faces.iter().position(|f| (f.centroid.z - 10.0).abs() < 1e-6).unwrap();
    assert_eq!(paint.faces.len(), 1, "{paint:?}");
    assert_eq!(paint.faces[0].face, top);
    assert!((paint.faces[0].color[0] - 1.0).abs() < 1e-3 && paint.faces[0].color[1].abs() < 1e-3, "{paint:?}");
    // Opened again, the face keeps its colour (shown and exported).
    let p = std::env::temp_dir().join(format!("solidcraft-facecol-{}.step", std::process::id()));
    run(&mut s, "file.export", json!({"path": p.to_string_lossy()}));
    let mut s2 = Session::default();
    run(&mut s2, "doc.open", json!({"path": p.to_string_lossy()}));
    let _ = std::fs::remove_file(&p);
    let st = s2.world_state().unwrap();
    let looks = s2.doc.face_colors(&st.bodies[0]);
    assert_eq!(looks.len(), 1);
    assert_eq!(looks[0].1.color, [255, 0, 0]);
}

/// IGES: a design exports as IGES and the file opens again as an Import feature with the same
/// bodies, names and colours.
#[test]
fn iges_export_and_open() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 20, "base": [10, 10, 5], "body_name": "Pin"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Pin"], "color": "#ff0000"}));
    let want: Vec<f64> = s.world_state().unwrap().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
    let p = std::env::temp_dir().join(format!("solidcraft-iges-{}.igs", std::process::id()));
    run(&mut s, "file.export", json!({"path": p.to_string_lossy()}));
    // An empty string (the author and the organization of a design that names none) is a null
    // field: a Hollerith count is at least one, so `0H` is not a string.
    let text = std::fs::read_to_string(&p).unwrap();
    let global: String = text.lines().filter(|l| l.get(72..73) == Some("G")).filter_map(|l| l.get(..72)).map(str::trim_end).collect();
    // The global parameters, a Hollerith string taken whole (its text may hold a delimiter).
    let mut fields = Vec::new();
    let mut rest = global.as_str();
    while !rest.is_empty() {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        let end = match rest[digits..].starts_with('H') {
            true if digits > 0 => digits + 1 + rest[..digits].parse::<usize>().unwrap(),
            _ => rest.find([',', ';']).unwrap_or(rest.len()),
        };
        fields.push(&rest[..end]);
        rest = rest.get(end + 1..).unwrap_or("");
    }
    // The 21st and 22nd: the author and the organization.
    assert_eq!((fields.len(), fields[20], fields[21]), (25, "", ""), "{global}");
    let mut s2 = Session::default();
    run(&mut s2, "doc.open", json!({"path": p.to_string_lossy()}));
    let _ = std::fs::remove_file(&p);
    let st = s2.world_state().unwrap();
    let names: Vec<&str> = st.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Plate", "Pin"]);
    for (b, v) in st.bodies.iter().zip(&want) {
        assert!(rel(solidcraft_kernel::measure(&b.body).unwrap().volume, *v) < 1e-4);
    }
    assert_eq!(st.bodies[1].body.color(), Some([1.0, 0.0, 0.0]));
}

#[test]
fn split_body_plane_trim_keeps_the_chosen_piece_in_one_feature() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 4, "height": 5, "body_name": "Block"}));
    run(&mut s, "parameters.add", json!({"name": "trim_end", "expression": "7 mm"}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 2, "name": "Start"}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": "trim_end", "name": "End"}));
    let planes = json!(["Start", "End"]);
    let before = s.doc.features.len();
    let preview = s.preview(&[("solid.split_body".into(), json!({"body": "Block", "trim_planes": planes}))]).unwrap();
    assert_eq!(preview.after.bodies.len(), 3);
    let candidates: Vec<_> = preview.after.plane_trim_pieces.values().flatten().map(|(_, piece)| piece.sides.as_slice()).collect();
    assert_eq!(candidates.len(), 3);
    assert!(candidates.contains(&[true, false].as_slice()));

    let named_preview =
        s.preview(&[("solid.split_body".into(), json!({"body": "Block", "trim_planes": planes, "keep_name_at": [9, 2, 2.5]}))]).unwrap();
    let bounds = named_preview.after.body("Block").unwrap().body.exact_bounds().unwrap();
    assert!((bounds.min.x - 7.0).abs() < 1e-6 && (bounds.max.x - 10.0).abs() < 1e-6, "{bounds:?}");
    let named_piece = named_preview.after.plane_trim_pieces.values().flatten().find(|(name, _)| name == "Block").unwrap();
    assert_eq!(named_piece.1.sides, [true, true]);

    assert_eq!(s.doc.features.len(), before);
    assert_eq!(s.model.state().bodies.len(), 1);

    let result = run(
        &mut s,
        "solid.split_body",
        json!({
            "body": "Block", "trim_planes": planes, "trim_piece": {"sides": [true, false]}
        }),
    );
    assert_eq!(s.doc.features.len(), before + 1);
    assert_eq!(result["bodies"], json!(["Block"]));
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!(rel(volume(&mut s), 100.0) < 1e-9);
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), 200.0) < 1e-9);
    run(&mut s, "edit.redo", json!({}));
    assert!(rel(volume(&mut s), 100.0) < 1e-9);

    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(reopened.model.state().bodies.len(), 1);
    assert!(reopened.model.state().body("Block").is_some());
    assert!(rel(volume(&mut reopened), 100.0) < 1e-9);
    run(&mut reopened, "parameters.change", json!({"name": "trim_end", "expression": "8 mm"}));
    assert!(rel(volume(&mut reopened), 120.0) < 1e-9);
}

#[test]
fn split_body_plane_trim_can_replace_a_sketch_split_with_a_name_selector() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[4, -5], [4, 25]], "ids": ["cut"]}));
    run(&mut s, "sketch.finish", json!({}));
    let split = run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sketch, "line": "cut", "keep_name_at": [2, 2, 2]}))["feature"]
        .as_u64()
        .unwrap();
    let before = s.doc.features.len();
    let result = run(
        &mut s,
        "timeline.redefine",
        json!({
            "feature": split,
            "command": "solid.split_body",
            "params": {
                "body": "Block",
                "trim_planes": [{"origin": [6, 0, 0], "normal": [1, 0, 0]}],
                "trim_piece": {"sides": [true]}
            }
        }),
    );
    assert_eq!(result["feature"], split);
    assert_eq!(s.doc.features.len(), before);
    assert_eq!(s.model.state().bodies.len(), 1);
    let bounds = s.model.state().body("Block").unwrap().body.exact_bounds().unwrap();
    assert!((bounds.min.x - 6.0).abs() < 1e-6 && (bounds.max.x - 10.0).abs() < 1e-6, "{bounds:?}");
}

#[test]
fn split_body_plane_trim_can_keep_either_side_and_refuses_an_invalid_piece() {
    for (positive, expected) in [(true, 140.0), (false, 60.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 4, "height": 5, "body_name": "Block"}));
        let planes = json!([{"origin": [3, 0, 0], "normal": [1, 0, 0]}]);
        let before = s.doc.features.len();
        assert!(
            s.execute(
                "solid.split_body",
                &json!({
                    "body": "Block", "trim_planes": planes, "trim_piece": {"sides": [true, false]}
                })
            )
            .is_err()
        );
        assert_eq!(s.doc.features.len(), before);
        assert!(rel(volume(&mut s), 200.0) < 1e-9);
        run(
            &mut s,
            "solid.split_body",
            json!({
                "body": "Block", "trim_planes": planes, "trim_piece": {"sides": [positive]}
            }),
        );
        assert_eq!(s.doc.features.len(), before + 1);
        assert!(rel(volume(&mut s), expected) < 1e-9);
    }
}

/// Split Body by a face of another body (its surface extended): a box cut by a cylinder's
/// side into the core and the rest; volumes add up exactly.
#[test]
fn split_body_by_a_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 40, "base": [5, 10, -5], "body_name": "Tool"}));
    run(&mut s, "solid.split_body", json!({"body": "Block", "tool": {"body": "Tool", "point": [9, 10, 10]}}));
    let st = s.world_state().unwrap();
    let mut v: Vec<f64> =
        st.bodies.iter().filter(|b| b.name.starts_with("Block")).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
    v.sort_by(f64::total_cmp);
    let core = PI * 16.0 * 30.0;
    assert!(v.len() == 2 && rel(v[0], core) < 1e-3 && rel(v[1], 6000.0 - core) < 1e-3, "{v:?}");
    assert!(s.execute("solid.split_body", &json!({"body": "Block", "tool": {"body": "Tool", "point": [100, 0, 0]}})).is_err());
}

#[test]
fn split_body_by_a_face_keeps_the_name_at_the_selected_point() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 40, "base": [5, 10, -5], "body_name": "Tool"}));
    let input = |point: [i32; 3]| json!({"body": "Block", "tool": {"body": "Tool", "point": [9, 10, 10]}, "keep_name_at": point});
    let before = s.doc.to_json();
    for (point, message) in [([100, 0, 0], "outside every split piece"), ([9, 10, 10], "more than one split piece")] {
        let error = s.execute("solid.split_body", &input(point)).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
        assert_eq!(s.doc.to_json(), before);
    }

    // The cylinder's core is πr²h, the rest is the box's volume minus that core.
    let core = PI * 16.0 * 30.0;
    for (point, volume) in [([5, 10, 10], core), ([1, 1, 10], 6000.0 - core)] {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&before).unwrap());
        run(&mut s, "solid.split_body", input(point));
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for session in [s, reopened] {
            let state = session.model.state();
            let named = solidcraft_kernel::measure(&state.body("Block").unwrap().body).unwrap().volume;
            let other = solidcraft_kernel::measure(&state.body("Block (1)").unwrap().body).unwrap().volume;
            assert!(rel(named, volume) < 1e-3 && rel(other, 6000.0 - volume) < 1e-3, "{named}, {other}");
            assert_eq!(state.bodies.len(), 3);
        }
    }
}

/// Split Body by a face follows the face when a parameter moves it (#11674): the tool face is
/// named when it is picked, as other face picks are, and found again where it went.
#[test]
fn split_body_by_a_face_follows_the_face() {
    let build = |h: &str, z: f64| {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "h", "expression": h}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 200, "center": [0, 0, 100], "body_name": "Post"}));
        run(&mut s, "solid.cylinder", json!({"diameter": 42, "height": 300, "base": [-150, 0, "h"], "axis": "X", "body_name": "Rail"}));
        run(&mut s, "solid.split_body", json!({"body": "Post", "tool": {"body": "Rail", "point": [0, 0, z]}}));
        s
    };
    let volumes = |s: &Session| {
        let st = s.world_state().unwrap();
        let mut v: Vec<f64> =
            st.bodies.iter().filter(|b| b.name.starts_with("Post")).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    let mut s = build("100 mm", 79.0);
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "150 mm"}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
    assert!(errors.is_empty(), "{errors:?}");
    // As if the rail had been at 150 mm when the face was picked.
    let (got, want) = (volumes(&s), volumes(&build("150 mm", 129.0)));
    assert!(got.len() >= 2 && got.len() == want.len() && got.iter().zip(&want).all(|(a, b)| rel(*a, *b) < 1e-9), "{got:?} against {want:?}");
}

/// Split Body by a sketch line (#1552): the plane through the line along the sketch's normal
/// splits a box; the split follows the line when the sketch changes, the design saves the line,
/// and a curve that misses the body, no line, or no such sketch is refused.
#[test]
fn split_body_by_a_sketch_line() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[4, -5], [4, 25]], "ids": ["cut"]}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, 50], "radius": 2, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    let volumes = |s: &Session| {
        let st = s.world_state().unwrap();
        let mut v: Vec<f64> =
            st.bodies.iter().filter(|b| b.name.starts_with("Block")).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    for bad in [
        json!({"body": "Block", "sketch": sk, "line": "c"}),
        json!({"body": "Block", "sketch": sk}),
        json!({"body": "Block", "sketch": 999, "line": "cut"}),
    ] {
        assert!(s.execute("solid.split_body", &bad).is_err(), "{bad}");
    }
    run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "line": "cut"}));
    let v = volumes(&s);
    assert!(v.len() == 2 && rel(v[0], 2400.0) < 1e-6 && rel(v[1], 3600.0) < 1e-6, "{v:?}");
    // The split follows the line.
    run(&mut s, "sketch.edit", json!({"sketch": sk}));
    run(&mut s, "sketch.move_point", json!({"point": "cut.start", "to": [2, -5]}));
    run(&mut s, "sketch.move_point", json!({"point": "cut.end", "to": [2, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    let v = volumes(&s);
    assert!(v.len() == 2 && rel(v[0], 1200.0) < 1e-6 && rel(v[1], 4800.0) < 1e-6, "{v:?}");
    // The design keeps the sketch and the line.
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let split = saved["features"].as_array().and_then(|f| f.iter().find(|f| f["type"] == "split")).cloned().unwrap();
    assert_eq!((split["sketch"].as_u64(), split["line"].as_str()), (Some(sk), Some("cut")), "{split}");
}

/// The volumes of the bodies named `prefix…`, smallest first.
fn volumes_of(s: &Session, prefix: &str) -> Vec<f64> {
    let st = s.world_state().unwrap();
    let mut v: Vec<f64> =
        st.bodies.iter().filter(|b| b.name.starts_with(prefix)).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
    v.sort_by(f64::total_cmp);
    v
}

/// Split Body by sketch curves that are not one straight line (#1552, #7492): the curve, or the
/// chain of curves, swept along the sketch's normal through the body, its open ends continued
/// along their tangents past the body. Every value is worked out by hand:
/// - the cubic Bézier with poles (−10,10) (10,25) (30,0) (50,20) has x = −10 + 60t, so the area
///   under it over x 0…40 is 4825/9 mm² (Simpson's rule is exact on a cubic): 96500/9 mm³ under it
///   in a 40 × 30 × 20 box;
/// - over a box from x = −20 to 60 the spline stops short at both ends: its start continues along
///   (20,15) and its end along (20,20), straight lines that add 62.5 and 250 mm² to the 825 mm²
///   under the whole spline: 2275/2 mm² in all, so 22 750 mm³ under it;
/// - the arc about (20,−20) of radius 25 from (40,−5) to (0,−5) crosses the box's floor at x = 5
///   and 35: 20 × (625 asin 0.6 − 300) mm³ under it;
/// - a circle of radius 5 inside the box cuts out a core of π · 25 · 20 mm³;
/// - a chain of two Béziers, (−10,10) (5,25) (15,0) (20,13) then (20,13) (25,26) (35,0) (50,20),
///   leaves 10 504.605912847635 mm³ under it (Gauss–Legendre on ∫ y dx, 40 points a piece).
#[test]
fn split_body_by_sketch_curves() {
    let block = |s: &mut Session, length: f64, x0: f64| {
        run(s, "solid.box", json!({"length": length, "width": 30, "height": 20, "corner": [x0, 0, 0], "body_name": "Block"}));
    };
    let check = |v: Vec<f64>, want: [f64; 2]| {
        let mut want = want;
        want.sort_by(f64::total_cmp);
        assert!(v.len() == 2 && rel(v[0], want[0]) < 1e-9 && rel(v[1], want[1]) < 1e-9, "{v:?} against {want:?}");
    };
    let spline = json!({"points": [[-10, 10], [10, 25], [30, 0], [50, 20]]});
    let under = 96500.0 / 9.0;

    // A spline that crosses the box: the sheet it sweeps, as drawn.
    let mut s = Session::default();
    block(&mut s, 40.0, 0.0);
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let id = run(&mut s, "sketch.spline.control_point", spline.clone())["created"]["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "line": id}));
    check(volumes_of(&s, "Block"), [under, 24000.0 - under]);
    // As drawn it crosses the box as well: the same pieces.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "line": id, "extend": false}));
    check(volumes_of(&s, "Block"), [under, 24000.0 - under]);
    // The same through `curves`; the design keeps it as `line`, its one form.
    let mut t = Session::default();
    block(&mut t, 40.0, 0.0);
    let tk = run(&mut t, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let tid = run(&mut t, "sketch.spline.control_point", spline.clone())["created"]["curves"][0].as_str().unwrap().to_string();
    run(&mut t, "sketch.finish", json!({}));
    run(&mut t, "solid.split_body", json!({"body": "Block", "sketch": tk, "curves": [tid.clone()]}));
    check(volumes_of(&t, "Block"), [under, 24000.0 - under]);
    let saved: Value = serde_json::from_str(&t.doc.to_json()).unwrap();
    let split = saved["features"].as_array().and_then(|f| f.iter().find(|f| f["type"] == "split")).cloned().unwrap();
    assert_eq!((split["line"].clone(), split.get("curves").cloned()), (json!(tid), None), "{split}");

    // A spline shorter than the box: its ends run on along their tangents.
    let mut s = Session::default();
    block(&mut s, 80.0, -20.0);
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let id = run(&mut s, "sketch.spline.control_point", spline.clone())["created"]["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    // As drawn (`extend: false`) it stops inside the box: refused, the box left whole.
    assert!(s.execute("solid.split_body", &json!({"body": "Block", "sketch": sk, "line": id, "extend": false})).is_err());
    assert_eq!(volumes_of(&s, "Block").len(), 1);
    run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "line": id}));
    check(volumes_of(&s, "Block"), [22750.0, 48000.0 - 22750.0]);

    // An arc.
    let mut s = Session::default();
    block(&mut s, 40.0, 0.0);
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let id = run(&mut s, "sketch.arc.center_point", json!({"center": [20, -20], "start": [40, -5], "end": [0, -5]}))["created"]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "line": id}));
    let cap = 20.0 * (625.0 * 0.6_f64.det_asin() - 300.0);
    check(volumes_of(&s, "Block"), [cap, 24000.0 - cap]);

    // A closed curve inside the box cuts out its core.
    let mut s = Session::default();
    block(&mut s, 40.0, 0.0);
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5, "id": "ring"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "line": "ring"}));
    let core = std::f64::consts::PI * 25.0 * 20.0;
    check(volumes_of(&s, "Block"), [core, 24000.0 - core]);

    // A chain of two splines, picked in any order.
    let mut s = Session::default();
    block(&mut s, 40.0, 0.0);
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let a = run(&mut s, "sketch.spline.control_point", json!({"points": [[-10, 10], [5, 25], [15, 0], [20, 13]]}))["created"]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    let b = run(&mut s, "sketch.spline.control_point", json!({"points": [[20, 13], [25, 26], [35, 0], [50, 20]]}))["created"]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.line", json!({"points": [[60, 60], [70, 60]], "ids": ["apart"]}));
    run(&mut s, "sketch.finish", json!({}));
    let chain = 10504.605912847635;
    run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "curves": [b.clone(), a.clone()]}));
    check(volumes_of(&s, "Block"), [chain, 24000.0 - chain]);
    // Saved in one form: the first curve as `line`, the rest as `curves`.
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let split = saved["features"].as_array().and_then(|f| f.iter().find(|f| f["type"] == "split")).cloned().unwrap();
    assert_eq!((split["line"].clone(), split["curves"].clone()), (json!(b), json!([a])), "{split}");
    // A second chain that misses the box, a curve the sketch lacks or named twice, or no curve, is
    // refused and leaves the design as it was.
    for bad in [
        json!({"body": "Block", "sketch": sk, "curves": [a.clone(), "apart"]}),
        json!({"body": "Block", "sketch": sk, "line": "apart", "curves": ["nope"]}),
        json!({"body": "Block", "sketch": sk, "line": a.clone(), "curves": [a.clone()]}),
        json!({"body": "Block", "sketch": sk, "curves": [b.clone(), a.clone(), b.clone()]}),
        json!({"body": "Block", "sketch": sk, "curves": 5}),
        json!({"body": "Block", "sketch": sk, "curves": []}),
    ] {
        assert!(s.execute("solid.split_body", &bad).is_err(), "{bad}");
    }
    check(volumes_of(&s, "Block"), [chain, 24000.0 - chain]);

    // An arc of 300° inside the box: its ends, continued, cross each other and would make the
    // sheet cut itself, so it is refused; drawn as it is, it stops inside the box, refused too.
    let mut s = Session::default();
    block(&mut s, 40.0, 0.0);
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let id = run(&mut s, "sketch.arc.center_point", json!({"center": [20, 15], "start": [17.5, 15.0 + 2.5 * 3.0_f64.sqrt()], "sweep": 300}))["created"]
        ["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    for extend in [true, false] {
        let e = s.execute("solid.split_body", &json!({"body": "Block", "sketch": sk, "line": id, "extend": extend})).err().map(|e| e.to_string());
        assert!(e.is_some(), "extend {extend}");
        if extend {
            assert!(e.as_deref().is_some_and(|e| e.contains("cross each other")), "{e:?}");
        }
    }
    assert_eq!(volumes_of(&s, "Block").len(), 1);

    // One straight line through `curves` is still its plane: the same pieces as `line`.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[4, -5], [4, 25]], "ids": ["cut"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "curves": ["cut"]}));
    check(volumes_of(&s, "Block"), [2400.0, 3600.0]);
    let kept = |s: &Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("Block").unwrap().body).unwrap().volume;
    let by_plane = kept(&s);
    // As drawn it crosses the box too: the same pieces, cut by the line's own strip, and the
    // same piece keeps the body's name (the sheet's back is the plane's first side).
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[4, -5], [4, 25]], "ids": ["cut"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "line": "cut", "extend": false}));
    check(volumes_of(&s, "Block"), [2400.0, 3600.0]);
    assert!(rel(kept(&s), by_plane) < 1e-9, "{} against {by_plane}", kept(&s));
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let split = saved["features"].as_array().and_then(|f| f.iter().find(|f| f["type"] == "split")).cloned().unwrap();
    assert_eq!(split["extend"], json!(false), "{split}");
}

/// Split Body by sketch curves that do not join (#28993): each chain cuts the pieces it crosses,
/// one after the other, as several surface bodies do. The block is 40 × 30 × 20 from the origin.
#[test]
fn split_body_by_sketch_curves_that_do_not_join() {
    let block = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        for (id, a, b) in [
            ("x10", [10, 5], [10, 25]),
            ("x25", [25, 5], [25, 25]),
            ("y10", [5, 10], [35, 10]),
            ("y10 again", [36, 10], [39, 10]),
            ("corner a", [30, -5], [30, 20]),
            ("corner b", [30, 20], [45, 20]),
            ("outside", [50, 0], [50, 30]),
            ("stem", [10, 15], [35, 15]),
            ("rung", [10, 20], [25, 20]),
            ("spoke a", [20, 15], [5, 15]),
            ("spoke b", [20, 15], [20, 5]),
            ("spoke c", [20, 15], [20, 25]),
            ("short stem", [10, 15], [20, 15]),
            ("dash", [25, 15], [35, 15]),
            ("side a", [20, 10], [30, 10]),
            ("side b", [30, 10], [30, 20]),
            ("side c", [30, 20], [20, 20]),
            ("side d", [20, 20], [20, 10]),
            ("tail", [30, 20], [35, 22]),
            ("step a", [5, -5], [5, 10]),
            ("step b", [5, 10], [20, 10]),
            ("step c", [20, 10], [20, 35]),
            ("along", [10, 10], [35, 10]),
            ("skew a", [10, 10], [30, 21]),
            ("skew b", [12, 20], [28, 7]),
            ("skew c", [25, 5], [30, 24]),
        ] {
            run(&mut s, "sketch.line", json!({"points": [a, b], "ids": [id]}));
        }
        run(&mut s, "sketch.circle.center", json!({"center": [17, 20], "radius": 3, "id": "ring"}));
        run(&mut s, "sketch.finish", json!({}));
        (s, sk)
    };
    let hole = std::f64::consts::PI * 9.0 * 20.0;
    for (curves, extend, want) in [
        // Two parallel lines, drawn short of the block's sides.
        (vec!["x10", "x25"], true, vec![6000.0, 9000.0, 9000.0]),
        // Two that cross: four pieces, in either order.
        (vec!["x10", "y10"], true, vec![2000.0, 4000.0, 6000.0, 12000.0]),
        (vec!["y10", "x10"], true, vec![2000.0, 4000.0, 6000.0, 12000.0]),
        // Two along one straight line cut as one: the second finds its cut made.
        (vec!["y10", "y10 again"], true, vec![8000.0, 16000.0]),
        // A line and a closed curve off it.
        (vec!["x10", "ring"], true, vec![hole, 6000.0, 18000.0 - hole]),
        // A joined pair still cuts as one path, beside a line of its own.
        (vec!["corner a", "x10", "corner b"], true, vec![4000.0, 6000.0, 14000.0]),
        // As drawn, too, where each cuts through.
        (vec!["corner a", "ring", "corner b"], false, vec![hole, 4000.0, 20000.0 - hole]),
        // An end that lies on another line stops there, whichever is picked first: a T, a rung
        // between two lines, and three lines from one point.
        (vec!["x10", "stem"], true, vec![6000.0, 9000.0, 9000.0]),
        (vec!["stem", "x10"], true, vec![6000.0, 9000.0, 9000.0]),
        (vec!["rung", "x25", "x10"], true, vec![3000.0, 6000.0, 6000.0, 9000.0]),
        (vec!["spoke a", "spoke b", "spoke c"], true, vec![6000.0, 6000.0, 12000.0]),
        (vec!["spoke c", "spoke b", "spoke a"], true, vec![6000.0, 6000.0, 12000.0]),
        (vec!["spoke a", "spoke c", "spoke b"], true, vec![6000.0, 6000.0, 12000.0]),
        // One that stops on a line, and another in a row with it that goes right through.
        (vec!["x10", "short stem", "dash"], true, vec![3000.0, 3000.0, 9000.0, 9000.0]),
        (vec!["short stem", "x10", "dash"], true, vec![3000.0, 3000.0, 9000.0, 9000.0]),
        (vec!["x10", "dash", "short stem"], true, vec![3000.0, 3000.0, 9000.0, 9000.0]),
        // One whose end lies along a straight stretch of a path stops there too.
        (vec!["step a", "step b", "step c", "along"], true, vec![7000.0, 8000.0, 9000.0]),
        (vec!["along", "step a", "step b", "step c"], true, vec![7000.0, 8000.0, 9000.0]),
        // A closed square with a line out from its corner, whichever is picked first: the line stops
        // at the square.
        (vec!["side a", "side b", "side c", "side d", "tail", "x25"], true, vec![1000.0, 1000.0, 2600.0, 5400.0, 14000.0]),
        (vec!["tail", "side c", "side d", "side a", "side b", "x25"], true, vec![1000.0, 1000.0, 2600.0, 5400.0, 14000.0]),
    ] {
        let (mut s, sk) = block();
        run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "curves": curves, "extend": extend}));
        let got = volumes_of(&s, "Block");
        assert!(got.len() == want.len() && got.iter().zip(&want).all(|(a, b)| rel(*a, *b) < 1e-9), "{curves:?}: {got:?} against {want:?}");
    }
    // Lines askew to the block leave no slivers along the cuts they made.
    let (mut s, sk) = block();
    run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "curves": ["skew a", "skew b", "skew c"]}));
    let got = volumes_of(&s, "Block");
    assert!(got.len() == 7 && got.iter().all(|v| *v > 50.0) && rel(got.iter().sum(), 24000.0) < 1e-9, "{got:?}");
    // Each must cut: a line beside the block, or one drawn short and not extended, is refused with
    // the block left whole, in any order.
    for (curves, extend) in [(["x10", "outside"], true), (["outside", "x10"], true), (["corner a", "x10"], false)] {
        let (mut s, sk) = block();
        let e = s.execute("solid.split_body", &json!({"body": "Block", "sketch": sk, "curves": curves, "extend": extend}));
        assert!(e.as_ref().is_err_and(|e| e.to_string().contains("cut `Block` through")), "{curves:?}: {e:?}");
        assert_eq!(volumes_of(&s, "Block").len(), 1, "{curves:?}");
    }
    // The cuts follow the sketch, through a saved design as well.
    let (mut s, sk) = block();
    run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "curves": ["x10", "x25"]}));
    let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut s, "sketch.edit", json!({"sketch": sk}));
    run(&mut s, "sketch.move", json!({"entities": ["x25"], "translate": [5, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    let got = volumes_of(&s, "Block");
    assert!(got.len() == 3 && got.iter().zip([6000.0, 6000.0, 12000.0]).all(|(a, b)| rel(*a, b) < 1e-9), "{got:?}");
}

/// Lines that do not join cut a U-shaped solid whose sides they leave in two parts, and a grid of
/// more pieces than a split makes is refused (#28993).
#[test]
fn split_body_by_sketch_lines_leaves_separate_parts_and_limits_the_pieces() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "U"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 15, "height": 10, "corner": [10, 5, 0], "operation": "cut"}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[-5, 10], [35, 10]], "ids": ["legs"]}));
    run(&mut s, "sketch.line", json!({"points": [[-5, 15], [35, 15]], "ids": ["tips"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_body", json!({"body": "U", "sketch": sk, "curves": ["legs", "tips"]}));
    let got = volumes_of(&s, "U");
    assert!(got.len() == 5 && got.iter().zip([500.0, 500.0, 500.0, 500.0, 2500.0]).all(|(a, b)| rel(*a, b) < 1e-9), "{got:?}");

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let mut ids = Vec::new();
    for i in 1..=16 {
        for (id, a, b) in [(format!("v{i}"), [2 * i, -1], [2 * i, 41]), (format!("h{i}"), [-1, 2 * i], [41, 2 * i])] {
            run(&mut s, "sketch.line", json!({"points": [a, b], "ids": [id]}));
            ids.push(id);
        }
    }
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.split_body", &json!({"body": "Plate", "sketch": sk, "curves": ids}));
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains("at most 256 pieces")), "{e:?}");
}

/// The pieces a split has keep their names, and a sketch on the face of one stays on it, when a line
/// is added to the split (#28993).
#[test]
fn a_sketch_on_a_split_face_stays_when_a_line_is_added() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[10, 5], [10, 25]], "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": [[25, 5], [25, 25]], "ids": ["b"]}));
    run(&mut s, "sketch.finish", json!({}));
    let split = run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "line": "a"}))["feature"].as_u64().unwrap();
    let cut = solidcraft_doc::appearance::face_index_at(s.world_state().unwrap().body("Block (1)").unwrap(), Vec3::new(10.0, 15.0, 10.0)).unwrap();
    let on = run(&mut s, "sketch.create", json!({"plane": {"face": [10, 15, 10], "body": "Block (1)", "index": cut}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": split, "command": "solid.split_body", "params": {"body": "Block", "sketch": sk, "line": "a", "curves": ["b"]}}),
    );
    run(&mut s, "sketch.edit", json!({"sketch": sk}));
    run(&mut s, "sketch.move", json!({"entities": ["a"], "translate": [2, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    let at = s.world_state().unwrap().sketch(on).unwrap().plane.origin;
    assert!((at.x - 12.0).abs() < 1e-9, "the sketch follows the cut to x = 12: {at:?}");
}

/// A line added to a split cuts after the ones it has, also after one that stops on a later line and
/// so waits for it: every piece keeps its name (#28993).
#[test]
fn a_line_added_to_a_split_leaves_its_pieces_their_names() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    for (id, a, b) in [("stem", [10, 15], [20, 15]), ("x10", [10, 5], [10, 25]), ("x25", [25, 5], [25, 25])] {
        run(&mut s, "sketch.line", json!({"points": [a, b], "ids": [id]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let split = run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sk, "curves": ["stem", "x10"]}))["feature"].as_u64().unwrap();
    let reach = |s: &Session| -> Vec<(f64, f64, f64)> {
        let state = s.world_state().unwrap();
        ["Block", "Block (1)", "Block (2)"]
            .map(|name| state.body(name).unwrap().body.exact_bounds().unwrap())
            .map(|b| (b.min.x, b.min.y, b.max.y))
            .to_vec()
    };
    let before = reach(&s);
    let params = json!({"body": "Block", "sketch": sk, "curves": ["stem", "x10", "x25"]});
    run(&mut s, "timeline.redefine", json!({"feature": split, "command": "solid.split_body", "params": params}));
    assert_eq!(volumes_of(&s, "Block").len(), 5);
    for (was, is) in before.iter().zip(reach(&s)) {
        // The new line may take a piece's far or near side in x, never its place across.
        assert!((was.1 - is.1).abs() < 1e-6 && (was.2 - is.2).abs() < 1e-6 && (was.0 < 5.0) == (is.0 < 5.0), "{before:?} became {:?}", reach(&s));
    }
}

/// A surface body, too, is cut by curves that do not join, into its regions (#28993).
#[test]
fn split_a_surface_body_by_sketch_curves_that_do_not_join() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Base", "curves": ["l"], "distance": 30, "body_name": "Sheet"}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[10, -40], [10, 40]], "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": [[25, -40], [25, 40]], "ids": ["b"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_body", json!({"body": "Sheet", "sketch": sk, "curves": ["a", "b"]}));
    let state = s.world_state().unwrap();
    let mut areas: Vec<f64> = state.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().area).collect();
    areas.sort_by(f64::total_cmp);
    assert!(areas.len() == 3 && areas.iter().zip([300.0, 450.0, 450.0]).all(|(a, b)| rel(*a, b) < 1e-9), "{areas:?}");
}

/// Split Body by a fit spline through five points: each piece holds one face where the spline cut
/// it, as Surface Extrude's wall of it is one face, where it held one per span the box crosses
/// (four); `whole_curves: false` cuts with a face per span; a split saved before (no field) keeps
/// its faces, through a reopening and an Edit Feature; the pieces are the same either way.
#[test]
fn split_body_by_a_spline_cuts_one_face_per_side() {
    let make = |extra: Value| -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[-10, 15], [5, 22], [20, 8], [35, 20], [50, 12]], "ids": ["s1"]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"body": "Block", "sketch": sk, "line": "s1", "name": "Split1"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(&mut s, "solid.split_body", p);
        s
    };
    let faces = |s: &Session| {
        let st = s.world_state().unwrap();
        let mut v: Vec<usize> = st.bodies.iter().filter(|b| b.name.starts_with("Block")).map(|b| b.body.face_count()).collect();
        v.sort_unstable();
        v
    };
    let whole = make(json!({}));
    let spans = make(json!({"whole_curves": false}));
    let (w, a) = (faces(&whole), faces(&spans));
    assert_eq!(w.len(), 2);
    assert_eq!(a.iter().map(|n| n - 3).collect::<Vec<_>>(), w, "one cut face where four spans cut: {w:?} and {a:?}");
    let (vw, va) = (volumes_of(&whole, "Block"), volumes_of(&spans, "Block"));
    assert!(vw.iter().zip(&va).all(|(x, y)| rel(*x, *y) < 1e-9), "{vw:?} and {va:?}");
    // A design saved before the field: its split has none, and keeps a face per span.
    let mut old: Value = serde_json::from_str(&whole.doc.to_json()).unwrap();
    for feature in old["features"].as_array_mut().unwrap() {
        if feature["type"] == "split" {
            feature.as_object_mut().unwrap().remove("whole_curves");
        }
    }
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    assert_eq!(faces(&reopened), a, "a split saved before keeps its faces");
    let sk = reopened.doc.find_feature("Cut").unwrap().id;
    run(
        &mut reopened,
        "timeline.redefine",
        json!({"feature": "Split1", "command": "solid.split_body", "params": {"body": "Block", "sketch": sk, "line": "s1"}}),
    );
    assert_eq!(faces(&reopened), a, "Edit Feature keeps the faces the split has");
    let cold = Session::new(solidcraft_doc::Document::from_json(&whole.doc.to_json()).unwrap());
    assert_eq!(faces(&cold), w);
}

/// A 10 mm block in a new component, then the design's root active again.
fn block_in_component(s: &mut Session) -> (u64, u64) {
    let created = run(s, "component.create", json!({"name": "Part"}));
    let component = created["component"].as_u64().unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(s, "component.activate", json!({"component": 0}));
    (component, occurrence)
}

fn body_components(s: &Session) -> Vec<(String, u64)> {
    let st = s.model.state();
    let mut v: Vec<(String, u64)> = st.bodies.iter().map(|b| (b.name.clone(), s.doc.model_body_component(b))).collect();
    v.sort();
    v
}

/// Split Body made while another component is active: every piece stays in the component the
/// body belongs to (an imported part split from the design's root, #2979), not only the first.
#[test]
fn split_body_pieces_stay_in_the_component_of_the_split_body() {
    let mut s = Session::default();
    let (component, _) = block_in_component(&mut s);
    run(&mut s, "solid.split_body", json!({"body": "Block", "plane": {"origin": [4, 0, 0], "normal": [1, 0, 0]}}));
    assert_eq!(body_components(&s), [("Block".to_string(), component), ("Block (1)".to_string(), component)]);
    // The design's owner sets agree.
    let st = s.model.state();
    assert_eq!(s.doc.body_owners(&st), std::collections::HashSet::from([component]));
}

/// A design placing more than the placement walk reaches (#34440): the world, and so
/// `inspect.measure`, has only the bodies of the placements walked, and the reply says the rest
/// are left out of its count and totals rather than give short totals as the whole design's. Made
/// with depth, the walk's other limit, which `placements_complete` checks the same way as the
/// 100,000 placements of the report: a chain of components one inside the next down to the
/// deepest level the walk places, with the part's occurrence moved into the last of them, whose
/// children the walk does not expand. Bodies named one by one are measured without the warning.
#[test]
fn measuring_an_assembly_past_the_walks_limit_says_bodies_are_left_out() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Base"}));
    let (component, occurrence) = block_in_component(&mut s);
    let whole = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(whole["body_count"], 2, "{whole}");
    assert!((whole["total"]["volume_mm3"].as_f64().unwrap() - 9000.0).abs() < 1e-6, "{whole}");
    assert!(whole.get("warnings").is_none(), "{whole}");
    // Levels 0..=64: the occurrence of level k has a path k + 1 long, so the last one's path is
    // MAX_PLACEMENT_DEPTH + 1 long and the walk places it but nothing inside it.
    let depth = solidcraft_doc::MAX_PLACEMENT_DEPTH as u64;
    let doc = s.doc_mut();
    for level in 0..=depth {
        let (id, parent) = (1000 + level, if level == 0 { 0 } else { 1000 + level - 1 });
        doc.components.push(solidcraft_doc::Component { id, name: format!("L{level}"), parent, ..Default::default() });
        // From JSON, so a field another change adds to occurrences takes its default here.
        let placed = json!({"id": 5000 + level, "component": id, "parent": parent, "name": format!("L{level}")});
        doc.occurrences.push(serde_json::from_value(placed).unwrap());
    }
    doc.components.iter_mut().filter(|c| c.id == component).for_each(|c| c.parent = 1000 + depth);
    doc.occurrences.iter_mut().filter(|o| o.id == occurrence).for_each(|o| o.parent = 1000 + depth);
    assert!(!s.doc.placements_complete());
    let short = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(short["body_count"], 1, "{short}");
    assert!((short["total"]["volume_mm3"].as_f64().unwrap() - 8000.0).abs() < 1e-6, "{short}");
    let said =
        |reply: &Value| reply["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().unwrap_or_default().contains("100000 placements")));
    assert!(said(&short), "{short}");
    for asked in [json!({"count_only": true}), json!({"names_only": true}), json!({"within": {"min": [-100, -100, -100], "max": [100, 100, 100]}})] {
        let reply = run(&mut s, "inspect.measure", asked.clone());
        assert!(said(&reply), "{asked}: {reply}");
    }
    let named = run(&mut s, "inspect.measure", json!({"bodies": ["Base"]}));
    assert!(named.get("warnings").is_none(), "{named}");
}

/// The same for a body moved into a component after it was made.
#[test]
fn split_body_piece_of_a_body_moved_into_a_component_stays_there() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let created = run(&mut s, "component.from_bodies", json!({"bodies": ["Block"]}));
    let component = created["components"][0]["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.split_body", json!({"body": "Block", "plane": {"origin": [4, 0, 0], "normal": [1, 0, 0]}}));
    assert_eq!(body_components(&s), [("Block".to_string(), component), ("Block (1)".to_string(), component)]);
}

/// The pieces of a body in a placed component are shown where the body was.
#[test]
fn split_body_pieces_are_shown_where_the_body_was() {
    let mut s = Session::default();
    let (_, occurrence) = block_in_component(&mut s);
    // The design's first part is grounded when it is made.
    run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [30, 0, 0], "capture": false}));
    let before = s.world_state().unwrap().body("Block").unwrap().mesh().bounds();
    run(&mut s, "solid.split_body", json!({"body": "Block", "plane": {"origin": [34, 0, 0], "normal": [1, 0, 0]}}));
    let world = s.world_state().unwrap();
    let (a, b) = (world.body("Block").unwrap().mesh().bounds(), world.body("Block (1)").unwrap().mesh().bounds());
    // Together the pieces fill the block where it was shown, each on one side of the cut.
    for p in [a, b] {
        assert!(p.min.x >= before.min.x - 1e-6 && p.max.x <= before.max.x + 1e-6, "{p:?} outside {before:?}");
    }
    assert!((a.min.x.min(b.min.x) - before.min.x).abs() < 1e-6 && (a.max.x.max(b.max.x) - before.max.x).abs() < 1e-6);
}

#[test]
fn split_body_keep_name_at_uses_the_placed_bodys_frame() {
    let mut s = Session::default();
    let (_, occurrence) = block_in_component(&mut s);
    run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [30, 0, 0], "capture": true}));
    run(&mut s, "solid.split_body", json!({"body": "Block", "plane": {"origin": [34, 0, 0], "normal": [1, 0, 0]}, "keep_name_at": [31, 5, 5]}));
    let world = s.world_state().unwrap();
    let named = world.body("Block").unwrap().body.exact_bounds().unwrap();
    let other = world.body("Block (1)").unwrap().body.exact_bounds().unwrap();
    assert!((named.min.x - 30.0).abs() < 1e-6 && (named.max.x - 34.0).abs() < 1e-6, "{named:?}");
    assert!((other.min.x - 34.0).abs() < 1e-6 && (other.max.x - 40.0).abs() < 1e-6, "{other:?}");
}

#[test]
fn split_body_redefine_resolves_the_active_components_split_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Earlier"}));
    let cut = |x| json!({"origin": [x, 0, 0], "normal": [1, 0, 0]});
    let earlier = run(&mut s, "solid.split_body", json!({"body": "Earlier", "plane": cut(4)}))["feature"].as_u64().unwrap();
    run(&mut s, "timeline.rename", json!({"feature": earlier, "name": "NamedCut"}));
    let part = run(&mut s, "component.create", json!({"name": "Placed"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [30, 0, 0], "capture": true, "move_grounded": true}));
    let f = run(&mut s, "solid.split_body", json!({"body": "Block", "plane": cut(34), "keep_name_at": [31, 5, 5]}))["feature"].as_u64().unwrap();
    run(&mut s, "timeline.rename", json!({"feature": f, "name": "NamedCut"}));
    let edit = json!({"body": "Block", "plane": cut(34), "keep_name_at": [38, 5, 5]});
    let result = run(&mut s, "timeline.redefine", json!({"feature": "NamedCut", "command": "solid.split_body", "params": edit}));
    assert_eq!(result["feature"], f);
    let named = s.world_state().unwrap().body("Block").unwrap().body.exact_bounds().unwrap();
    assert!((named.min.x - 34.0).abs() < 1e-6 && (named.max.x - 40.0).abs() < 1e-6, "{named:?}");
}

#[test]
fn split_body_saved_planes_only_refer_to_the_trim_being_edited() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 4, "height": 5, "body_name": "Block"}));
    let reuse = json!({"body": "Block", "trim_planes": [{"saved_plane": 0}]});
    assert!(s.execute("solid.split_body", &reuse).is_err());
    let trim = run(
        &mut s,
        "solid.split_body",
        json!({"body": "Block", "trim_planes": [{"origin": [3,0,0], "normal": [1,0,0]}], "trim_piece": {"sides": [true]}}),
    );
    let before = s.doc.to_json();
    for invalid in [json!({"saved_plane": 1}), json!({"saved_plane": -1}), json!({"saved_plane": 0, "normal": [1,0,0]})] {
        let params = json!({"body": "Block", "trim_planes": [invalid]});
        let edit = json!({"feature": trim["feature"], "command": "solid.split_body", "params": params});
        assert!(s.execute("timeline.redefine", &edit).is_err());
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn split_body_plane_trim_resolves_world_planes_on_a_placed_part() {
    for edit_in_part in [false, true] {
        let mut s = Session::default();
        let (component, occurrence) = block_in_component(&mut s);
        run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [30, 0, 0], "capture": true}));
        if edit_in_part {
            run(&mut s, "component.activate", json!({"component": component}));
        }
        let split = run(
            &mut s,
            "solid.split_body",
            json!({
                "body": "Block", "trim_planes": [{"origin": [34, 0, 0], "normal": [1, 0, 0]}], "trim_piece": {"sides": [true]}
            }),
        );
        let params = json!({"body": "Block", "trim_planes": [{"saved_plane": 0}], "trim_piece": {"sides": [true]}});
        run(&mut s, "timeline.redefine", json!({"feature": split["feature"], "command": "solid.split_body", "params": params}));
        assert_eq!(body_components(&s), [("Block".to_string(), component)]);
        let world = s.world_state().unwrap();
        let bounds = world.body("Block").unwrap().mesh().bounds();
        assert!((bounds.min.x - 34.0).abs() < 1e-6 && (bounds.max.x - 40.0).abs() < 1e-6, "{bounds:?}");
    }
}

#[test]
fn split_body_plane_trim_maps_object_expression_origins() {
    let mut s = Session::default();
    let (component, occurrence) = block_in_component(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [30, 0, 0], "capture": true, "move_grounded": true}));
    run(&mut s, "component.activate", json!({"component": component}));
    run(
        &mut s,
        "solid.split_body",
        json!({
            "body": "Block",
            "trim_planes": [{"origin": {"x": "34 mm", "y": "0 mm", "z": "0 mm"}, "normal": [1, 0, 0]}],
            "trim_piece": {"sides": [true]}
        }),
    );
    let kept = s.world_state().unwrap().body("Block").unwrap().body.exact_bounds().unwrap();
    assert!((kept.min.x - 34.0).abs() < 1e-6 && (kept.max.x - 40.0).abs() < 1e-6, "{kept:?}");
}

/// #29393: a cut made in the root that keeps what it takes from a body of a placed part, in two
/// pieces: each piece is a body of the part, shown where the material was. The 10 mm block is
/// shown at x 30..40; two 2 × 2 holes through it, at x 31..33 and 36..38, keep 2 × 2 × 10 = 40 mm³
/// each.
#[test]
fn material_a_root_cut_keeps_in_two_pieces_of_a_placed_part_stays_in_the_part() {
    let mut s = Session::default();
    let (component, occurrence) = block_in_component(&mut s);
    run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [30, 0, 0], "capture": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Holes"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [31, 2], "p1": [33, 4]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [36, 6], "p1": [38, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Holes", "distance": 10, "operation": "cut", "targets": ["Block"], "keep_removed": true}));
    let world = s.world_state().unwrap();
    let mut kept: Vec<[f64; 2]> = Vec::new();
    for b in world.bodies.iter().filter(|b| b.name != "Block") {
        let bounds = b.mesh().bounds();
        kept.push([bounds.min.x, bounds.max.x].map(|x| (x * 1e6).round() / 1e6));
        assert!((solidcraft_kernel::measure(&b.body).unwrap().volume - 40.0).abs() < 1e-6, "{}", b.name);
    }
    kept.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(kept, [[31.0, 33.0], [36.0, 38.0]]);
    assert!(body_components(&s).iter().all(|(_, c)| *c == component), "{:?}", body_components(&s));
}

/// #29393: the material a cut keeps from a body moved into a component the older way (with a
/// saved offset) is shown where it was taken from. The block is shown 30 mm along x; a 2 × 2 hole
/// through it at x 31..33 keeps a 40 mm³ body there, not at x 1..3.
#[test]
fn material_a_cut_keeps_from_a_body_with_a_legacy_offset_is_shown_where_it_was() {
    let mut s = Session::default();
    let (component, _) = block_in_component(&mut s);
    let mut offset = crate::doc::IDENTITY;
    offset[3][0] = 30.0;
    s.doc_mut().body_offsets.insert("Block".into(), offset);
    s.refresh();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [31, 2], "p1": [33, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Hole", "distance": 10, "operation": "cut", "targets": ["Block"], "keep_removed": true, "body_name": "Core"}),
    );
    let world = s.world_state().unwrap();
    let bounds = |name: &str| {
        let b = world.body(name).unwrap().mesh().bounds();
        [b.min.x, b.max.x, b.min.y, b.max.y].map(|x| (x * 1e6).round() / 1e6)
    };
    assert_eq!(bounds("Block"), [30.0, 40.0, 0.0, 10.0]);
    assert_eq!(bounds("Core"), [31.0, 33.0, 2.0, 4.0]);
    assert!((solidcraft_kernel::measure(&world.body("Core").unwrap().body).unwrap().volume - 40.0).abs() < 1e-6);
    assert_eq!(body_components(&s), [("Block".to_string(), component), ("Core".to_string(), component)]);
}

#[test]
fn split_body_twice_and_join_keep_a_legacy_body_offset() {
    let mut s = Session::default();
    let (component, _) = block_in_component(&mut s);
    let mut offset = crate::doc::IDENTITY;
    offset[3][0] = 30.0;
    s.doc_mut().body_offsets.insert("Block".into(), offset);
    s.refresh();

    run(&mut s, "solid.split_body", json!({"body": "Block", "plane": {"origin": [34, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut s, "solid.split_body", json!({"body": "Block (1)", "plane": {"origin": [32, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut s, "solid.combine", json!({"target": "Block (1)", "tools": ["Block (1) (1)"], "operation": "join"}));

    assert_eq!(body_components(&s), [("Block".to_string(), component), ("Block (1)".to_string(), component)]);
    let world = s.world_state().unwrap();
    for (name, xmin, xmax, volume) in [("Block", 34.0, 40.0, 600.0), ("Block (1)", 30.0, 34.0, 400.0)] {
        let body = world.body(name).unwrap();
        let bounds = body.mesh().bounds();
        assert!((bounds.min.x - xmin).abs() < 1e-6 && (bounds.max.x - xmax).abs() < 1e-6, "{name}: {bounds:?}");
        let measured = solidcraft_kernel::measure(&body.body).unwrap().volume;
        assert!((measured - volume).abs() < 1e-6, "{name}: {measured}");
    }
}

/// Split Body of a body of two separate pieces joined into one (#6738): a plane through both
/// pieces splits it, and each half keeps the half of both pieces. The reporter's flow: one
/// sketch with two squares 20 mm across and 30 mm apart, both extruded 10 mm as New Body, then
/// Combine (join). The split used to stop with "the tool does not split the body".
#[test]
fn split_body_of_a_body_of_two_pieces_splits_both() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sketch1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [50, 0], "p1": [70, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 10, "operation": "new"}));
    run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Body2"], "operation": "join"}));
    // One body of two pieces before the split.
    let st = s.world_state().unwrap();
    assert_eq!(st.bodies.len(), 1, "{:?}", st.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    assert_eq!(st.bodies[0].body.lumps().unwrap().len(), 2);
    // A plane through the middle of both squares (the extrusion is 10 mm tall).
    run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}}));
    let st = s.world_state().unwrap();
    assert_eq!(st.bodies.len(), 2, "{:?}", st.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    for b in &st.bodies {
        // Each half holds the half of both squares: two pieces, half the body each.
        assert!(rel(solidcraft_kernel::measure(&b.body).unwrap().volume, 4000.0) < 1e-6, "{}", b.name);
        assert_eq!(b.body.lumps().unwrap().len(), 2, "{}", b.name);
    }
}

/// #11226, #7514: a plane that lies on a face of the body, or misses the body, has the whole body
/// on one side, so nothing is split off. The refusal said only "the tool does not split the
/// body"; it says where the plane came from, names the body, and says that all of the body is on
/// one side of the plane.
#[test]
fn split_body_by_a_plane_that_does_not_cut_the_body_says_the_body_is_on_one_side() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    let why = "does not cut `Block`: the whole body is on one side of it";
    // The box stands on z = 0 and ends at z = 30: on its top, above it, on its bottom, below it.
    for z in [30.0, 45.0, 0.0, -5.0] {
        let plane = json!({"origin": [0, 0, z], "normal": [0, 0, 1]});
        let e = s.execute("solid.split_body", &json!({"body": "Block", "plane": plane})).unwrap_err().to_string();
        assert!(e.contains(&format!("the splitting plane {why}")), "z = {z}: {e}");
    }
    // The bottom face of a lid standing on the box, used as a plane: it lies on the box's top.
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 5, "corner": [0, 0, 30], "body_name": "Lid"}));
    let by_face = json!({"body": "Block", "tool": {"body": "Lid", "point": [5, 10, 30]}, "tool_plane": true});
    let e = s.execute("solid.split_body", &by_face).unwrap_err().to_string();
    assert!(e.contains(&format!("the plane of the tool face {why}")), "{e}");
    // A sketch line along the box's side at x = 10, and one beside the box at x = 14.
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 25]], "ids": ["side"]}));
    run(&mut s, "sketch.line", json!({"points": [[14, -5], [14, 25]], "ids": ["beside"]}));
    run(&mut s, "sketch.finish", json!({}));
    for line in ["side", "beside"] {
        let e = s.execute("solid.split_body", &json!({"body": "Block", "sketch": sk, "line": line})).unwrap_err().to_string();
        assert!(e.contains(&format!("the plane through the sketch line {why}")), "{line}: {e}");
    }
    // The box and the lid are as they were, and a plane through the box still splits it.
    assert_eq!(s.world_state().unwrap().bodies.len(), 2);
    run(&mut s, "solid.split_body", json!({"body": "Block", "plane": {"origin": [0, 0, 10], "normal": [0, 0, 1]}}));
    assert_eq!(s.world_state().unwrap().bodies.len(), 3);
}

/// A cap: a plate, a skirt round its edge and a tube through a hole in the plate.
fn cap(s: &mut Session) {
    run(s, "solid.cylinder", json!({"radius": 50, "height": 15, "base": [0, 0, 0], "body_name": "Cap"}));
    run(s, "solid.cylinder", json!({"radius": 46, "height": 20, "base": [0, 0, 2], "operation": "cut", "targets": ["Cap"]}));
    run(s, "solid.box", json!({"length": 20, "width": 20, "height": 40, "corner": [-10, -10, 0], "operation": "join", "targets": ["Cap"]}));
    run(s, "solid.box", json!({"length": 16, "width": 16, "height": 60, "corner": [-8, -8, -10], "operation": "cut", "targets": ["Cap"]}));
}

/// Split Body at the plate's inner face (#6762): the skirt and the tube above it do not touch, so
/// they are two bodies, not one body of two pieces. The plate keeps the name it had, `Cap (1)`;
/// the pieces' volumes are the analytic ones and add up to the cap's (a slab would add 3.5e-4 of
/// it). The same with the plane the dialog sends for the picked face, tilted about 2e-15 by
/// rounding: no slab is left under the face to join the skirt and the tube.
#[test]
fn split_body_makes_each_piece_that_does_not_touch_a_body() {
    let picked = json!({"origin": [-27.14101384226774, -19.861536909343386, 1.9999999999997158], "normal": [-2.164854201260163e-15, -3.46457633831685e-16, 1]});
    for plane in [json!({"origin": [0, 0, 2], "normal": [0, 0, 1]}), picked] {
        let mut s = Session::default();
        cap(&mut s);
        let whole = solidcraft_kernel::measure(&s.world_state().unwrap().body("Cap").unwrap().body).unwrap().volume;
        run(&mut s, "solid.split_body", json!({"body": "Cap", "plane": plane}));
        let st = s.world_state().unwrap();
        let volume = |n: &str| solidcraft_kernel::measure(&st.body(n).unwrap().body).unwrap().volume;
        let names: Vec<&str> = st.bodies.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["Cap", "Cap (1)", "Cap (2)"], "{plane}");
        assert!(st.bodies.iter().all(|b| b.body.lumps().unwrap().len() == 1), "{plane}");
        let (plate, skirt, tube) = (PI * 2500.0 * 2.0 - 16.0 * 16.0 * 2.0, PI * (2500.0 - 2116.0) * 13.0, (400.0 - 256.0) * 38.0);
        assert!(rel(volume("Cap (1)"), plate) < 1e-3, "{plane}: {}", volume("Cap (1)"));
        let mut upper = [volume("Cap"), volume("Cap (2)")];
        upper.sort_by(f64::total_cmp);
        assert!(rel(upper[0], tube) < 1e-3 && rel(upper[1], skirt) < 1e-3, "{plane}: {upper:?}");
        let total: f64 = names.iter().map(|n| volume(n)).sum();
        assert!(rel(total, whole) < 1e-5, "{plane}: {total} vs {whole}");
    }
}

/// A variable round of a cone's top rim (r 3 to 0.5), 0.07 at the rim's start, 0.14 halfway
/// round and 0.07 back at the start, builds at every height: the cone's three faces and the
/// round as two, its volume between the constant rounds' of 0.07 and 0.14. The law's corner at
/// the start is on the rim's seam, so the round's ends meet along the rim but not across it.
/// The rim dropped onto the round started at whichever end the point solve gave; at heights 30
/// and 1000 that was the end the rim leaves from, the split at the law's corners cut both faces
/// to one side, and the round was refused ("lies on no free piece", #26782).
#[test]
fn a_variable_round_peaking_halfway_round_a_cone_rim_builds_at_every_height() {
    for height in [30.0, 300.0, 1000.0] {
        let cone = || {
            let mut s = Session::default();
            run(&mut s, "solid.cone", json!({"radius": 3, "top_radius": 0.5, "height": height, "base": [0, 0, 0], "body_name": "C"}));
            s
        };
        let rim = json!([[0.0, -0.5, height]]);
        let vol = |s: &Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("C").unwrap().body).unwrap().volume;
        let constant = |r: f64| {
            let mut s = cone();
            run(&mut s, "solid.fillet", json!({"edges": rim, "radius": r}));
            vol(&s)
        };
        let (v07, v14) = (constant(0.07), constant(0.14));
        let mut s = cone();
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": rim, "radius": 0.07, "type": "variable", "radius2": 0.07, "start": [0.5, 0.0, height], "mid": [[0.5, 0.14]]}),
        );
        let v = vol(&s);
        assert!(v14 < v && v < v07, "height {height}: {v} not between {v14} and {v07}");
        assert_eq!(s.world_state().unwrap().body("C").unwrap().body.face_count(), 5, "height {height}");
    }
}

/// Fillet types: chord length (radius from the face angle) and a radius varying along the
/// edge; volumes from the removed material.
#[test]
fn chord_and_variable_fillets() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "B"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 10, 30]], "radius": 4, "type": "chord"}));
    let r = 4.0 / 2f64.sqrt();
    let v = solidcraft_kernel::measure(&s.world_state().unwrap().body("B").unwrap().body).unwrap().volume;
    assert!(rel(v, 6000.0 - (1.0 - PI / 4.0) * r * r * 20.0) < 1e-4, "{v}");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "B"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 10, 30]], "radius": 2, "type": "variable", "radius2": 5, "start": [10, 0, 30]}));
    let v = solidcraft_kernel::measure(&s.world_state().unwrap().body("B").unwrap().body).unwrap().volume;
    let removed = (1.0 - PI / 4.0) * 20.0 * (4.0 + 10.0 + 25.0) / 3.0;
    assert!(rel(v, 6000.0 - removed) < 1e-4, "{v}");
    assert!(s.execute("solid.fillet", &json!({"edges": [[10, 10, 30]], "radius": 2, "type": "variable"})).is_err());
    // Down to zero at the far end: the round closes to the corner.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "B"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 10, 30]], "radius": 4, "type": "variable", "radius2": 0, "start": [10, 0, 30]}));
    let v = solidcraft_kernel::measure(&s.world_state().unwrap().body("B").unwrap().body).unwrap().volume;
    assert!(rel(v, 6000.0 - (1.0 - PI / 4.0) * 20.0 * 16.0 / 3.0) < 1e-4, "{v}");
    // A radius through a middle point (a user parameter), straight between: 2 → 4 → 2.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "B"}));
    run(&mut s, "parameters.add", json!({"name": "waist", "expression": "4 mm"}));
    run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[10, 10, 30]], "radius": 2, "type": "variable", "radius2": 2, "start": [10, 0, 30], "mid": [[0.5, "waist"]]}),
    );
    let vol = |s: &Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("B").unwrap().body).unwrap().volume;
    // Integrating the union of the rolling balls, as in the kernel's corner-law test.
    // Compare the removed material directly, so the surrounding 6000 mm³ cannot mask an error.
    let removed = 6000.0 - vol(&s);
    assert!(rel(removed, 39.541034) < 1e-4, "{removed}");
    run(&mut s, "parameters.change", json!({"name": "waist", "expression": "3 mm"}));
    assert!(rel(6000.0 - vol(&s), 27.093682) < 1e-4, "{}", vol(&s));
    assert!(
        s.execute(
            "solid.fillet",
            &json!({"edges": [[10, 10, 30]], "radius": 2, "type": "variable", "radius2": 2, "start": [10, 0, 30], "mid": [[1.5, 3]]})
        )
        .is_err()
    );
}

/// Both distance expressions and the side swap survive a design round trip.
#[test]
fn two_distance_fillet_reopens_and_rebuilds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":21,"width":13,"height":9,"body_name":"Block"}));
    run(&mut s, "parameters.add", json!({"name":"side","expression":"2 mm"}));
    let params = json!({"type":"two_distance","edges":[[21,6.5,9]],"distance":"5 mm","distance2":"side","flip":true,"name":"Round"});
    run(&mut s, "solid.fillet", params);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let round = reopened.doc.find_feature("Round").unwrap();
    assert!(matches!(&round.kind, solidcraft_doc::FeatureKind::Fillet {
        style: solidcraft_doc::FilletStyle::TwoDistance { distance2, flip: true }, ..
    } if distance2.as_str() == "side"));
    let expected = |d: f64| 21.0 * 13.0 * 9.0 - 13.0 * 5.0 * d * (1.0 - PI / 4.0);
    assert!((volume(&mut reopened) - expected(2.0)).abs() < 1e-3);
    run(&mut reopened, "parameters.change", json!({"name":"side","expression":"3 mm"}));
    assert!((volume(&mut reopened) - expected(3.0)).abs() < 1e-3);
}

#[cfg(feature = "solidcore")]
/// Components export as a STEP assembly: products, occurrences, placements.
#[test]
fn components_export_as_step_assembly() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5, "name": "Plate"}));
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10, "base": [5, 5, 5]}));
    run(&mut s, "occurrence.copy", json!({"component": "Pin", "translate": [20, 0, 0]}));
    let want: f64 = s.world_state().unwrap().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
    let imp = step_round_trip(&mut s, "asm");
    assert_eq!(imp.bodies.len(), 3, "{:?}", imp.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    let got: f64 = imp.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
    assert!(rel(got, want) < 1e-4, "{got} vs {want}");
    let root = &imp.tree[0];
    assert_eq!(root.children.len(), 2);
    assert!(root.children.iter().all(|c| c.name == "Pin"));
    // The second pin sits 20 mm along X from the first.
    let xs: Vec<f64> = imp
        .bodies
        .iter()
        .filter(|b| b.path.last().is_some_and(|p| p == "Pin"))
        .map(|b| solidcraft_kernel::measure(&b.body).unwrap().centroid.x)
        .collect();
    assert_eq!(xs.len(), 2);
    assert!(((xs[0] - xs[1]).abs() - 20.0).abs() < 1e-6, "{xs:?}");
}

#[cfg(feature = "solidcore")]
/// #31153: `instance_suffix: false` omits the `:1`, `:2` occurrence index suffix on exported STEP
/// assembly occurrence names while preserving clean base names (including component names that
/// themselves contain `:n`), keeping `:n` as the default.
#[test]
fn step_assembly_export_can_omit_occurrence_instance_suffix() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5, "name": "Plate"}));
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10, "base": [5, 5, 5]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Pin", "translate": [20, 0, 0]}));
    run(&mut s, "component.create", json!({"name": "Ratio 2:1"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4}));

    let dir = tempfile::tempdir().unwrap();
    let default_path = dir.path().join("default.step");
    let clean_path = dir.path().join("clean.step");
    let via_export = dir.path().join("via-export.step");

    run(&mut s, "file.export_step", json!({"path": default_path}));
    let default_text = std::fs::read_to_string(&default_path).unwrap();
    assert!(default_text.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE('Pin:1','Pin:1',"), "{default_text}");
    assert!(default_text.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE('Pin:2','Pin:2',"), "{default_text}");
    assert!(default_text.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE('Ratio 2:1:1','Ratio 2:1:1',"), "{default_text}");

    run(&mut s, "file.export_step", json!({"path": clean_path, "instance_suffix": false}));
    let clean_text = std::fs::read_to_string(&clean_path).unwrap();
    assert_eq!(clean_text.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE('Pin','Pin',").count(), 2, "{clean_text}");
    assert!(!clean_text.contains("Pin:1") && !clean_text.contains("Pin:2"), "{clean_text}");
    assert!(clean_text.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE('Ratio 2:1','Ratio 2:1',"), "{clean_text}");
    assert!(!clean_text.contains("Ratio 2:1:1"), "{clean_text}");

    // `file.export` honours `instance_suffix` for STEP (both native and cadmpeg writers) and ignores it for non-STEP formats.
    run(&mut s, "file.export", json!({"path": via_export, "instance_suffix": false}));
    let export_text = std::fs::read_to_string(&via_export).unwrap();
    assert_eq!(export_text.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE('Pin','Pin',").count(), 2, "{export_text}");
    let cadmpeg_default = dir.path().join("cadmpeg-default.step");
    let cadmpeg_clean = dir.path().join("cadmpeg-clean.step");
    run(&mut s, "file.export", json!({"path": cadmpeg_default, "writer": "cadmpeg"}));
    let cadmpeg_default_text = std::fs::read_to_string(&cadmpeg_default).unwrap();
    assert!(cadmpeg_default_text.contains("Pin:1") && cadmpeg_default_text.contains("Pin:2"), "{cadmpeg_default_text}");
    run(&mut s, "file.export", json!({"path": cadmpeg_clean, "writer": "cadmpeg", "instance_suffix": false}));
    let cadmpeg_clean_text = std::fs::read_to_string(&cadmpeg_clean).unwrap();
    assert!(!cadmpeg_clean_text.contains("Pin:1") && !cadmpeg_clean_text.contains("Pin:2"), "{cadmpeg_clean_text}");
    assert!(cadmpeg_clean_text.contains("Ratio 2:1") && !cadmpeg_clean_text.contains("Ratio 2:1:1"), "{cadmpeg_clean_text}");
    let bad_err = s.execute("file.export_step", &json!({"path": clean_path, "instance_suffix": "no"})).unwrap_err().to_string();
    assert!(bad_err.contains("instance_suffix"), "{bad_err}");
    let products_path = dir.path().join("products-refused.step");
    std::fs::write(&products_path, b"keep").unwrap();
    let products_params = json!({"path": products_path, "structure": "products", "instance_suffix": false});
    let products_err = s.execute("file.export_step", &products_params).unwrap_err().to_string();
    assert!(products_err.contains("structure") && products_err.contains("instance_suffix"), "{products_err}");
    assert_eq!(std::fs::read(&products_path).unwrap(), b"keep");
    run(&mut s, "file.export", json!({"path": dir.path().join("part.obj"), "instance_suffix": "no"}));

    // The clean STEP assembly still round-trips with every body and both placements intact.
    let imp = solidcraft_kernel::step_import(&clean_text).unwrap();
    assert_eq!(imp.bodies.len(), 4);
}

#[cfg(feature = "solidcore")]
/// A design file whose occurrence turns by a rotation written to five decimals (0.86603 for
/// cos 30°) opens, as the document takes a rotation within its tolerance, and so its STEP
/// assembly is written too, each part where the design shows it.
#[test]
fn components_export_as_step_assembly_with_a_rounded_rotation() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5, "name": "Plate"}));
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10, "base": [5, 5, 5]}));
    run(&mut s, "occurrence.copy", json!({"component": "Pin", "translate": [20, 0, 0]}));
    let mut doc = s.design().into_owned();
    let (cos, sin) = (0.86603, 0.5);
    let copy = doc.occurrences.last_mut().unwrap();
    copy.transform = [[cos, sin, 0.0, 0.0], [-sin, cos, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [20.0, 0.0, 0.0, 1.0]];
    let doc = solidcraft_io::read_design(&solidcraft_io::write_design(&doc).unwrap()).unwrap();
    let mut s = Session::opened(doc, None);
    let centroids = |bodies: Vec<&solidcraft_kernel::Body>| {
        let mut c: Vec<[f64; 3]> = bodies.into_iter().map(|b| solidcraft_kernel::measure(b).unwrap().centroid).map(|c| [c.x, c.y, c.z]).collect();
        c.sort_by(|a, b| a[0].total_cmp(&b[0]));
        c
    };
    let want = centroids(s.world_state().unwrap().bodies.iter().map(|b| &b.body).collect());
    let imp = step_round_trip(&mut s, "asm-rounded");
    let got = centroids(imp.bodies.iter().map(|b| &b.body).collect());
    assert_eq!(got.len(), 3);
    assert!(got.iter().zip(&want).all(|(g, w)| g.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-3)), "{got:?} vs {want:?}");
}

/// A face extrude follows its face when earlier features change.
#[test]
fn face_extrude_follows_edits() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Base"}));
    run(&mut s, "solid.extrude", json!({"face": [20, 15, 20], "distance": 10, "operation": "join", "name": "Pad"}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 30.0) < 1e-6);
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "25", "length": "50"}}));
    assert!(rel(volume(&mut s), 50.0 * 30.0 * 35.0) < 1e-6, "{}", volume(&mut s));
    // A face revolved about a line: Pappus (area × centroid path).
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let before = volume(&mut s);
    run(
        &mut s,
        "solid.revolve",
        json!({"face": [40, 15, 10], "axis": {"origin": [40, 0, 30], "dir": [0, 1, 0]}, "angle": "90 deg", "operation": "new"}),
    );
    let added = volume(&mut s) - before;
    let want = 30.0 * 20.0 * 20.0 * PI / 2.0;
    assert!(rel(added, want) < 1e-4, "{added} vs {want}");
}

/// A look assigned as an `appearance` with a `color` keeps any name, an empty one or one with a
/// control character too. Pick Up and Copy give that look back, name and all, and Paste assigns
/// it to another body; the `name` rule for a label typed in does not refuse it.
#[test]
fn a_look_with_any_name_assignment_keeps_can_be_picked_up_copied_and_pasted() {
    for name in ["", "Red\u{1}Ink", "Tab\tName"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
        run(&mut s, "solid.box", json!({"corner": [40, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Other", "operation": "new"}));
        run(&mut s, "appearance.assign", json!({"bodies": ["Block"], "appearance": name, "color": "#d01c1c", "opacity": 0.5}));
        let picked = s.execute("appearance.pick_up", &json!({"target": {"body": "Block"}})).unwrap_or_else(|e| panic!("{name:?}: {e}"));
        assert_eq!(picked["look"]["name"], name, "{picked}");
        assert_eq!((&picked["look"]["color"], &picked["look"]["opacity"]), (&json!("#d01c1c"), &json!(0.5)), "{picked}");
        let copied = s.execute("appearance.copy", &json!({"target": {"body": "Block"}})).unwrap_or_else(|e| panic!("{name:?}: {e}"));
        assert_eq!(copied["look"], picked["look"]);
        s.execute("appearance.paste", &json!({"bodies": ["Other"]})).unwrap_or_else(|e| panic!("{name:?}: {e}"));
        let chain = run(&mut s, "appearance.chain", json!({"target": {"body": "Other"}}));
        let shown = chain["steps"].as_array().and_then(|steps| steps.iter().find(|step| !step["look"].is_null()));
        assert_eq!(shown.map(|step| &step["look"]), Some(&picked["look"]), "{name:?}: {chain}");
    }
}

/// Paste Look on a face of a moved and turned part puts the copied look on that face: the face
/// is picked where the part is shown, as Assign takes it, not refused as "no face".
#[test]
fn a_look_pasted_on_a_face_of_a_moved_part_goes_on_that_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5, "body_name": "Plate"}));
    let c = run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 20, "width": 4, "height": 6, "body_name": "PinBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    // A quarter turn about X, then 30 along X and 50 along Y: the pin's bottom (z = 0 in its
    // frame) now faces +Y at y = 50, and (50, 50, 2) is on it.
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "axis": [1, 0, 0], "angle": "90 deg", "translate": [30, 50, 0]}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Plate"], "color": "#ff0000"}));
    run(&mut s, "appearance.copy", json!({"target": {"body": "Plate"}}));
    // As the viewport sends a picked face: its body and the point picked on it.
    let reply = run(&mut s, "appearance.paste", json!({"faces": [{"body": "PinBody", "point": [50, 50, 2]}]}));
    assert_eq!(reply["faces"][0]["body"], "PinBody", "{reply}");
    let painted: Vec<(String, Option<String>)> = s.doc.appearances.faces.iter().map(|f| (f.body.clone(), f.name.clone())).collect();
    assert_eq!(painted.len(), 1, "{painted:?}");
    assert_eq!(painted[0].0, "PinBody", "{painted:?}");
    assert!(painted[0].1.as_deref().is_some_and(|n| n.ends_with(":-z")), "the pin's bottom face: {painted:?}");
}

/// Appearances on faces, bodies and components: face > body > component > material.
/// #22984: the appearance commands take a face by the name `model.faces` lists, as Shell does.
#[test]
fn appearance_commands_take_a_face_by_name() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"body_name": "Plate", "length": 40, "width": 30, "height": 6})).unwrap();
    let faces = s.execute("model.faces", &json!({"body": "Plate"})).unwrap();
    let top = faces["faces"].as_array().unwrap().iter().find(|f| f["point"][2] == 6.0).unwrap().clone();
    let name = top["name"].as_str().unwrap();
    // With and without `body`, and as `{point}` is still read.
    for (params, color) in [(json!({"body": "Plate", "faces": [name]}), "#ff0000"), (json!({"faces": [name]}), "#00ff00")] {
        let mut params = params;
        params["color"] = json!(color);
        let reply = s.execute("appearance.assign", &params).unwrap();
        assert_eq!(reply["faces"][0]["body"], "Plate", "{reply}");
        for face in [json!(name), top["index"].clone()] {
            let chain = s.execute("appearance.chain", &json!({"target": {"body": "Plate", "face": face}})).unwrap();
            assert_eq!(chain["active"], "face", "{chain}");
            assert_eq!(chain["steps"][0]["look"]["color"], color, "{chain}");
        }
        let picked = s.execute("appearance.pick_up", &json!({"target": {"body": "Plate", "face": name}})).unwrap();
        assert_eq!(picked["look"]["color"], color, "{picked}");
    }
    for (command, params) in [
        ("appearance.assign", json!({"faces": ["F99:top"], "color": "#ff0000"})),
        ("appearance.chain", json!({"target": {"body": "Plate", "face": "F99:top"}})),
    ] {
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains("no face is named `F99:top`"), "{error}");
    }
}

/// #31540: the named picks share a lookup even with a point between them. A repeated
/// face stays in the reply in input order but has just one stored appearance.
#[test]
fn appearance_named_face_picks_keep_order_and_clear() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 10, "body_name": "Rod"}));
    let model = run(&mut s, "model.faces", json!({"body": "Rod"}));
    let faces = model["faces"].as_array().unwrap();
    let side = faces.iter().find(|f| f["cylinder"].is_object()).unwrap();
    let top = faces.iter().find(|f| f["point"][2] == 10.0).unwrap();
    let bottom = faces.iter().find(|f| f["point"][2] == 0.0).unwrap();
    let picks = json!([side["name"], bottom["point"], top["name"], side["name"]]);
    let reply = run(&mut s, "appearance.assign", json!({"body": "Rod", "faces": picks, "color": "#2060c0"}));
    assert_eq!(reply["faces"][0], reply["faces"][3]);
    assert_eq!(reply["faces"][1]["point"], bottom["point"]);
    assert_eq!(reply["faces"][2]["point"], top["point"]);
    assert_eq!(s.doc.appearances.faces.len(), 3);
    for face in faces {
        assert!(s.doc.appearances.faces.iter().any(|f| f.name.as_deref() == face["name"].as_str()));
    }
    run(&mut s, "appearance.assign", json!({"faces": [top["name"], side["name"]], "color": null}));
    assert_eq!(s.doc.appearances.faces.len(), 1);
    assert_eq!(s.doc.appearances.faces[0].name.as_deref(), bottom["name"].as_str());
}

#[test]
fn appearances_by_face_body_and_component() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Root"}));
    run(&mut s, "component.create", json!({"name": "Case"}));
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Shell"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let lib = run(&mut s, "appearance.library", json!({}));
    assert!(lib["appearances"].as_array().is_some_and(|a| a.len() >= 15 && a.iter().any(|x| x["name"] == "Glass - Clear")));
    let look = |s: &mut Session, b: &str| run(s, "appearance.list", json!({"body": b}))["body"].clone();
    // Material, then component, then body.
    run(&mut s, "material.assign", json!({"bodies": ["Shell"], "material": "Brass"}));
    assert_eq!(look(&mut s, "Shell")["appearance"]["name"], "Brass");
    run(&mut s, "appearance.assign", json!({"components": ["Case"], "appearance": "ABS - Blue"}));
    assert_eq!(look(&mut s, "Shell")["appearance"]["name"], "ABS - Blue");
    assert!(look(&mut s, "Root")["appearance"].is_null(), "root bodies have no component look");
    run(&mut s, "appearance.assign", json!({"bodies": ["Shell"], "color": [255, 0, 0], "opacity": 0.5}));
    let l = look(&mut s, "Shell");
    assert_eq!((l["appearance"]["color"].as_str(), l["appearance"]["opacity"].as_f64()), (Some("#ff0000"), Some(0.5)), "{l}");
    // A face: the top of Shell.
    run(&mut s, "appearance.assign", json!({"faces": [[25, 5, 10]], "appearance": "Glass - Clear"}));
    let l = look(&mut s, "Shell");
    let faces = l["faces"].as_array().cloned().unwrap_or_default();
    assert_eq!(faces.len(), 1, "{l}");
    assert_eq!(faces[0]["appearance"]["name"], "Glass - Clear");
    // Clearing goes back down the chain.
    run(&mut s, "appearance.assign", json!({"faces": [[26, 6, 10]]}));
    assert_eq!(look(&mut s, "Shell")["faces"].as_array().map(Vec::len), Some(0), "cleared by another point on the same face");
    run(&mut s, "appearance.assign", json!({"bodies": ["Shell"], "color": null}));
    assert_eq!(look(&mut s, "Shell")["appearance"]["name"], "ABS - Blue");
    run(&mut s, "appearance.assign", json!({"components": ["Case"]}));
    assert_eq!(look(&mut s, "Shell")["appearance"]["name"], "Brass");
    // Saved and opened again.
    run(&mut s, "appearance.assign", json!({"faces": [[5, 5, 10]], "color": "#00ff00"}));
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(back.appearances, s.doc.appearances);
    assert!(s.execute("appearance.assign", &json!({"bodies": ["Shell"], "appearance": "Unobtainium"})).is_err());
    assert!(s.execute("appearance.assign", &json!({"color": "#ffffff"})).is_err(), "no target");
    assert!(s.execute("appearance.assign", &json!({"faces": [[500, 500, 500]], "color": "#ffffff"})).is_err(), "no face there");
    // #29206: a rebuild left a face look's point on no face. A clear at that point takes the
    // stored look away (it was refused with "no face at", so the look could not be removed).
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block", "name": "Base"}));
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Other"}));
    run(&mut s, "appearance.assign", json!({"faces": [[5, 5, 10]], "color": "#00ff00"}));
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "6"}}));
    let stored = |s: &Session| s.doc.appearances.faces.iter().map(|f| (f.body.clone(), [f.point.x, f.point.y, f.point.z])).collect::<Vec<_>>();
    assert_eq!(stored(&s), vec![("Block".to_string(), [5.0, 5.0, 10.0])], "the look stays where it was put");
    for (params, why) in [
        (json!({"faces": [[5, 5, 10]], "color": "#0000ff"}), "a look goes on a face only"),
        (json!({"faces": [[5, 5, 9]]}), "no look is stored at this point"),
        (json!({"faces": [[5, 5, 10]], "body": "Other"}), "the look stored there is on another body"),
    ] {
        let refused = s.execute("appearance.assign", &params).unwrap_err().to_string();
        assert!(refused.contains("no face at"), "{why}: {refused}");
        assert_eq!(stored(&s).len(), 1, "{why}");
    }
    let reply = run(&mut s, "appearance.assign", json!({"faces": [[5, 5, 10]]}));
    assert_eq!(reply["faces"][0]["body"], "Block", "{reply}");
    assert!(stored(&s).is_empty(), "cleared at the point it is stored at");
}

/// A face picked on a moved and turned part is painted on that part, even where the point, read
/// in the part's own frame, also lies on a face of a body in the root.
#[test]
fn a_face_look_picked_on_a_moved_part_goes_on_that_part() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5, "body_name": "Plate"}));
    let c = run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 20, "width": 4, "height": 6, "body_name": "PinBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    // A quarter turn about X, then 30 along X and 50 along Y: the pin's bottom (z = 0 in its
    // frame) now faces +Y at y = 50, and (50, 50, 2) on it is (20, 2, 0) in the pin's frame,
    // which is also a point of the plate's bottom.
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "axis": [1, 0, 0], "angle": "90 deg", "translate": [30, 50, 0]}));
    let reply = run(&mut s, "appearance.assign", json!({"faces": [[50, 50, 2]], "color": "#00ff00"}));
    assert_eq!(reply["faces"][0]["body"], "PinBody", "{reply}");
    let painted: Vec<(String, Option<String>)> = s.doc.appearances.faces.iter().map(|f| (f.body.clone(), f.name.clone())).collect();
    assert_eq!(painted.len(), 1, "{painted:?}");
    assert_eq!(painted[0].0, "PinBody", "the pin's bottom, not the plate's: {painted:?}");
    assert!(painted[0].1.as_deref().is_some_and(|n| n.ends_with(":-z")), "its bottom face: {painted:?}");
}

/// Two face picks of one call that are the same point in their own frames each take the body under
/// their own pick: the root plate's bottom and the moved pin's bottom, not the first one's body twice.
#[test]
fn two_face_picks_at_one_local_point_paint_their_own_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5, "body_name": "Plate"}));
    let c = run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 5, "body_name": "PinBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "translate": [100, 0, 0]}));
    // (105, 5, 0) is the pin's bottom shown at x = 105, (5, 5, 0) the plate's bottom: both are
    // (5, 5, 0) in their own frames.
    let reply = run(&mut s, "appearance.assign", json!({"faces": [[105, 5, 0], [5, 5, 0]], "color": "#00ff00"}));
    assert_eq!(reply["faces"][0]["body"], "PinBody", "{reply}");
    assert_eq!(reply["faces"][1]["body"], "Plate", "{reply}");
    let mut painted: Vec<String> = s.doc.appearances.faces.iter().map(|f| f.body.clone()).collect();
    painted.sort();
    assert_eq!(painted, ["PinBody", "Plate"], "{painted:?}");
}

/// `appearance.list`'s `in_design` lists every look the design shows, not only assigned ones
/// (#14856): a physical material's look on a body with no look of its own, and the body and face
/// colours a STEP file gave, each with its source and the items that show it. A look hidden by a
/// body, component or face look, and a body with no colour, are not listed.
#[test]
fn in_design_lists_material_and_imported_looks_with_their_sources() {
    let entry = |list: &Value, name: &str| -> Value {
        let found: Vec<&Value> = list["in_design"].as_array().unwrap().iter().filter(|l| l["name"] == name).collect();
        assert_eq!(found.len(), 1, "one `{name}` entry: {list}");
        found[0].clone()
    };
    let names = |list: &Value| -> Vec<String> {
        let mut out: Vec<String> = list["in_design"].as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap().to_string()).collect();
        out.sort();
        out
    };
    let box_at = |s: &mut Session, x: i32, name: &str| {
        run(s, "solid.box", json!({"corner": [x, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": name}));
    };
    let mut s = Session::default();
    box_at(&mut s, 0, "Plain");
    box_at(&mut s, 20, "Brassy");
    box_at(&mut s, 40, "Red");
    box_at(&mut s, 60, "Painted");
    box_at(&mut s, 80, "Glassy");
    box_at(&mut s, 100, "Wrapped");
    run(&mut s, "material.assign", json!({"bodies": ["Brassy", "Painted"], "material": "Brass"}));
    run(&mut s, "material.assign", json!({"bodies": ["Glassy"], "material": "Glass"}));
    run(&mut s, "material.assign", json!({"bodies": ["Wrapped"], "material": "Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Red"], "color": "#ff0000"}));
    run(&mut s, "appearance.assign", json!({"faces": [[45, 5, 10]], "body": "Red", "color": "#0000ff", "name": "Top blue"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Painted"], "appearance": "ABS - Blue"}));
    // Every face of Wrapped has a look of its own, so its Steel shows nowhere.
    let wrap = [[105, 5, 0], [105, 5, 10], [105, 0, 5], [105, 10, 5], [100, 5, 5], [110, 5, 5]];
    run(&mut s, "appearance.assign", json!({"faces": wrap, "body": "Wrapped", "color": "#123456"}));
    run(&mut s, "component.create", json!({"name": "Case"}));
    box_at(&mut s, 120, "Cased");
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "material.assign", json!({"bodies": ["Cased"], "material": "Copper"}));
    run(&mut s, "appearance.assign", json!({"components": ["Case"], "appearance": "ABS - Red"}));
    let list = run(&mut s, "appearance.list", json!({}));
    // Assigned: Custom (Red, and Wrapped's six faces), Top blue, ABS - Blue, ABS - Red. Shown
    // without being assigned: Brass on Brassy (Painted has its own), Glass on Glassy. Not Steel
    // (covered), not Copper (under the component's look), nothing for Plain.
    assert_eq!(names(&list), ["ABS - Blue", "ABS - Red", "Brass", "Custom", "Custom", "Glass", "Top blue"].map(String::from), "{list}");
    let brass = entry(&list, "Brass");
    assert_eq!((brass["color"].as_str(), brass["opacity"].as_f64()), (Some("#d0ac58"), Some(1.0)), "{brass}");
    assert_eq!(brass["sources"], json!(["material"]));
    assert_eq!(brass["material_bodies"], json!(["Brassy"]));
    assert_eq!([&brass["bodies"], &brass["faces"], &brass["components"], &brass["imported_bodies"], &brass["imported_faces"]], [&json!([]); 5]);
    let glass = entry(&list, "Glass");
    assert_eq!((glass["color"].as_str(), glass["opacity"].as_f64(), &glass["material_bodies"]), (Some("#aad0da"), Some(0.25), &json!(["Glassy"])));
    let blue = entry(&list, "ABS - Blue");
    assert_eq!((&blue["sources"], &blue["bodies"], &blue["material_bodies"]), (&json!(["assigned"]), &json!(["Painted"]), &json!([])), "{blue}");
    let wrapped = list["in_design"].as_array().unwrap().iter().find(|l| l["color"] == "#123456").unwrap();
    assert_eq!((wrapped["faces"].as_array().map(Vec::len), &wrapped["sources"]), (Some(6), &json!(["assigned"])), "{wrapped}");

    // Plain, Brassy and Red through STEP: their colours come back as imported paint.
    let dir = std::env::temp_dir().join(format!("solidcraft-in-design-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Looks.step");
    run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "bodies": ["Plain", "Brassy", "Red"]}));
    let mut d = Session::default();
    run(&mut d, "file.insert_step", json!({"path": path.to_string_lossy()}));
    std::fs::remove_dir_all(&dir).unwrap();
    let at = |d: &Session, x: f64| -> String {
        let st = d.model.state();
        let found: Vec<_> = st.bodies.iter().filter(|b| (b.outline_bounds().min.x - x).abs() < 1e-6).collect();
        assert_eq!(found.len(), 1, "one body at x = {x}");
        found[0].name.clone()
    };
    let (plain, brassy, red) = (at(&d, 0.0), at(&d, 20.0), at(&d, 40.0));
    let top = d.model.state().body(&red).unwrap().body.paint().unwrap().faces[0].face;
    let list = run(&mut d, "appearance.list", json!({}));
    // The unnamed red comes back as `Custom(255,0,0)`; the named looks keep their names.
    assert_eq!(names(&list), ["Brass", "Custom(255,0,0)", "Top blue"].map(String::from), "{list}");
    let brass = entry(&list, "Brass");
    assert_eq!(
        (&brass["sources"], &brass["imported_bodies"], brass["color"].as_str()),
        (&json!(["imported"]), &json!([brassy]), Some("#d0ac58")),
        "{brass}"
    );
    let custom = entry(&list, "Custom(255,0,0)");
    assert_eq!(
        (&custom["sources"], &custom["imported_bodies"], &custom["imported_faces"]),
        (&json!(["imported"]), &json!([red]), &json!([])),
        "{custom}"
    );
    let top_blue = entry(&list, "Top blue");
    assert_eq!((&top_blue["imported_bodies"], &top_blue["imported_faces"]), (&json!([]), &json!([{"body": red, "face": top}])), "{top_blue}");
    // Brass as Plain's material is the same look as Brassy's imported Brass: one entry, two
    // sources. A body look on Red replaces its imported body and face colours.
    run(&mut d, "material.assign", json!({"bodies": [plain], "material": "Brass"}));
    run(&mut d, "appearance.assign", json!({"bodies": [red], "appearance": "ABS - Blue"}));
    let list = run(&mut d, "appearance.list", json!({}));
    assert_eq!(names(&list), ["ABS - Blue", "Brass"].map(String::from), "{list}");
    let brass = entry(&list, "Brass");
    assert_eq!(
        (&brass["sources"], &brass["material_bodies"], &brass["imported_bodies"]),
        (&json!(["material", "imported"]), &json!([plain]), &json!([brassy])),
        "{brass}"
    );
}

/// A face look on a counterbore's floor does not move to the top face, which lies within pick
/// distance of its point, while the counterbore is suppressed, rolled back or deleted (#23861).
#[test]
fn a_face_look_waits_unattached_while_the_feature_that_made_its_face_is_gone() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Bloc", "body_name": "Bloc"}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "diameter": 10, "depth": 1, "name": "Lamage"}));
    run(&mut s, "appearance.assign", json!({"faces": [[20, 15, 9]], "color": "#ff0000"}));
    let floor = |s: &mut Session| {
        let faces = run(s, "appearance.list", json!({"body": "Bloc"}))["body"]["faces"].clone();
        let faces = faces.as_array().cloned().unwrap_or_default();
        faces.iter().map(|f| f["face"].as_u64().unwrap()).collect::<Vec<_>>()
    };
    let on_floor = floor(&mut s);
    assert_eq!(on_floor.len(), 1, "the look is on the counterbore floor");
    for (gone, back) in [
        (
            ("timeline.suppress", json!({"feature": "Lamage", "suppressed": true})),
            ("timeline.suppress", json!({"feature": "Lamage", "suppressed": false})),
        ),
        (("timeline.roll_to", json!({"feature": "Bloc"})), ("timeline.roll_to", json!({}))),
        (("timeline.delete", json!({"feature": "Lamage"})), ("edit.undo", json!({}))),
    ] {
        run(&mut s, gone.0, gone.1.clone());
        assert_eq!(floor(&mut s), Vec::<u64>::new(), "{}: no face keeps the look, the top face least", gone.0);
        assert_eq!(s.doc.appearances.faces.len(), 1, "{}: the look is kept for when the face comes back", gone.0);
        run(&mut s, back.0, back.1);
        assert_eq!(floor(&mut s), on_floor, "{}: back on the floor", back.0);
    }
}

/// The evaluation cache gives exactly what evaluating from scratch gives, through edits,
/// suppression, roll-back, undo and redo.
#[test]
fn cached_evaluation_matches_from_scratch() {
    let mut s = Session::default();
    s.run_script(&crate::sample::script()).unwrap();
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Plate"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "dir2": [0, 1, 0], "count2": 2, "spacing2": 70}),
    );
    run(&mut s, "solid.box", json!({"corner": [-50, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Side"}));
    let same = |s: &Session, what: &str| {
        let mut fresh = solidcraft_doc::Model::new();
        fresh.no_cache = true;
        fresh.evaluate(&s.doc);
        let errs = |m: &solidcraft_doc::Model| m.results.iter().map(|r| (r.id, r.error.clone(), r.skipped)).collect::<Vec<_>>();
        assert_eq!(errs(&s.model), errs(&fresh), "{what}: feature results");
        let shape = |st: &solidcraft_doc::ModelState| {
            st.bodies
                .iter()
                .map(|b| {
                    let m = solidcraft_kernel::measure(&b.body).unwrap();
                    // Volume and area to 1e-9: two evaluations from scratch differ in the last
                    // bits too (the kernel's tessellation is not bit-for-bit repeatable).
                    (b.name.clone(), b.feature, (m.volume * 1e6).round(), (m.area * 1e6).round(), m.faces, m.edges, m.vertices, m.merged.faces)
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(shape(&s.model.state()), shape(&fresh.state()), "{what}: bodies");
        assert_eq!(s.model.state().sketches.len(), fresh.state().sketches.len(), "{what}: sketches");
    };
    // Two evaluations from scratch agree to the same precision.
    let mut a = solidcraft_doc::Model::new();
    a.no_cache = true;
    a.evaluate(&s.doc);
    let mut b = solidcraft_doc::Model::new();
    b.no_cache = true;
    b.evaluate(&s.doc);
    let vols = |m: &solidcraft_doc::Model| {
        m.state().bodies.iter().map(|x| (solidcraft_kernel::measure(&x.body).unwrap().volume * 1e6).round()).collect::<Vec<_>>()
    };
    assert_eq!(vols(&a), vols(&b));
    same(&s, "built");
    let hits = |s: &Session| s.model.cache.lock().map(|c| c.hits).unwrap_or(0);
    // The sample's sketch and its cut are both called Holes: the sketch by its id (#11258).
    let holes = s.doc.features.iter().find(|f| f.name == "Holes" && matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap().id;
    for (step, (id, p)) in [
        ("parameters.change", json!({"name": "width", "expression": "90 mm"})),
        ("parameters.change", json!({"name": "width", "expression": "80 mm"})),
        ("parameters.change", json!({"name": "thickness", "expression": "10 mm"})),
        ("edit.undo", json!({})),
        ("edit.redo", json!({})),
        ("timeline.suppress", json!({"feature": holes, "suppressed": true})),
        ("timeline.suppress", json!({"feature": holes, "suppressed": false})),
        ("timeline.roll_to", json!({"position": 6})),
        ("timeline.roll_to", json!({})),
        ("edit.undo", json!({})),
        ("edit.undo", json!({})),
    ]
    .into_iter()
    .enumerate()
    {
        let before = hits(&s);
        run(&mut s, id, p.clone());
        same(&s, &format!("step {step}: {id} {p}"));
        // Setting the width back solves the sketch again from its current state; the
        // features after it see the same geometry and reuse their results. So does undo, which
        // takes them from the step it goes back to.
        if step == 1 {
            assert!(hits(&s) > before, "step {step} reuses the earlier results");
        }
        if step == 3 {
            assert!(s.model.last_restored > 0, "step {step} reuses the earlier results");
        }
    }
}

/// A sketch on a plane turned about a model edge follows the edge when a parameter moves it: the
/// cache must not take the turned plane as fixed because its base plane is.
#[test]
fn a_sketch_on_a_plane_turned_about_a_model_edge_follows_it_after_a_change() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "cx", "expression": "40 mm"}));
    run(&mut s, "solid.cylinder", json!({"base": ["cx", 0, 0], "radius": 5, "height": 10, "body_name": "Shaft"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [46, -2], "p1": [48, -8]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": {"face": [45, 0, 5]}, "angle": "30 deg", "name": "Turned"}));
    let turned = s
        .doc
        .features
        .iter()
        .find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::ConstructionPlane { plane } if f.name == "Turned" => Some(plane.clone()),
            _ => None,
        })
        .unwrap();
    assert!(matches!(turned, solidcraft_doc::PlaneRef::AtAngle { line: Some(_), .. }), "{turned:?}");
    run(&mut s, "solid.extrude", json!({"sketch": "Profile", "distance": 2, "operation": "new", "name": "Fin"}));
    let id = s.doc.find_feature("Profile").unwrap().id;
    if let Some(solidcraft_doc::FeatureKind::Sketch { plane, .. }) = s.doc_mut().feature_mut(id).map(|f| &mut f.kind) {
        *plane = turned;
    }
    s.refresh();
    let same = |s: &Session, what: &str| {
        let mut fresh = solidcraft_doc::Model::new();
        fresh.no_cache = true;
        fresh.evaluate(&s.doc);
        assert!(fresh.results.iter().all(|r| r.error.is_none()), "{what}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}");
        let shape = |st: &solidcraft_doc::ModelState| {
            let mut v = st
                .bodies
                .iter()
                .map(|b| {
                    let m = solidcraft_kernel::measure(&b.body).unwrap();
                    let c = [m.centroid.x, m.centroid.y, m.centroid.z].map(|v| (v * 1e6).round());
                    (b.name.clone(), (m.volume * 1e6).round(), c, m.faces)
                })
                .collect::<Vec<_>>();
            v.sort_by(|a, b| a.0.cmp(&b.0));
            v
        };
        assert_eq!(shape(&s.model.state()), shape(&fresh.state()), "{what}");
    };
    same(&s, "made");
    for cx in ["40.5 mm", "41 mm", "40 mm"] {
        run(&mut s, "parameters.change", json!({"name": "cx", "expression": cx}));
        same(&s, &format!("cx = {cx}"));
    }
}

/// A fillet keeps its edge when an earlier sketch dimension resizes the body (QA s06).
#[test]
fn fillet_follows_its_edge_after_an_upstream_resize() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let bottom = r["curves"][0].as_str().unwrap_or_default().to_string();
    let d = run(&mut s, "sketch.dimension", json!({"entities": [bottom], "value": 40}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10]], "radius": 2}));
    let v = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(0.0);
    let strip = (4.0 - std::f64::consts::PI) * 30.0;
    assert!((v(&mut s) - (12000.0 - strip)).abs() < 0.05, "{}", v(&mut s));
    let name = d["param"].as_str().or_else(|| d["name"].as_str()).map(str::to_string).unwrap_or_else(|| "d1".into());
    run(&mut s, "parameters.change", json!({"name": name, "expression": "60"}));
    // The right top edge, now at x = 60: 18000 less the same 30 mm strip.
    assert!((v(&mut s) - (18000.0 - strip)).abs() < 0.05, "{}", v(&mut s));
    let fillet = s.doc.features.last().map(|f| f.id).unwrap_or(0);
    assert!(s.model.result(fillet).and_then(|r| r.warning.clone()).is_none(), "followed without a warning");
}

mod naming {
    use serde_json::Value;
    use solidcraft_derive::json;
    use solidcraft_geom::MeshGeom;

    use super::run;
    use crate::Session;

    fn volume(s: &mut Session) -> f64 {
        run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(0.0)
    }

    fn warning(s: &Session, name: &str) -> Option<String> {
        let id = s.doc.find_feature(name).map(|f| f.id)?;
        s.model.result(id).and_then(|r| r.warning.clone())
    }

    /// The reference feature `name` failed on, asking for it to be picked again.
    fn reselect(s: &Session, name: &str) -> Option<String> {
        let id = s.doc.find_feature(name).map(|f| f.id)?;
        let error = s.model.result(id).and_then(|r| r.error.clone())?;
        solidcraft_doc::reselect_parts(&error).filter(|(feature, _)| *feature == name).map(|(_, reference)| reference.to_string())
    }

    /// A 40 x 30 x 10 block (sketch S: l1…l4 counter-clockwise from the origin), a hole H, a
    /// fillet on the right top edge.
    fn block() -> Session {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Block"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "H"}));
        run(&mut s, "sketch.circle.center", json!({"center": [12, 15], "radius": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "H", "distance": 10, "operation": "cut", "name": "Hole"}));
        run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10]], "radius": 2, "name": "Round"}));
        s
    }

    const STRIP: f64 = (4.0 - std::f64::consts::PI) * 30.0;

    #[test]
    fn faces_and_edges_are_named_from_their_history() {
        let mut s = block();
        let f = run(&mut s, "model.faces", json!({"body": "Body1"}));
        let names: Vec<&str> = f["faces"].as_array().into_iter().flatten().filter_map(|x| x["name"].as_str()).collect();
        for want in ["F2:start", "F2:top", "F2:side:l1", "F2:side:l2", "F2:side:l3", "F2:side:l4"] {
            assert!(names.contains(&want), "{want} in {names:?}");
        }
        assert!(names.iter().any(|n| n.starts_with("F4:side:c1")), "{names:?}");
        assert!(names.iter().any(|n| n.starts_with("F5:blend(")), "{names:?}");
        let round = s.doc.find_feature("Round").cloned().unwrap();
        assert_eq!(round.edge_names, vec!["F2:side:l2|F2:top".to_string()]);
    }

    #[test]
    fn a_resize_keeps_the_edge() {
        let mut s = block();
        let d = s.doc.find_feature("S").and_then(|f| f.param_names.first().cloned()).unwrap_or_else(|| "d1".into());
        run(&mut s, "parameters.change", json!({"name": d, "expression": "60"}));
        assert!((volume(&mut s) - (18000.0 - std::f64::consts::PI * 16.0 * 10.0 - STRIP)).abs() < 0.1, "{}", volume(&mut s));
        assert_eq!(warning(&s, "Round"), None);
    }

    #[test]
    fn suppress_and_reorder_upstream_keep_the_edge() {
        let mut s = block();
        let v = volume(&mut s);
        run(&mut s, "timeline.suppress", json!({"feature": "Hole", "suppressed": true}));
        assert!((volume(&mut s) - (12000.0 - STRIP)).abs() < 0.1);
        assert_eq!(warning(&s, "Round"), None);
        run(&mut s, "timeline.suppress", json!({"feature": "Hole", "suppressed": false}));
        assert!((volume(&mut s) - v).abs() < 1e-6);
        // The hole after the fillet: same part, same edge.
        run(&mut s, "timeline.reorder", json!({"feature": "Hole", "position": 4}));
        assert!((volume(&mut s) - v).abs() < 0.1, "{} {v}", volume(&mut s));
        assert_eq!(warning(&s, "Round"), None);
    }

    /// A notch through the right face, `p0` to `p1` on the top.
    fn notch(s: &mut Session, p0: [f64; 2], p1: [f64; 2]) {
        run(s, "sketch.create", json!({"plane": "XY", "name": "N"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "N", "distance": 10, "operation": "cut", "name": "Notch"}));
    }

    /// The notch leaves the filleted edge in two pieces: neither is the edge, so the fillet fails,
    /// asking for its edge again, and never rounds the piece nearest the pick.
    #[test]
    fn a_split_edge_fails_the_fillet_asking_for_the_edge_again() {
        let mut s = block();
        run(&mut s, "timeline.roll_to", json!({"feature": "Hole"}));
        notch(&mut s, [36.0, 12.0], [44.0, 18.0]);
        run(&mut s, "timeline.roll_to", json!({}));
        assert_eq!(reselect(&s, "Round").as_deref(), Some("F2:side:l2|F2:top"));
    }

    /// A fillet on a piece of a split edge, its notch then suppressed: the edge is whole again, and
    /// its piece's name doesn't stand for all of it, so the fillet fails, asking for its edge again.
    #[test]
    fn a_pieces_name_on_the_whole_edge_again_fails_asking_for_the_edge() {
        let mut s = block();
        run(&mut s, "timeline.delete", json!({"features": ["Round"]}));
        notch(&mut s, [36.0, 12.0], [44.0, 18.0]);
        run(&mut s, "solid.fillet", json!({"edges": [[40, 24, 10]], "radius": 2, "name": "Piece"}));
        let named = s.doc.find_feature("Piece").map(|f| f.edge_names.clone()).unwrap_or_default();
        assert!(!named.is_empty() && named.iter().all(|n| n.contains('#')), "a piece's name: {named:?}");
        assert_eq!(warning(&s, "Piece"), None);
        run(&mut s, "timeline.suppress", json!({"feature": "Notch", "suppressed": true}));
        assert!(reselect(&s, "Piece").is_some(), "{:?}", warning(&s, "Piece"));
        let unrounded = 12000.0 - std::f64::consts::PI * 160.0;
        assert!((volume(&mut s) - unrounded).abs() < 0.1, "{} {unrounded}", volume(&mut s));
    }

    /// The face the filleted edge bounded is gone with its sketch line: the fillet fails, asking
    /// for its edge again.
    #[test]
    fn a_removed_segment_fails_the_fillet_asking_for_the_edge_again() {
        let mut s = block();
        // Replace the right side (l2) of the rectangle with a new line: the face it made is gone.
        let sk = s.doc.find_feature("S").map(|f| f.id).unwrap();
        run(&mut s, "sketch.edit", json!({"sketch": sk}));
        run(&mut s, "sketch.delete", json!({"entities": ["l2"]}));
        run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 30]], "ids": ["right"]}));
        let r: Result<Value, _> = s.execute("sketch.finish", &json!({}));
        assert!(r.is_ok() || r.is_err());
        assert_eq!(reselect(&s, "Round").as_deref(), Some("F2:side:l2|F2:top"));
    }

    fn face_names(s: &mut Session, body: &str) -> Vec<String> {
        let f = run(s, "model.faces", json!({ "body": body }));
        f["faces"].as_array().into_iter().flatten().filter_map(|x| x["name"].as_str().map(str::to_string)).collect()
    }

    #[test]
    fn primitives_revolves_and_pattern_copies_are_named() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "B"}));
        let n = face_names(&mut s, "B");
        for want in ["F1:+x", "F1:-x", "F1:+y", "F1:-y", "F1:+z", "F1:-z"] {
            assert!(n.contains(&want.to_string()), "{want} in {n:?}");
        }
        run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["B"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
        let bodies: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        let copy = face_names(&mut s, &bodies[2]);
        assert!(copy.iter().all(|x| x.starts_with("F1:") && x.contains("@F2.")), "{copy:?}");
        // A revolved ring: the section's four lines name the four faces.
        let mut r = Session::default();
        run(&mut r, "sketch.create", json!({"plane": "XZ"}));
        run(&mut r, "sketch.line", json!({"points": [[10, 0], [15, 0], [15, 5], [10, 5]], "closed": true, "ids": ["a", "b", "c", "d"]}));
        run(&mut r, "sketch.finish", json!({}));
        run(&mut r, "solid.revolve", json!({"axis": "y", "angle": "270 deg"}));
        let body = r.model.state().bodies[0].name.clone();
        let n = face_names(&mut r, &body);
        for want in ["F2:side:a", "F2:side:b", "F2:side:c", "F2:side:d", "F2:start", "F2:end"] {
            assert!(n.iter().any(|x| x.starts_with(want)), "{want} in {n:?}");
        }
    }

    #[test]
    fn a_sketch_on_a_face_stays_on_that_face() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Block"}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [30, 15, 10]}, "name": "Top"}));
        run(&mut s, "sketch.circle.center", json!({"center": [30, 15], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Top", "distance": 5, "operation": "join", "name": "Peg"}));
        let top = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"]["max"][2].as_f64().unwrap_or(0.0);
        assert!((top(&mut s) - 15.0).abs() < 1e-6);
        let attached = |s: &Session| s.model.state().sketch(s.doc.find_feature("Top").unwrap().id).map(|sketch| sketch.plane.origin.z);
        assert_eq!(attached(&s), Some(10.));
        run(&mut s, "timeline.edit", json!({"feature":"Block","set":{"extent":{"distance":"12"}}}));
        assert_eq!(attached(&s), Some(12.));
        assert!((top(&mut s) - 17.).abs() < 1e-6);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(attached(&s), Some(10.));
        assert!((top(&mut s) - 15.).abs() < 1e-6);
        let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let mut model = solidcraft_doc::Model::new();
        model.evaluate(&reopened);
        assert_eq!(model.state().sketch(reopened.find_feature("Top").unwrap().id).unwrap().plane.origin.z, 10.);
        assert!((model.state().bodies[0].mesh().bounds().max.z - 15.).abs() < 1e-6);
        // A format-10 attachment has only the face name that build worked out from geometry, and
        // no strong anchor: that name finds no face today. The sketch fails, asking for its face
        // again, and so does the peg on it; the block builds.
        let mut old = (*s.doc).clone();
        let solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { anchor, name, .. }, sketch } =
            &mut old.features.iter_mut().find(|f| f.name == "Top").unwrap().kind
        else {
            panic!("fixture must contain a face sketch");
        };
        *anchor = None;
        let saved = name.clone().unwrap();
        for link in &mut sketch.links {
            if link.auto_face {
                link.auto_face = false;
                link.face_name = name.clone();
            }
        }
        old.format = "solidcraft/10".into();
        let legacy = Session::new(solidcraft_doc::Document::from_json(&old.to_json()).unwrap());
        let error = |s: &Session, name: &str| s.model.results.iter().find(|r| r.id == s.doc.find_feature(name).unwrap().id).unwrap().error.clone();
        let reference = format!("{}{saved}", solidcraft_doc::naming::LEGACY_MARK);
        assert_eq!(error(&legacy, "Top").as_deref().and_then(solidcraft_doc::reselect_parts), Some(("Top", reference.as_str())));
        assert!(error(&legacy, "Peg").is_some());
        assert!(error(&legacy, "Block").is_none());
        // An upstream join that trims the certified face: the attachment stays on what is left
        // of it and never follows the substitute roof (see face_tests for a face covered whole).
        run(&mut s, "timeline.roll_to", json!({"feature": "Block"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "B"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [8, -5], "p1": [45, 35]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "B", "distance": 20, "operation": "join", "name": "Boss"}));
        run(&mut s, "timeline.roll_to", json!({}));
        let failed = |s: &Session, name: &str| s.model.results.iter().find(|r| r.id == s.doc.find_feature(name).unwrap().id).unwrap().error.is_some();
        assert!(!failed(&s, "Top"));
        assert!(!failed(&s, "Peg"));
        assert_eq!(attached(&s), Some(10.), "the strip of Block's top left beside the boss is still that face");
        assert!((top(&mut s) - 20.0).abs() < 1e-6, "{}", top(&mut s));
        run(&mut s, "timeline.suppress", json!({"feature":"Boss","suppressed":true}));
        assert!(!failed(&s, "Top"));
        assert_eq!(attached(&s), Some(10.));
        assert!((top(&mut s) - 15.).abs() < 1e-6);
    }

    #[test]
    fn shell_inner_faces_are_named_after_the_walls() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
        run(&mut s, "solid.shell", json!({"faces": [[20, 15, 20]], "thickness": 2}));
        let n = face_names(&mut s, "B");
        for want in ["F2:inner(F1:-z)", "F2:inner(F1:+x)", "F2:inner(F1:-x)", "F2:inner(F1:+y)", "F2:inner(F1:-y)"] {
            assert!(n.contains(&want.to_string()), "{want} in {n:?}");
        }
    }

    #[test]
    fn shell_and_hole_faces_follow_by_name() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Base"}));
        run(&mut s, "solid.shell", json!({"faces": [[20, 15, 20]], "thickness": 2, "name": "Hollow"}));
        let shell = |h: f64| 40.0 * 30.0 * h - 36.0 * 26.0 * (h - 2.0);
        assert!((volume(&mut s) - shell(20.0)).abs() < 0.5, "{}", volume(&mut s));
        // Taller: the picked point is 5 mm under the open face now; its name still finds it.
        run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "25"}}));
        assert!((volume(&mut s) - shell(25.0)).abs() < 0.5, "{}", volume(&mut s));
        assert_eq!(warning(&s, "Hollow"), None);
        let h = s.doc.find_feature("Hollow").map(|f| f.face_names.clone()).unwrap_or_default();
        assert_eq!(h, vec!["F1:+z".to_string()]);
    }
}

/// Tapped holes take the tap drill (major − pitch); clearance holes the ISO 273 diameter.
#[test]
fn tapped_and_clearance_holes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    let v0 = volume(&mut s);
    run(&mut s, "solid.hole", json!({"position": [10, 15, 10], "thread": "M6"}));
    let v1 = volume(&mut s);
    assert!(rel(v0 - v1, PI * 2.5 * 2.5 * 10.0) < 1e-3, "{}", v0 - v1);
    run(&mut s, "solid.hole", json!({"position": [30, 15, 10], "clearance": "M6"}));
    let v2 = volume(&mut s);
    assert!(rel(v1 - v2, PI * 3.3 * 3.3 * 10.0) < 1e-3, "{}", v1 - v2);
    run(&mut s, "solid.hole", json!({"position": [20, 5, 10], "clearance": "M4", "fit": "close"}));
    assert!(rel(v2 - volume(&mut s), PI * 2.15 * 2.15 * 10.0) < 1e-3);
    assert!(s.execute("solid.hole", &json!({"position": [20, 25, 10], "clearance": "M7"})).is_err());
    assert!(s.execute("solid.hole", &json!({"position": [20, 25, 10]})).is_err());
}

/// A counterbore sized to the screw's head: `head` names the standard and `clearance` the size.
/// ISO 4762 M4 has dk 7 and k 4; with the default 0.5 mm gap the recess is Ø8, 4.5 deep.
#[test]
fn counterbore_for_a_cap_screw_head() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 30, "height": 10}));
    let v0 = volume(&mut s);
    // The material a through hole of diameter `hole` with a counterbore `dk` wide and `k` deep removes.
    let removed = |hole: f64, dk: f64, k: f64| PI * hole * hole / 4.0 * (10.0 - k) + PI * dk * dk / 4.0 * k;
    let recess = |s: &Session| match s.doc.features.last().map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Hole { hole: solidcraft_doc::HoleKind::Counterbore { cb_diameter, cb_depth, .. }, .. }) => {
            (cb_diameter.as_str().to_string(), cb_depth.as_str().to_string())
        }
        other => panic!("not a counterbore: {other:?}"),
    };
    run(&mut s, "solid.hole", json!({"position": [10, 15, 10], "clearance": "M4", "head": "ISO 4762"}));
    let v1 = volume(&mut s);
    assert!(rel(v0 - v1, removed(4.5, 8.0, 4.5)) < 1e-3, "{}", v0 - v1);
    assert_eq!(recess(&s), ("8 mm".to_string(), "4.5 mm".to_string()));
    // A button head (ISO 7380-1 M4: dk 7.6, k 2.2), a closer gap, and the depth given by hand.
    run(&mut s, "solid.hole", json!({"position": [30, 15, 10], "clearance": "M4", "head": "ISO 7380-1", "head_gap": 0.25, "cb_depth": 3}));
    let v2 = volume(&mut s);
    assert!(rel(v1 - v2, removed(4.5, 8.1, 3.0)) < 1e-3, "{}", v1 - v2);
    assert_eq!(recess(&s), ("8.1 mm".to_string(), "3".to_string()));
    // The family name parts.insert takes, a close fit, the pitch written out, and no gap at all.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [50, 15, 10], "clearance": "M5x0.8", "fit": "close", "head": "socket_head_cap_screw", "head_gap": "0 mm"}),
    );
    let v3 = volume(&mut s);
    assert!(rel(v2 - v3, removed(5.3, 8.5, 5.0)) < 1e-3, "{}", v2 - v3);
    // A gap that names a parameter: the recess follows the parameter.
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "0.5 mm"}));
    run(&mut s, "solid.hole", json!({"position": [70, 15, 10], "clearance": "M4", "head": "ISO 4762", "head_gap": "gap"}));
    let v4 = volume(&mut s);
    assert!(rel(v3 - v4, removed(4.5, 8.0, 4.5)) < 1e-3, "{}", v3 - v4);
    assert_eq!(recess(&s), ("7 mm + 2 * (gap)".to_string(), "4 mm + (gap)".to_string()));
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "1 mm"}));
    assert!(rel(v3 - volume(&mut s), removed(4.5, 9.0, 5.0)) < 1e-3);
}

/// #17948: a clearance hole keeps the bolt it was sized for (the size and fit as the table lists
/// them, and the head by its standard), so an edit can size it again: a redefine for M5 drills the
/// M5 hole and counterbore. ISO 273 normal fit: M3 3.4 mm, M5 5.5 mm; ISO 4762 heads (M3 dk 5.5,
/// k 3; M5 dk 8.5, k 5) with the 0.5 mm gap: counterbores Ø6.5 × 3.5 and Ø9.5 × 5.5. The record
/// never resizes the hole by itself; a hole made from its numbers has none; `timeline.edit` can't
/// change it.
#[test]
fn a_clearance_hole_keeps_the_bolt_it_was_sized_for() {
    use solidcraft_doc::{FeatureKind, HoleClearance, HoleKind};
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10}));
    // The size written with its pitch, the fit and the head by their other names.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 20, 10], "clearance": "m3x0.5", "fit": "medium", "head": "socket_head_cap_screw", "name": "Bolt"}),
    );
    run(
        &mut s,
        "solid.hole",
        json!({"position": [30, 20, 10], "diameter": 4, "type": "counterbore", "cb_diameter": 8, "cb_depth": 3, "name": "Plain"}),
    );
    let mm = |s: &Session, e: &solidcraft_doc::Expr| (s.doc.eval(e, solidcraft_doc::expr::Kind::Length).unwrap() * 1e6).round() / 1e6;
    let hole = |s: &Session, name: &str| {
        let f = s.doc.features.iter().find(|f| f.name == name).unwrap();
        match &f.kind {
            FeatureKind::Hole { clearance, diameter, hole: HoleKind::Counterbore { cb_diameter, cb_depth, .. }, .. } => {
                (clearance.clone(), [mm(s, diameter), mm(s, cb_diameter), mm(s, cb_depth)])
            }
            other => panic!("{name}: not a counterbore: {other:?}"),
        }
    };
    let bolt = |size: &str| Some(HoleClearance { size: size.into(), fit: "normal".into(), head: Some("ISO 4762".into()) });
    assert_eq!(hole(&s, "Bolt"), (bolt("M3"), [3.4, 6.5, 3.5]));
    assert_eq!(hole(&s, "Plain"), (None, [4.0, 8.0, 3.0]));
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let record = saved["features"].as_array().unwrap().iter().find(|f| f["name"] == "Bolt").map(|f| f["clearance"].clone());
    assert_eq!(record, Some(json!({"size": "M3", "fit": "normal", "head": "ISO 4762"})));
    // An edit of its numbers keeps the record and resizes nothing else.
    run(&mut s, "timeline.edit", json!({"feature": "Bolt", "set": {"diameter": "3.6 mm"}}));
    assert_eq!(hole(&s, "Bolt"), (bolt("M3"), [3.6, 6.5, 3.5]));
    let refused =
        s.execute("timeline.edit", &json!({"feature": "Bolt", "set": {"clearance": {"size": "M5", "fit": "normal"}}})).unwrap_err().to_string();
    assert!(refused.contains("timeline.redefine"), "{refused}");
    assert_eq!(hole(&s, "Bolt"), (bolt("M3"), [3.6, 6.5, 3.5]));
    // A new bolt: the hole and its counterbore are the M5's.
    let v = volume(&mut s);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Bolt", "command": "solid.hole", "params": {"position": [10, 20, 10], "clearance": "M5", "head": "ISO 4762"}}),
    );
    assert_eq!(hole(&s, "Bolt"), (bolt("M5"), [5.5, 9.5, 5.5]));
    let removed = |hole: f64, cb: f64, k: f64| PI / 4.0 * (hole * hole * (10.0 - k) + cb * cb * k);
    assert!(rel(v - volume(&mut s), removed(5.5, 9.5, 5.5) - removed(3.6, 6.5, 3.5)) < 1e-3);
    // `clearance: null` takes the record away and leaves the hole as it is.
    run(&mut s, "timeline.edit", json!({"feature": "Bolt", "set": {"clearance": null}}));
    assert_eq!(hole(&s, "Bolt"), (None, [5.5, 9.5, 5.5]));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Bolt", "command": "solid.hole", "params": {"position": [10, 20, 10], "clearance": "M5", "head": "ISO 4762"}}),
    );
    // Redefined from its numbers, it is no clearance hole any more.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Bolt", "command": "solid.hole", "params": {"position": [10, 20, 10], "diameter": 5.5, "type": "counterbore", "cb_diameter": 9.5, "cb_depth": 5.5}}),
    );
    assert_eq!(hole(&s, "Bolt"), (None, [5.5, 9.5, 5.5]));
}

/// #17728: a countersunk screw's head (ISO 10642) gets a 90° countersink as wide as its head plus
/// `head_gap` each side, so the head sits `head_gap` below the face.
#[test]
fn countersink_for_a_countersunk_screw_head() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 10}));
    let v0 = volume(&mut s);
    let hole = cmd::clearance_diameter("M6", "normal").unwrap();
    // A through hole with a 90° countersink `d` wide at the face: the cone's frustum, then the hole.
    let removed = |d: f64| {
        let h = (d - hole) / 2.0;
        PI * h / 12.0 * (d * d + d * hole + hole * hole) + PI * hole * hole / 4.0 * (10.0 - h)
    };
    let recess = |s: &Session| match s.doc.features.last().map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Hole { hole: solidcraft_doc::HoleKind::Countersink { cs_diameter, cs_angle, .. }, .. }) => {
            (cs_diameter.as_str().to_string(), cs_angle.as_str().to_string())
        }
        other => panic!("not a countersink: {other:?}"),
    };
    // ISO 10642 M6: dk 13.44, plus the 0.5 mm gap each side; the type follows the head.
    run(&mut s, "solid.hole", json!({"position": [10, 15, 10], "clearance": "M6", "head": "ISO 10642"}));
    let v1 = volume(&mut s);
    assert_eq!(recess(&s), ("14.44 mm".to_string(), "90 deg".to_string()));
    assert!(rel(v0 - v1, removed(14.44)) < 1e-3, "{} vs {}", v0 - v1, removed(14.44));
    // The family name parts.insert takes, no gap, and the type written out: flush with the face.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [30, 15, 10], "clearance": "M6", "head": "countersunk_socket_screw", "head_gap": 0, "type": "countersink"}),
    );
    let v2 = volume(&mut s);
    assert_eq!(recess(&s).0, "13.44 mm");
    assert!(rel(v1 - v2, removed(13.44)) < 1e-3, "{}", v1 - v2);
    // A diameter given by hand keeps its value.
    run(&mut s, "solid.hole", json!({"position": [50, 15, 10], "clearance": "M6", "head": "ISO 10642", "cs_diameter": 15}));
    assert_eq!(recess(&s).0, "15");
}

#[test]
fn head_countersink_is_the_head_plus_the_default_gap() {
    assert_eq!(cmd::head_countersink("ISO 10642", "M6"), Some(14.44), "dk 13.44");
    assert_eq!(cmd::head_countersink("countersunk_socket_screw", "M4x0.7"), Some(9.96), "dk 8.96, the pitch written out");
    assert_eq!(cmd::head_countersink("ISO 10642", "M2"), Some(5.7), "dk 4.7");
    assert_eq!(cmd::head_countersink("ISO 10642", "M1.6"), None, "the table starts at M2");
    assert_eq!(cmd::head_countersink("ISO 4762", "M6"), None, "a socket head is no countersunk head");
    assert_eq!(cmd::head_counterbore("ISO 10642", "M6"), None, "nor a counterbore's");
}

/// In an inch design, a bare length typed into a feature means inches (stored with the unit);
/// lengths with units and angles are left alone.
#[test]
fn bare_lengths_take_the_design_units() {
    let mut s = Session::default();
    s.doc_mut().units = "in".into();
    run(&mut s, "solid.box", json!({"length": 2, "width": "10 mm", "height": 1}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let max = |i: usize| m["bodies"][0]["bbox"]["max"][i].as_f64().unwrap_or(0.0);
    assert!((max(0) - 50.8).abs() < 1e-9 && (max(1) - 10.0).abs() < 1e-9 && (max(2) - 25.4).abs() < 1e-9, "{m}");
    let d = s.doc.features[0].param_names[2].clone();
    run(&mut s, "parameters.change", json!({"name": d, "expression": "2"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!((m["bodies"][0]["bbox"]["max"][2].as_f64().unwrap_or(0.0) - 50.8).abs() < 1e-9);
    assert_eq!(s.doc.features[0].kind.inputs()[2].1, "2 in");
}

/// Press Pull on a fillet's face changes its radius; on another curved face it offsets it.
#[test]
fn press_pull_on_curved_faces() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 10]], "radius": 3, "name": "Round"}));
    let corner = |r: f64| (4.0 - PI) * r * r / 4.0 * 20.0;
    assert!(rel(volume(&mut s), 24000.0 - corner(3.0)) < 1e-4);
    // A point on the fillet: the arc's middle.
    let c = Vec3::new(37.0, 3.0, 10.0);
    let on = c + Vec3::new(1.0, -1.0, 0.0).normalized().unwrap() * 3.0;
    let out = run(&mut s, "solid.press_pull", json!({"face": [on.x, on.y, on.z], "distance": 2}));
    assert_eq!(out["edited"], "Round", "{out}");
    assert!(rel(volume(&mut s), 24000.0 - corner(5.0)) < 1e-4, "{}", volume(&mut s));
    // A hole's wall: pulled along its normal (into the hole), the hole gets smaller.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 10}));
    let v0 = volume(&mut s);
    run(&mut s, "solid.press_pull", json!({"face": [25, 15, 10], "distance": 1}));
    let v1 = volume(&mut s);
    assert!(rel(v1 - v0, PI * (25.0 - 16.0) * 20.0) < 1e-3, "{v0} {v1}");
    // A shell's inner wall behind a fillet (`F3:inner(F2:blend(…))`) only names the fillet: it is
    // an Offset Face, not taken for the shell's fillet. The wall is a round of 3 in the cavity's
    // corner, tangent to the inner walls x = 38 and y = 38, its normals pointing at its axis (a
    // fillet in a concave edge of the body): pulled 0.5 into the cavity it goes back at
    // 3 + 0.5 = 3.5, still tangent to them (solidcraft#23043). The corner's area between the
    // walls and the round, (1 - pi/4) r², grows from r = 3 to 3.5, 18 high.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 40, 10]], "radius": 5}));
    run(&mut s, "solid.shell", json!({"faces": [[20, 20, 20]], "thickness": 2}));
    let on = Vec3::new(35.0, 35.0, 10.0) + Vec3::new(1.0, 1.0, 0.0).normalized().unwrap() * 3.0;
    let v0 = volume(&mut s);
    let out = run(&mut s, "solid.press_pull", json!({"face": [on.x, on.y, on.z], "distance": 0.5}));
    assert!(out["name"].as_str().is_some_and(|n| n.starts_with("OffsetFace")) && out.get("edited").is_none(), "{out}");
    let grown = (1.0 - PI / 4.0) * (3.5 * 3.5 - 3.0 * 3.0) * 18.0;
    // Each volume to the measure's 2e-7.
    assert!((volume(&mut s) - v0 - grown).abs() < 4e-7 * v0, "{} vs {grown}", volume(&mut s) - v0);
}

/// A Ø1000 sphere cut flat at z = 499.99975 (a flat 1 mm across, its rim at r 0.4999999) with a
/// Ø0.12 blind hole 0.5 deep whose wall is 0.00002 inside the rim shells closed at 0.06. Since
/// #24728 the shell's seam clearing skipped the rim pieces' ends, and the shell was refused as
/// "a corner of a pad or hole touches the edge of its face" (#26778, fixed with #26777).
/// By hand: the body is the sphere less its cap and the hole. The hollow is the sphere of
/// 499.94 cut flat at 499.93975, less the hole's wall thickened to r 0.12, from 499.43975 up
/// to that flat. The thickened wall runs 0.06 past the flat's rim, where the hollow's sphere is
/// below the flat by at most (0.56² - 0.5²) / 1000 = 6.4e-5 over less than 0.02 mm², so it
/// counts less than 2e-6 mm³: within 1e-10 of the result.
#[test]
fn a_hole_just_inside_the_rim_of_a_small_flat_on_a_large_sphere_shells() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 500, "body_name": "Part"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 1002, "width": 1002, "height": 500, "corner": [-501, -501, 499.99975], "operation": "cut", "targets": ["Part"]}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 0.06, "height": 0.5, "base": [0.43998, 0, 499.49975], "axis": "Z", "operation": "cut", "targets": ["Part"]}),
    );
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 0.06, "body": "Part"}));
    let cut = |r: f64, z: f64| {
        let h = r - z;
        4.0 / 3.0 * PI * r.det_powi(3) - PI * h * h * (3.0 * r - h) / 3.0
    };
    let body = cut(500.0, 499.99975) - PI * 0.06 * 0.06 * 0.5;
    let hollow = cut(499.94, 499.93975) - PI * 0.12 * 0.12 * 0.5;
    let v = volume(&mut s);
    // (the two volumes near 5.2e8 each lose about 1e-7 to rounding when subtracted)
    assert!(rel(v, body - hollow) < 1e-10, "{v} against {}", body - hollow);
}

/// #4986: Press Pull on a chamfer's flat face changes the chamfer's distance, as on a fillet's
/// face it changes the radius, rather than extruding the face.
#[test]
fn press_pull_on_a_chamfer_face_edits_the_chamfer() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.chamfer", json!({"edges": [[40, 0, 10]], "distance": 3, "name": "Bevel"}));
    let cut = |d: f64| d * d / 2.0 * 20.0;
    assert!(rel(volume(&mut s), 24000.0 - cut(3.0)) < 1e-6);
    // The chamfer's face runs from (37, 0) to (40, 3); its middle.
    let out = run(&mut s, "solid.press_pull", json!({"face": [38.5, 1.5, 10], "distance": 2}));
    assert_eq!(out["edited"], "Bevel", "{out}");
    assert_eq!(s.doc.features.len(), 2, "no extrude added");
    assert!(rel(volume(&mut s), 24000.0 - cut(5.0)) < 1e-6, "{}", volume(&mut s));
    // A point on the flat front face 0.02 mm from its edge with the chamfer (which now runs from
    // (35, 0) to (40, 5)) is the front face's: it is extruded, the chamfer is left alone.
    let mut t = Session::default();
    run(&mut t, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut t, "solid.chamfer", json!({"edges": [[40, 0, 10]], "distance": 3, "name": "Bevel"}));
    let out = run(&mut t, "solid.press_pull", json!({"face": [36.98, 0, 10], "distance": 1}));
    assert!(out.get("edited").is_none(), "{out}");
    assert!(matches!(t.doc.features.last().map(|f| &f.kind), Some(solidcraft_doc::FeatureKind::Extrude { .. })), "an extrude added: {out}");
    assert!(
        matches!(&t.doc.features[1].kind, solidcraft_doc::FeatureKind::Chamfer { distance, .. } if distance == "3"),
        "{:?}",
        t.doc.features[1].kind
    );
    // Too far in (past zero) or too far out: an error, the chamfer as it was.
    let on = [39.0, 1.0, 10.0];
    for d in [-10.0, 1e9] {
        assert!(s.execute("solid.press_pull", &json!({"face": on, "distance": d})).is_err(), "{d}");
        assert!(rel(volume(&mut s), 24000.0 - cut(5.0)) < 1e-6, "{d}: {}", volume(&mut s));
    }
    // An unequal chamfer's first distance changes and its second stays; an angle chamfer keeps
    // its angle.
    // Each chamfer's face crosses the corner's bisector at legs a, b: (40 - u, u), u = ab / (a + b).
    let tan30 = (PI / 6.0).det_tan();
    for (extra, u) in [(json!({"distance2": 4}), 8.0 / 6.0), (json!({"angle": "30 deg"}), 2.0 * tan30 / (1.0 + tan30))] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
        let mut p = json!({"edges": [[40, 0, 10]], "distance": 2, "name": "Bevel"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(&mut s, "solid.chamfer", p);
        let v0 = volume(&mut s);
        let out = run(&mut s, "solid.press_pull", json!({"face": [40.0 - u, u, 10.0], "distance": 1}));
        assert_eq!(out["edited"], "Bevel", "{extra}: {out}");
        assert_eq!(s.doc.features.len(), 2, "{extra}");
        let Some(solidcraft_doc::FeatureKind::Chamfer { distance2, angle, .. }) = s.doc.features.last().map(|f| &f.kind) else { panic!("{extra}") };
        assert_eq!(distance2.as_ref().map(|e| e.to_string()), extra.get("distance2").map(|v| v.to_string()), "{extra}");
        assert_eq!(angle.as_ref().map(|e| e.to_string()), extra.get("angle").and_then(|v| v.as_str()).map(str::to_string), "{extra}");
        assert!(volume(&mut s) < v0 - 1.0, "{extra}: a bigger chamfer cuts more");
    }
}

/// A cut in one component leaves other components' bodies alone unless they are named as
/// participants; auto join/cut looks at the active component only.
#[test]
fn booleans_stay_in_their_component() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": format!("{name}Box")}));
    }
    // A's box spans x 0…20, B's x 20…40 (in their own frames, both occurrences in place).
    run(&mut s, "component.activate", json!({"component": "A"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [8, 2], "p1": [28, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    let vol = |s: &mut Session, b: &str| run(s, "inspect.measure", json!({"bodies": [b]}))["total"]["volume_mm3"].as_f64().unwrap_or(0.0);
    assert_eq!(auto_operation(&s, &json!({"sketch": "Slot", "distance": 10})).unwrap(), Some("cut"));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 10, "operation": "cut", "name": "Cut"}));
    assert!((vol(&mut s, "ABox") - (2000.0 - 12.0 * 6.0 * 10.0)).abs() < 1e-6, "{}", vol(&mut s, "ABox"));
    assert!((vol(&mut s, "BBox") - 2000.0).abs() < 1e-6, "B untouched: {}", vol(&mut s, "BBox"));
    // Named as a participant, B is cut too.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 10, "operation": "cut", "participants": ["ABox", "BBox"]}));
    assert!((vol(&mut s, "BBox") - (2000.0 - 8.0 * 6.0 * 10.0)).abs() < 1e-6, "{}", vol(&mut s, "BBox"));
    assert!(s.execute("solid.extrude", &json!({"sketch": "Slot", "distance": 1, "operation": "cut", "participants": ["Nope"]})).is_err());
}

/// #1234: a cut sketched in the root, where there is no body, through a body in each of two
/// components cuts both (the root has nothing of its own to cut). A cut in a component with a
/// body of its own still stays there (`booleans_stay_in_their_component`).
#[test]
fn a_cut_from_a_component_without_bodies_cuts_the_parts_it_meets() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 30)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": format!("{name}Box")}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 2], "p1": [40, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 10, "operation": "cut"}));
    let vol = |s: &mut Session, b: &str| run(s, "inspect.measure", json!({"bodies": [b]}))["total"]["volume_mm3"].as_f64().unwrap_or(0.0);
    assert!((vol(&mut s, "ABox") - (2000.0 - 10.0 * 6.0 * 10.0)).abs() < 1e-6, "{}", vol(&mut s, "ABox"));
    assert!((vol(&mut s, "BBox") - (2000.0 - 10.0 * 6.0 * 10.0)).abs() < 1e-6, "{}", vol(&mut s, "BBox"));
}

/// A unit-less parameter used as a length means the design's units.
#[test]
fn unitless_parameters_used_as_lengths_take_the_design_units() {
    let mut s = Session::default();
    s.doc_mut().units = "in".into();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "2", "unit": ""}));
    run(&mut s, "solid.box", json!({"length": "w", "width": "w * 1", "height": "10 mm"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let max = |i: usize| m["bodies"][0]["bbox"]["max"][i].as_f64().unwrap_or(0.0);
    assert!((max(0) - 50.8).abs() < 1e-9 && (max(1) - 50.8).abs() < 1e-9 && (max(2) - 10.0).abs() < 1e-9, "{m}");
}

/// A chamfer on a tapered pocket survives parameter edits and undo/redo.
#[test]
fn chamfer_sloped_basin_rim_recomputes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30}));
    for (name, z, p0, p1) in [("Rim", 30, [20, 4], [80, 50]), ("Floor", 10, [30, 20], [70, 40])] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Rim"}, {"sketch": "Floor"}], "operation": "cut"}));
    run(&mut s, "parameters.add", json!({"name": "rim_chamfer", "expression": "1 mm"}));
    let base = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [[50, 4, 30]], "distance": "rim_chamfer"}));
    let expected = |size: f64| {
        let wall_slope: f64 = (20.0 - 4.0) / (30.0 - 10.0); // horizontal run / vertical drop
        let drop = size / (1.0 + wall_slope.det_powi(2)).sqrt();
        base - 0.5 * size * drop * (60.0 - drop / 3.0)
    };
    assert!(rel(volume(&mut s), expected(1.0)) < 1e-8);
    let edited = run(&mut s, "parameters.change", json!({"name": "rim_chamfer", "expression": "2 mm"}));
    assert_eq!(edited["errors"].as_array().unwrap().len(), 0, "{edited}");
    assert!(rel(volume(&mut s), expected(2.0)) < 1e-8);
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), expected(1.0)) < 1e-8);
    run(&mut s, "edit.redo", json!({}));
    assert!(rel(volume(&mut s), expected(2.0)) < 1e-8);
}

/// #15937: a disc of radius 60 and height 20 with a waist turned 3 mm deep into its side (a circle
/// of radius 18 1/6 about r = 75 1/6, z = 10 revolved as a cut, which meets the side at z = 0 and
/// z = 20), its top edge and then its bottom edge chamfered 0.5 mm, failed ("status 1001"). Each
/// edge loses, by Pappus, the section between the top (or bottom), the waist's arc and the line
/// joining the points 0.5 mm from the edge along each; the waist itself takes the circle's
/// segment inside r = 60.
#[test]
fn a_chamfer_where_a_turned_waist_meets_the_end_of_a_disc_builds() {
    let (cx, cz, rr) = (451.0 / 6.0, 10.0, 109.0 / 6.0);
    let on_arc = |t: f64| [cx + rr * t.det_cos(), cz + rr * t.det_sin()];
    // The swept volume of a closed (r, z) polygon: 2 pi times its area times its centroid's r.
    let swept = |p: &[[f64; 2]]| {
        let mr: f64 = p.iter().zip(p.iter().cycle().skip(1)).map(|(u, w)| (u[0] + w[0]) * (u[0] * w[1] - w[0] * u[1])).sum();
        PI * mr.abs() / 3.0
    };
    let n = 20_000;
    // The waist: the circle's arc from (60, 0) round through (57, 10) to (60, 20), closed by r = 60.
    let (t0, t1) = ((-10.0f64).det_atan2(60.0 - cx), (10.0f64).det_atan2(60.0 - cx));
    let t0 = if t0 < 0.0 { t0 + 2.0 * PI } else { t0 };
    let waist: Vec<[f64; 2]> = (0..=n).map(|i| on_arc(t1 + (t0 - t1) * i as f64 / n as f64)).collect();
    let base = PI * 3600.0 * 20.0 - swept(&waist);
    // The top edge at (60, 20): 0.5 in along the top, and 0.5 (as a chord) down the arc.
    let tb = t1 + 2.0 * (0.25 / rr).det_asin();
    let mut top = vec![[60.0, 20.0], [59.5, 20.0]];
    top.extend((0..=n).map(|i| on_arc(tb + (t1 - tb) * i as f64 / n as f64)));
    let chamfer = swept(&top);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Disc"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 60}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Disc", "distance": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Waist"}));
    run(&mut s, "sketch.circle.center", json!({"center": [cx, -cz], "radius": rr}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Waist", "axis": "Z", "operation": "cut"}));
    assert!(rel(volume(&mut s), base) < 1e-6, "{} vs {base}", volume(&mut s));
    for (i, z) in [20, 0].into_iter().enumerate() {
        if let Err(e) = s.execute("solid.chamfer", &json!({"edges": [[-60, 0, z]], "distance": ".5"})) {
            panic!("the edge at z = {z}: {e}");
        }
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{m}");
        assert_eq!(m["bodies"][0]["closed"], json!(true), "{m}");
        assert_eq!(m["bodies"][0]["faces"].as_u64(), Some(4 + i as u64), "{m}");
        let removed = base - volume(&mut s);
        let want = chamfer * (i + 1) as f64;
        assert!(rel(removed, want) < 1e-4, "the edge at z = {z}: removed {removed} vs {want}");
    }
}

/// Chamfers with two distances or a distance and an angle.
#[test]
fn unequal_chamfers() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    // Top front edge: 2 along the top (the face facing up), 4 down the front.
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 20]], "distance": 2, "distance2": 4}));
    assert!(rel(volume(&mut s), 24000.0 - 0.5 * 2.0 * 4.0 * 40.0) < 1e-6, "{}", volume(&mut s));
    // Bottom back edge: 3 along the bottom, at 30° from it (down the back face 3·tan 30°).
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 30, 0]], "distance": 3, "angle": "30 deg", "flip": true}));
    let d2 = 3.0 * (30f64).to_radians().det_tan();
    assert!(rel(volume(&mut s), 24000.0 - 160.0 - 0.5 * 3.0 * d2 * 40.0) < 1e-6, "{}", volume(&mut s));
    assert!(s.execute("solid.chamfer", &json!({"edges": [[0, 15, 20]], "distance": 1, "distance2": 2, "angle": "30 deg"})).is_err());
}

/// #15772: a 70 x 48 x 45 block, its top long edges chamfered 4 mm, the chamfers' edges with the
/// top rounded 2 mm and with the sides 5 mm, then the end face's outline (the two sides, the
/// rounds, the chamfers and the top: nine edges) rounded 2 mm, which failed. Every face along
/// the outline is square to the end face, so each round takes the spandrel
/// `A = r² (1 - pi / 4)` swept along the outline, its centroid `c = r (10 - 3 pi) / (12 - 3 pi)`
/// in from each face: on the four arcs, turning pi in all, it runs `c pi` shorter than the
/// outline. A chamfer instead takes `r² / 2`, its centroid `r / 3` in.
#[test]
fn rounding_the_end_outline_of_a_block_with_rounded_chamfers_builds() {
    let t = (PI / 8.0).det_tan();
    // the end's outline: the sides up to the chamfers, the chamfers, the top; each 45 deg turn
    // rounded at 5 (sides) or 2 (top), which shortens it by 2 rho tan 22.5 deg and adds rho pi / 4
    let outline = 2.0 * 41.0 + 2.0 * 4.0 * 2f64.sqrt() + 40.0 - 2.0 * 2.0 * (5.0 + 2.0) * t + 2.0 * (5.0 + 2.0) * PI / 4.0;
    // the block less the chamfers' prisms and the four rounds of 45 deg turns along its 70 mm
    let base = 70.0 * 48.0 * 45.0 - 2.0 * 8.0 * 70.0 - 2.0 * 70.0 * (25.0 + 4.0) * (t - PI / 8.0);
    let ends = json!([
        [70.0, 0, 19.464466094067262],
        [70, 0.380602337443566, 40.842349349959974],
        [70, 2.4393398282201746, 43.43933982822018],
        [70, 4.063060260016002, 44.84775906502257],
        [70, 24, 45],
        [70, 43.936939739983984, 44.847759065022586],
        [70, 45.56066017177982, 43.43933982822018],
        [70, 47.61939766255644, 40.84234934995996],
        [70, 48, 19.464466094067255]
    ]);
    let r: f64 = 2.0;
    let fillet = r * r * (1.0 - PI / 4.0) * (outline - r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI) * PI);
    let chamfer = r * r / 2.0 * (outline - r / 3.0 * PI);
    for (command, removed) in [("solid.fillet", fillet), ("solid.chamfer", chamfer)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 70, "width": 48, "height": 45}));
        run(&mut s, "solid.chamfer", json!({"edges": [[35, 0, 45], [35, 48, 45]], "distance": "4 mm"}));
        run(&mut s, "solid.fillet", json!({"edges": [[35, 4, 45], [35, 44, 45]], "radius": "2 mm"}));
        run(&mut s, "solid.fillet", json!({"edges": [[35, 0, 41], [35, 48, 41]], "radius": "5 mm"}));
        assert!(rel(volume(&mut s), base) < 1e-9, "{} vs {base}", volume(&mut s));
        let size = if command == "solid.fillet" { "radius" } else { "distance" };
        let mut p = json!({"edges": ends});
        p[size] = json!("2 mm");
        if let Err(e) = s.execute(command, &p) {
            panic!("{command}: {e}");
        }
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{command}: {m}");
        assert_eq!(m["bodies"][0]["closed"], json!(true), "{command}: {m}");
        assert_eq!(m["bodies"][0]["faces"].as_u64(), Some(12 + 9), "{command}: {m}");
        let v = volume(&mut s);
        assert!(rel(base - v, removed) < 1e-6, "{command}: removed {} vs {removed}", base - v);
    }
}

/// Unequal chamfers of a cylinder's circular rims: each cross-section is a right triangle
/// revolved about the axis (Pappus: area × the path of its centroid).
#[test]
fn unequal_chamfers_on_circular_rims() {
    use std::f64::consts::PI;
    let ring = |r: [f64; 3], legs: (f64, f64)| 2.0 * PI * (r[0] + r[1] + r[2]) / 3.0 * 0.5 * legs.0 * legs.1;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20}));
    // The measured volume is of the meshed cylinder: compare what each chamfer takes away.
    let full = volume(&mut s);
    assert!(rel(full, PI * 100.0 * 20.0) < 1e-3);
    // Top rim: 2 across the top (the face facing up), 3 down the wall.
    run(&mut s, "solid.chamfer", json!({"edges": [[10, 0, 20]], "distance": 2, "distance2": 3}));
    let top = ring([10.0, 8.0, 10.0], (2.0, 3.0));
    assert!(rel(full - volume(&mut s), top) < 5e-3, "{} vs {top}", full - volume(&mut s));
    // Bottom rim: 2 along the bottom at 30° from it (flipped: the wall would be first).
    run(&mut s, "solid.chamfer", json!({"edges": [[10, 0, 0]], "distance": 2, "angle": "30 deg", "flip": true}));
    let d2 = 2.0 * 30f64.to_radians().det_tan();
    let bottom = ring([10.0, 8.0, 10.0], (2.0, d2));
    assert!(rel(full - volume(&mut s), top + bottom) < 5e-3, "{} vs {}", full - volume(&mut s), top + bottom);
    // Flipped on the top rim instead: 2 down the wall, 3 across the top (a different solid).
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.chamfer", json!({"edges": [[10, 0, 20]], "distance": 2, "distance2": 3, "flip": true}));
    let flipped = ring([10.0, 7.0, 10.0], (2.0, 3.0));
    assert!(rel(full - volume(&mut s), flipped) < 5e-3, "{} vs {flipped}", full - volume(&mut s));
}

/// A solid box top is not a rim: Lip says to Shell first (#10437).
#[test]
fn lip_on_a_solid_box_says_to_shell_first() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    let err = s.execute("plastic.lip", &json!({"face": [20, 15, 10], "width": 1, "height": 2})).unwrap_err().to_string();
    assert!(err.contains("Shell"), "{err}");
    assert!(err.contains("rim") || err.contains("opening"), "{err}");
}

/// An enclosure built in the usual order: shell, bosses, then the lip on the rim.
#[test]
fn lip_after_boss() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 30}));
    run(&mut s, "solid.shell", json!({"faces": [[40, 25, 30]], "thickness": 2}));
    run(&mut s, "plastic.boss", json!({"position": [10, 10, 2], "diameter": 7, "height": 12, "hole_diameter": 2.5}));
    run(&mut s, "plastic.boss", json!({"position": [70, 40, 2], "diameter": 7, "height": 12, "hole_diameter": 2.5}));
    let v0 = volume(&mut s);
    run(&mut s, "plastic.lip", json!({"face": [1, 25, 30], "width": 1, "height": 2}));
    // The band inside the rim, 1 wide and 2 high: (78 × 48 − 76 × 46) × 2; the bosses stop
    // at z = 14, well under it.
    let inside = (78.0 * 48.0 - 76.0 * 46.0) * 2.0;
    assert!(rel(volume(&mut s) - v0, inside) < 1e-6, "{}", volume(&mut s) - v0);
    // Bosses up to the rim, with ribs, against a wall; lips, grooves and outside rims. None
    // reaches the rim's bands, so each lip adds, and the groove (no gap) takes, its band: the
    // inside one (78 × 48 − 76 × 46) × 2, the outside one (80 × 50 − 78 × 48) × 2.
    let bosses = [
        json!({"position": [15, 15, 2], "diameter": 8, "height": 28, "hole_diameter": 3}),
        // Ribs out to the inner walls (15 − 4 − 9 = 2), and short of them.
        json!({"position": [15, 15, 2], "diameter": 8, "height": 12, "ribs": 4, "rib_thickness": 1.5, "rib_length": 9}),
        json!({"position": [15, 15, 2], "diameter": 8, "height": 12, "ribs": 4, "rib_thickness": 1.5, "rib_length": 6}),
        json!({"position": [5.5, 25, 2], "diameter": 7, "height": 12, "hole_diameter": 2.5}),
        json!({"position": [40, 25, 2], "diameter": 8, "height": 20, "draft": "1 deg", "fillet": 1}),
    ];
    let outside = (80.0 * 50.0 - 78.0 * 48.0) * 2.0;
    let lips = [
        (json!({"face": [1, 25, 30], "width": 1, "height": 2}), inside),
        (json!({"face": [1, 25, 30], "width": 1, "height": 2, "type": "groove"}), -inside),
        (json!({"face": [1, 25, 30], "width": 1, "height": 2, "side": "outside"}), outside),
    ];
    for (i, b) in bosses.iter().enumerate() {
        for (j, (l, band)) in lips.iter().enumerate() {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 30}));
            run(&mut s, "solid.shell", json!({"faces": [[40, 25, 30]], "thickness": 2}));
            let r = s.execute("plastic.boss", b);
            assert!(r.is_ok(), "boss {i}: {r:?}");
            let v0 = volume(&mut s);
            let r = s.execute("plastic.lip", l);
            assert!(r.is_ok(), "boss {i} lip {j}: {r:?}");
            assert!(rel(volume(&mut s) - v0, *band) < 1e-6, "boss {i} lip {j}: {} vs {band}", volume(&mut s) - v0);
        }
    }
}

/// A lip on a rim with a face elsewhere in line with the pick: a notch under the floor whose
/// wall lies in the plane y = 25 through the picked point. The pick is the rim's, the face the
/// point lies on, not the first face whose plane runs through it.
#[test]
fn lip_on_a_rim_in_line_with_another_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 30}));
    run(&mut s, "solid.shell", json!({"faces": [[40, 25, 30]], "thickness": 2}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 1, "corner": [30, 25, 0], "operation": "cut", "targets": ["Body1"]}));
    let v0 = volume(&mut s);
    run(&mut s, "plastic.lip", json!({"face": [1, 25, 30], "width": 1, "height": 2}));
    // The band inside the rim, 1 wide and 2 high: (78 × 48 − 76 × 46) × 2.
    assert!(rel(volume(&mut s) - v0, 496.0) < 1e-6, "{}", volume(&mut s) - v0);
}

/// A drilled hole as deep as the plate: the drill point breaks through the bottom.
#[test]
fn hole_as_deep_as_the_plate() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 25, "height": 10}));
    let v0 = volume(&mut s);
    // The depth is to the drill point's shoulder: the bore, radius 3, runs the plate's 10 and the
    // point is in the air below it.
    run(&mut s, "solid.hole", json!({"position": [25, 12.5, 10], "diameter": 6, "depth": 10, "type": "drilled"}));
    let v = volume(&mut s);
    assert!((v0 - v - PI * 9.0 * 10.0).abs() < 4e-7 * v0, "{v0} {v}");
    // Other sizes and places, the defaults, and a tapped hole: each a through bore of its drill,
    // 10 long. The 8.5 at (12, 6) overlaps the 5 at (10, 10) (√20 apart, under 2.5 + 4.25), so
    // it takes its bore less the lens they share, 10 long.
    let (r, q, d) = (2.5f64, 4.25f64, 20f64.sqrt());
    let lens = r * r * ((d * d + r * r - q * q) / (2.0 * d * r)).det_acos() + q * q * ((d * d + q * q - r * r) / (2.0 * d * q)).det_acos()
        - 0.5 * ((-d + r + q) * (d + r - q) * (d - r + q) * (d + r + q)).sqrt();
    for (i, (p, cut)) in [
        (json!({"position": [10, 10, 10], "diameter": 5, "depth": 10, "type": "drilled"}), PI * 6.25 * 10.0),
        (json!({"position": [40, 15, 10], "diameter": 5, "depth": 10}), PI * 6.25 * 10.0),
        (json!({"position": [12, 6, 10], "diameter": 8.5, "depth": 10}), (PI * q * q - lens) * 10.0),
        // M6 × 1: the tap maker's 5.0 drill.
        (json!({"position": [30, 7, 10], "thread": "M6", "depth": 10}), PI * 6.25 * 10.0),
        (json!({"position": [20, 18, 10], "diameter": 4, "depth": 10, "tip_angle": 90}), PI * 4.0 * 10.0),
    ]
    .into_iter()
    .enumerate()
    {
        let before = volume(&mut s);
        let r = s.execute("solid.hole", &p);
        assert!(r.is_ok(), "{i} {p}: {r:?}");
        let v = volume(&mut s);
        assert!((before - v - cut).abs() < 4e-7 * before, "{i} {p}: {} vs {cut}", before - v);
    }
}

/// #7520: a hole that names no bodies leaves hidden ones alone, as a cut does (#3961), and keeps
/// doing so once they are shown again. Its face is named on the body it drills, not on a hidden
/// one whose face lies in the same plane; with nothing hidden, it still drills every body.
#[test]
fn a_hole_leaves_hidden_bodies_alone() {
    let setup = |hide: bool| {
        let mut s = Session::default();
        // Two bodies whose bottom faces share the plane z = 0, the hidden one made first.
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Block"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "operation": "new", "body_name": "Plate"}));
        if hide {
            run(&mut s, "browser.visibility", json!({"items": ["Block"], "visible": false}));
        }
        // The name of the plate's face that is picked, before the hole takes the point away.
        let picked =
            solidcraft_doc::naming::face_name_at_body(s.world_state().unwrap().body("Plate").unwrap(), cad_values::Vec3::new(20.0, 20.0, 0.0));
        let r = s.execute("solid.hole", &json!({"position": [20, 20, 0], "diameter": 5, "depth": 10, "name": "Hole1"})).unwrap();
        (s, r, picked)
    };
    let vol = |s: &Session, name: &str| solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().volume;
    let (block, plate) = (40.0 * 40.0 * 20.0, 40.0 * 40.0 * 5.0);
    let (mut hidden, r, picked) = setup(true);
    assert_eq!(r["changed_bodies"], json!(["Plate"]));
    assert!((vol(&hidden, "Block") - block).abs() < 1e-6, "the hidden body is not drilled");
    assert!(vol(&hidden, "Plate") < plate - 1.0, "the shown one is");
    let hole = hidden.doc.find_feature("Hole1").unwrap();
    assert!(picked.is_some());
    assert_eq!((hole.participants.clone(), hole.face_names.first().cloned()), (vec!["Plate".to_string()], picked));
    run(&mut hidden, "browser.visibility", json!({"items": ["Block"], "visible": true}));
    assert!((vol(&hidden, "Block") - block).abs() < 1e-6, "shown again, it stays as it was");
    let (shown, r, _) = setup(false);
    assert_eq!(r["changed_bodies"], json!(["Block", "Plate"]), "with nothing hidden, both are drilled");
    assert!(vol(&shown, "Block") < block - 1.0 && vol(&shown, "Plate") < plate - 1.0);
}

/// #7520 (review): the body whose face is picked is drilled even while it is hidden (picked
/// through Select Other, or hidden with the dialog open), and editing a hole made with nothing
/// hidden keeps drilling every body, though one is hidden at the time of the edit.
#[test]
fn a_hole_drills_its_picked_body_and_an_edit_keeps_its_scope() {
    let stack = || {
        let mut s = Session::default();
        // Two plates stacked: Lower z 0..5, Upper z 5..10.
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "body_name": "Lower"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 5], "length": 40, "width": 40, "height": 5, "operation": "new", "body_name": "Upper"}));
        s
    };
    let vol = |s: &Session, name: &str| solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().volume;
    let plate = 40.0 * 40.0 * 5.0;
    let hole = |d: f64| json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": d, "depth": 20, "name": "Hole1"});

    // The picked face is on the hidden Upper: it is drilled, and so is the shown Lower below.
    let mut s = stack();
    run(&mut s, "browser.visibility", json!({"items": ["Upper"], "visible": false}));
    let r = s.execute("solid.hole", &hole(5.0)).unwrap();
    assert_eq!(r["changed_bodies"], json!(["Lower", "Upper"]), "the picked body is drilled though hidden");
    assert!(vol(&s, "Upper") < plate - 1.0 && vol(&s, "Lower") < plate - 1.0);

    // Made with nothing hidden, then edited with Lower hidden: both stay drilled, at the new size.
    let mut s = stack();
    run(&mut s, "solid.hole", hole(5.0));
    let small = vol(&s, "Lower");
    assert!(small < plate - 1.0);
    run(&mut s, "browser.visibility", json!({"items": ["Lower"], "visible": false}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Hole1", "command": "solid.hole", "params": {"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 20}}),
    );
    assert!(s.doc.find_feature("Hole1").unwrap().participants.is_empty(), "the edit keeps the hole's scope");
    assert!(vol(&s, "Lower") < small - 1.0, "the hidden Lower keeps its hole, now wider");
    assert!(vol(&s, "Upper") < small - 1.0);
}

/// #7520 (history): a hole made with a body hidden stores the bodies it drills, so it replays
/// the same way: volumes match exactly after a save and reopen, a rebuild from scratch, undo and
/// redo, showing the hidden body, renaming bodies and editing an earlier feature.
#[test]
fn a_hole_made_with_a_hidden_body_replays_the_same() {
    let build = |plate_height: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Block"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": plate_height, "operation": "new", "body_name": "Plate"}));
        run(&mut s, "browser.visibility", json!({"items": ["Block"], "visible": false}));
        run(&mut s, "solid.hole", json!({"position": [20, 20, 0], "diameter": 5, "depth": 3, "name": "Hole1"}));
        s
    };
    let vol = |s: &Session, name: &str| solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().volume;
    // A new session evaluated from the saved text alone, as a rebuild from scratch does.
    let scratch = |s: &Session| Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let s = build(5.0);
    let (block, plate) = (vol(&s, "Block"), vol(&s, "Plate"));
    assert_eq!(block, 40.0 * 40.0 * 20.0, "the hidden body is not drilled");
    assert!(plate < 40.0 * 40.0 * 5.0 - 1.0, "the shown one is");
    let same = |s: &Session, what: &str| {
        assert_eq!(vol(s, "Block"), block, "{what}: Block");
        assert_eq!(vol(s, "Plate"), plate, "{what}: Plate");
    };
    // (1) Save and reopen.
    let dir = std::env::temp_dir().join(format!("solidcraft-hole-history-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("hole.solidcraft");
    let mut saved = build(5.0);
    run(&mut saved, "file.save_as", json!({"path": file.to_string_lossy()}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": file.to_string_lossy()}));
    same(&reopened, "reopened");
    let _ = std::fs::remove_dir_all(&dir);
    // (2) Rebuild from scratch.
    same(&scratch(&s), "rebuilt");
    // (3) Undo and redo.
    let mut u = build(5.0);
    run(&mut u, "edit.undo", json!({}));
    assert_eq!(vol(&u, "Plate"), 40.0 * 40.0 * 5.0, "undone: no hole");
    run(&mut u, "edit.redo", json!({}));
    same(&u, "redone");
    same(&scratch(&u), "redone and rebuilt");
    // (4) Show the hidden body, then rebuild.
    let mut shown = build(5.0);
    run(&mut shown, "browser.visibility", json!({"items": ["Block"], "visible": true}));
    same(&shown, "shown");
    same(&scratch(&shown), "shown and rebuilt");
    // (5) Rename the drilled body (and the hidden one), then rebuild.
    let mut renamed = build(5.0);
    run(&mut renamed, "body.rename", json!({"body": "Plate", "name": "Slab"}));
    run(&mut renamed, "body.rename", json!({"body": "Block", "name": "Core"}));
    for r in [&renamed, &scratch(&renamed)] {
        assert_eq!(vol(r, "Slab"), plate, "renamed: Slab");
        assert_eq!(vol(r, "Core"), block, "renamed: Core");
    }
    // (6) Edit an earlier feature (the plate's own box, then the hidden block's), then rebuild:
    // the same as a design made with the new size from the start.
    let feature = |s: &Session, body: &str| {
        let id = s.world_state().unwrap().body(body).unwrap().feature;
        s.doc.features.iter().find(|f| f.id == id).unwrap().name.clone()
    };
    let mut edited = build(5.0);
    let (plate_box, block_box) = (feature(&edited, "Plate"), feature(&edited, "Block"));
    run(&mut edited, "timeline.edit", json!({"feature": plate_box, "set": {"height": "8"}}));
    let fresh = build(8.0);
    for r in [&edited, &scratch(&edited)] {
        assert_eq!(vol(r, "Plate"), vol(&fresh, "Plate"), "plate edited");
        assert_eq!(vol(r, "Block"), block, "plate edited: Block");
    }
    run(&mut edited, "timeline.edit", json!({"feature": block_box, "set": {"height": "30"}}));
    for r in [&edited, &scratch(&edited)] {
        assert_eq!(vol(r, "Block"), 40.0 * 40.0 * 30.0, "block edited stays undrilled");
        assert_eq!(vol(r, "Plate"), vol(&fresh, "Plate"), "block edited: Plate");
    }
}

/// #7520 (review): with every body hidden, a hole still drills all of them, as before.
#[test]
fn a_hole_with_every_body_hidden_drills_them_all() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "operation": "new", "body_name": "Plate"}));
    run(&mut s, "browser.visibility", json!({"items": ["Block", "Plate"], "visible": false}));
    let r = s.execute("solid.hole", &json!({"position": [20, 20, 0], "diameter": 5, "depth": 3, "name": "Hole1"})).unwrap();
    assert_eq!(r["changed_bodies"], json!(["Block", "Plate"]));
    assert!(s.doc.find_feature("Hole1").unwrap().participants.is_empty());
}

/// Appearances outlive later features: a coloured face keeps its colour after a fillet on a
/// neighbouring edge; an imported STEP's body and face colours survive a hole.
#[test]
fn appearances_survive_later_features() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
    run(&mut s, "appearance.assign", json!({"faces": [[20, 15, 20]], "color": "#ff0000"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 0]], "radius": 3}));
    let red = |s: &mut Session, body: &str| {
        let l = run(s, "appearance.list", json!({ "body": body }));
        l["body"]["faces"].as_array().into_iter().flatten().any(|f| f["appearance"]["color"] == "#ff0000")
    };
    assert!(red(&mut s, "B"), "the top face is still red after the fillet");
    // Exported with a body colour and the red face, then opened: the colours come in as the
    // body's own; a hole afterwards keeps them.
    run(&mut s, "appearance.assign", json!({"bodies": ["B"], "color": "#2050c0"}));
    let dir = std::env::temp_dir().join(format!("solidcraft-paint-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let step = dir.join("painted.step");
    run(&mut s, "file.export", json!({"path": step.to_string_lossy()}));
    let mut t = Session::default();
    run(&mut t, "doc.open", json!({"path": step.to_string_lossy()}));
    let body = t.model.state().bodies[0].name.clone();
    let before = t.doc.body_color(&t.model.state().bodies[0]);
    assert!(before.is_some());
    run(&mut t, "solid.hole", json!({"position": [10, 10, 20], "diameter": 4}));
    let st = t.model.state();
    let b = st.body(&body).unwrap();
    assert!(b.body.paint().is_none(), "the hole made a new kernel body");
    assert_eq!(t.doc.body_color(b), before, "the imported body colour carries on");
    assert!(red(&mut t, &body), "the imported red face carries on");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The original #2 RGB import acceptance, including later topology and placement edits.
#[test]
fn imported_rgb_appearances_survive_edits_reopen_and_step_export() {
    let dir = std::env::temp_dir().join(format!("solidcraft-imported-rgb-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("rgb.step");
    let saved = dir.join("edited.solidcraft");
    let output = dir.join("edited.step");
    let mut source = Session::default();
    for (name, x, color) in [("Red", 0, "#ff0000"), ("Green", 40, "#00ff00"), ("Blue", 80, "#0000ff")] {
        run(&mut source, "solid.box", json!({"corner":[x,0,0],"length":30,"width":20,"height":20,"body_name":name}));
        run(&mut source, "appearance.assign", json!({"bodies":[name],"color":color}));
    }
    run(&mut source, "appearance.assign", json!({"faces":[[15,10,20]],"color":"#ffff00"}));
    run(&mut source, "file.export", json!({"path":input}));
    let check = |session: &Session| {
        let state = session.model.state();
        assert_eq!(state.bodies.len(), 3);
        for (name, color) in [("Red", [1., 0., 0.]), ("Green", [0., 1., 0.]), ("Blue", [0., 0., 1.])] {
            let body = state.body(name).unwrap();
            assert_eq!(session.doc.body_color(body), Some(color), "{name} retains its imported body colour");
        }
        let red = state.body("Red").unwrap();
        assert!(session.doc.face_colors(red).iter().any(|(_, look)| look.color == [255, 255, 0]), "Red retains its yellow top face");
        assert!(session.model.results.iter().all(|result| result.error.is_none()));
    };
    let mut edited = Session::default();
    run(&mut edited, "doc.open", json!({"path":input}));
    check(&edited);
    let initial_volume = volume(&mut edited);
    run(&mut edited, "solid.fillet", json!({"bodies":["Red"],"edges":[[0,10,20]],"radius":2}));
    check(&edited);
    run(&mut edited, "solid.move", json!({"bodies":["Red"],"translate":[0,0,5]}));
    check(&edited);
    run(&mut edited, "solid.box", json!({"corner":[85,5,15],"length":10,"width":10,"height":10,"body_name":"Cutter"}));
    run(&mut edited, "solid.combine", json!({"target":"Blue","tools":["Cutter"],"operation":"cut"}));
    check(&edited);
    run(&mut edited, "solid.box", json!({"corner":[65,0,0],"length":10,"width":20,"height":20,"body_name":"Joiner"}));
    run(&mut edited, "solid.combine", json!({"target":"Green","tools":["Joiner"],"operation":"join"}));
    check(&edited);
    let edited_volume = volume(&mut edited);
    // The join adds 5*20*20, the pocket removes 10*10*5, and the
    // radius-2 quarter-round replaces a 2*2 square along a 20 mm edge.
    let expected_volume = initial_volume + 2000. - 500. - (4. - PI) * 20.;
    assert!((edited_volume - expected_volume).abs() < 0.1, "{edited_volume} vs {expected_volume}");
    run(&mut edited, "edit.undo", json!({}));
    run(&mut edited, "edit.redo", json!({}));
    check(&edited);
    run(&mut edited, "file.save_as", json!({"path":saved}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path":saved}));
    check(&reopened);
    assert!(rel(volume(&mut reopened), edited_volume) < 1e-8);
    run(&mut reopened, "file.export", json!({"path":output}));
    let mut roundtrip = Session::default();
    run(&mut roundtrip, "doc.open", json!({"path":output}));
    check(&roundtrip);
    assert!(rel(volume(&mut roundtrip), edited_volume) < 1e-3);
    let _ = std::fs::remove_dir_all(dir);
}

/// Extrude To Object (a parallel face, with an offset; a slanted face) and From Object.
#[test]
fn extrude_to_and_from_objects() {
    let mut s = Session::default();
    // A 10 mm plate at z 30…40 to extrude up to, and a profile on XY.
    run(&mut s, "solid.box", json!({"corner": [0, 0, 30], "length": 40, "width": 40, "height": 10, "body_name": "Roof"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    let top = |s: &mut Session, b: &str| run(s, "inspect.measure", json!({"bodies": [b]}))["bodies"][0]["bbox"]["max"][2].as_f64().unwrap_or(0.0);
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [20, 20, 30], "body_name": "Post"}));
    assert!((top(&mut s, "Post") - 30.0).abs() < 1e-6, "{}", top(&mut s, "Post"));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [20, 20, 30], "to_offset": -5, "body_name": "Post"}));
    assert!((top(&mut s, "Post") - 25.0).abs() < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    // From the roof's top face (z 40) to 10 mm above it.
    run(&mut s, "solid.extrude", json!({"sketch": "P", "from": [20, 20, 40], "distance": 10, "body_name": "Post"}));
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["Post"]}));
    assert!((m["bodies"][0]["bbox"]["min"][2].as_f64().unwrap_or(0.0) - 40.0).abs() < 1e-6 && (top(&mut s, "Post") - 50.0).abs() < 1e-6, "{m}");
    // The To face is kept by its persistent name, so it is followed when it moves.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [20, 20, 30], "body_name": "Post"}));
    let name = s.doc.features.last().map(|f| f.face_names.clone()).unwrap_or_default();
    assert_eq!(name, vec!["F1:-z".to_string()], "the To face is stored by name");
    assert!(s.execute("solid.extrude", &json!({"sketch": "P", "to": "nope"})).is_err());
}

/// A cut that splits a body in two keeps a note on the feature, with the pieces' volumes, so
/// someone who targets the body by name sees which piece kept it (#29302). It is information, not a
/// warning; a cut that leaves one body says nothing.
#[test]
fn a_cut_that_splits_a_body_says_so() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-50, -10, 0], "length": 100, "width": 20, "height": 10, "name": "Bar", "body_name": "Bar"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [45, -15, -5], "length": 2, "width": 30, "height": 20, "operation": "cut", "targets": ["Bar"], "name": "Slot"}),
    );
    assert_eq!(s.model.results.last().and_then(|r| r.warning.clone()), None, "a split is no warning");
    let said = run(&mut s, "timeline.inspect", json!({"feature": "Slot"}))["note"].as_str().unwrap_or_default().to_string();
    assert!(said.contains("the cut split `Bar` into 2 bodies"), "{said:?}");
    assert!(said.contains("600 mm³") && said.contains("19000 mm³"), "{said:?}");
    let mut t = Session::default();
    run(&mut t, "solid.box", json!({"corner": [-50, -10, 0], "length": 100, "width": 20, "height": 10, "name": "Bar", "body_name": "Bar"}));
    run(
        &mut t,
        "solid.box",
        json!({"corner": [45, -5, -5], "length": 2, "width": 10, "height": 20, "operation": "cut", "targets": ["Bar"], "name": "Hole"}),
    );
    let said = t.model.results.last().and_then(|r| r.cut_split_note());
    assert_eq!(said, None, "a cut that leaves one body says nothing");
}

/// Undo with a sketch open for editing and nothing changed in it closes the editing and leaves the
/// features alone (#29572): Edit Sketch adds no undo step of its own, so Undo used to go back to
/// the step before it and take the last feature with it.
#[test]
fn undo_in_an_untouched_sketch_edit_keeps_the_last_feature() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 5, "name": "First", "body_name": "A"}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 8, "name": "Second", "body_name": "B"}));
    let features = s.doc.features.len();
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    assert!(s.active_sketch.is_some());
    run(&mut s, "edit.undo", json!({}));
    assert!(s.active_sketch.is_none(), "the untouched edit is closed");
    assert_eq!(s.doc.features.len(), features, "no feature was taken back");
    assert!(s.doc.find_feature("Second").is_some());
}

/// Extrude From a cylinder's side (#24031): the start follows the surface, z(y) = 18 - sqrt(49 - y²),
/// and so does the end, 5 higher. Each end has area 3 * 14 * asin(2/7); translation by 5 leaves
/// volume 3 * 4 * 5 and mean z = mean(z(y)) + 2.5.
#[test]
fn extrude_from_a_cylinder_sweeps_the_surface_at_both_ends() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0,0,18], "axis": [1,0,0], "radius": 7, "height": 25, "body_name": "Target"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [3,-2], "p1": [6,2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Profile", "from": [4,0,11], "distance": 5, "operation": "new", "body_name": "Probe"}));
    let (lo, hi, volume) = z_span_and_volume(&mut s, "Probe");
    assert!((lo - 11.0).abs() < 1e-6, "{lo}");
    assert!((hi - (23.0 - 45.0_f64.sqrt())).abs() < 1e-6, "{hi}");
    assert!((volume - 60.0).abs() < 1e-5, "{volume}");
    let angle = (2.0_f64 / 7.0).det_asin();
    let expected_area = 42.0 * angle;
    let faces = run(&mut s, "model.faces", json!({"body": "Probe"}));
    let curved = faces["faces"].as_array().unwrap().iter().filter(|f| f["area"].as_f64().is_some_and(|a| (a - expected_area).abs() < 1e-5)).count();
    assert_eq!(curved, 2, "{faces}");
    let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Probe"]}));
    let body = &measured["bodies"][0];
    assert_eq!(body["face_types"]["plane"], json!(4), "{body}");
    let c = &body["center_of_mass"];
    let expected_z = 20.5 - (2.0 * 45.0_f64.sqrt() + 49.0 * angle) / 4.0;
    for (axis, expected) in [4.5, 0.0, expected_z].iter().enumerate() {
        assert!((c[axis].as_f64().unwrap() - expected).abs() < 1e-5, "{body}");
    }
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Profile", "from": [4,0,11], "distance": 5, "taper": 3, "operation": "new", "body_name": "Tapered"}),
    );
    let warning = s.model.results.last().and_then(|r| r.warning.as_deref()).unwrap_or_default();
    assert!(warning.contains("From Object starts on a plane parallel to the sketch") && warning.contains("tapered"), "{warning}");
    let (lo, hi, _) = z_span_and_volume(&mut s, "Tapered");
    assert!((lo - 11.0).abs() < 1e-6 && (hi - 16.0).abs() < 1e-6, "{lo} {hi}");
}

/// A profile that doesn't land wholly on the cylinder's side keeps the level start at z = 18 - 7 = 11,
/// as 0.52.0 builds it: one wider than the cylinder (3 by 16, volume 240) and one hanging past the
/// cylinder's end at x = 0 (9 by 4, volume 180), each swept by 5.
#[test]
fn extrude_from_a_cylinder_with_an_overhanging_profile_keeps_the_level_start() {
    for (p0, p1, expected) in [([3, -8], [6, 8], 240.0), ([-3, -2], [6, 2], 180.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0,0,18], "axis": [1,0,0], "radius": 7, "height": 25, "body_name": "Target"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Profile", "from": [4,0,11], "distance": 5, "operation": "new", "body_name": "Probe"}));
        let result = s.model.results.last().unwrap();
        assert!(result.error.is_none(), "{p0:?} {p1:?}: {:?}", result.error);
        let warning = result.warning.as_deref().unwrap_or_default();
        assert!(warning.contains("From Object starts on a plane parallel to the sketch"), "{warning}");
        assert!(warning.contains("does not lie fully on the curved face"), "{warning}");
        let (lo, hi, volume) = z_span_and_volume(&mut s, "Probe");
        assert!((lo - 11.0).abs() < 1e-6, "{p0:?} {p1:?}: {lo}");
        assert!((hi - 16.0).abs() < 1e-6, "{p0:?} {p1:?}: {hi}");
        assert!((volume - expected).abs() < 1e-5, "{p0:?} {p1:?}: {volume}");
    }
}

/// Until picked-side sphere sections are supported, the upper pick retains its level
/// start at z=7 with an explicit warning. The 3 by 4 profile swept by 5 has volume 60.
#[test]
fn extrude_from_a_sphere_warns_and_keeps_the_picked_level() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 7, "center": [0,0,0], "body_name": "Target"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-1.5,-2], "p1": [1.5,2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Profile", "from": [0,0,7], "distance": 5, "operation": "new", "body_name": "Probe"}));
    let warning = s.model.results.last().and_then(|r| r.warning.as_deref()).unwrap_or_default();
    assert!(warning.contains("From Object starts on a plane parallel to the sketch") && warning.contains("picked-side"), "{warning}");
    let (lo, hi, volume) = z_span_and_volume(&mut s, "Probe");
    assert!(lo > 6.0 && (lo - 7.0).abs() < 1e-6 && (hi - 12.0).abs() < 1e-6, "{lo} {hi}");
    assert!((volume - 60.0).abs() < 1e-5, "{volume}");
}

/// A sketch touching a sphere can start an extrusion at either crossing of the centre line.
/// The picked pole sets the start, including when that pole is on the sketch plane (#25881).
#[test]
fn extrude_from_a_sphere_touching_the_sketch_starts_on_the_picked_side() {
    for sketch_z in [20.0, -20.0] {
        for pick_z in [sketch_z, -sketch_z] {
            let mut s = Session::default();
            run(&mut s, "solid.sphere", json!({"radius": 20, "center": [0,0,0], "body_name": "Ball"}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": sketch_z, "name": "Disc"}));
            run(&mut s, "sketch.circle.center", json!({"center": [0,0], "radius": 2}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Disc", "from": [0,0,pick_z], "distance": 5, "operation": "new", "body_name": "Post"}));
            let (lo, hi, _) = z_span_and_volume(&mut s, "Post");
            assert!((lo - pick_z).abs() < 1e-6 && (hi - (pick_z + 5.0)).abs() < 1e-6, "sketch {sketch_z}, pick {pick_z}: {lo} to {hi}");
        }
    }
}

/// The legacy level start is z = 18 - 7 = 11 across the rectangle, with
/// volume 3 * 4 * 5 = 60 and a flat far end at z = 16.
#[test]
fn extrude_from_a_cylinder_keeps_its_saved_level_start() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0,0,18], "axis": [1,0,0], "radius": 7, "height": 25, "body_name": "Target"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [3,-2], "p1": [6,2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Profile", "from": [4,0,11], "distance": 5, "operation": "new", "body_name": "Probe"}));
    let feature = s.doc.features.last().unwrap().name.to_string();
    run(&mut s, "timeline.edit", json!({"feature": feature, "set": {"extent": {"from_curved_level": true}}}));
    let (lo, hi, volume) = z_span_and_volume(&mut s, "Probe");
    assert!((lo - 11.0).abs() < 1e-6 && (hi - 16.0).abs() < 1e-6 && (volume - 60.0).abs() < 1e-5, "{lo} {hi} {volume}");
    run(&mut s, "timeline.edit", json!({"feature": feature, "set": {"extent": {"distance": "6"}}}));
    let (lo, hi, volume) = z_span_and_volume(&mut s, "Probe");
    assert!((lo - 11.0).abs() < 1e-6 && (hi - 17.0).abs() < 1e-6 && (volume - 72.0).abs() < 1e-5, "{lo} {hi} {volume}");
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": feature, "command": "solid.extrude", "params": {
            "sketch": "Profile", "from": [5,0,11], "distance": 6, "operation": "new", "body_name": "Probe"
        }}),
    );
    let (lo, hi, volume) = z_span_and_volume(&mut s, "Probe");
    assert!((lo - 11.0).abs() < 1e-6 && (hi - 17.0).abs() < 1e-6 && (volume - 72.0).abs() < 1e-5, "{lo} {hi} {volume}");
}

/// A wedge 40 long and 20 deep whose top slopes from z 30 at x 0 to z 10 at x 40: z = 30 - x / 2.
fn slanted_wedge(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XZ", "name": "Side"}));
    run(s, "sketch.line", json!({"closed": true, "points": [[0, 0], [40, 0], [40, -10], [0, -30]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Side", "distance": 20, "direction": "negative", "body_name": "Wedge"}));
}

/// The least and greatest z of `body`'s bounding box, and its volume.
fn z_span_and_volume(s: &mut Session, body: &str) -> (f64, f64, f64) {
    let m = run(s, "inspect.measure", json!({"bodies": [body]}));
    let b = &m["bodies"][0];
    let f = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    (f(&b["bbox"]["min"][2]), f(&b["bbox"]["max"][2]), f(&b["volume_mm3"]))
}

/// From Object on a slanted flat face starts on the face, so a disc of radius 4 at x 20,
/// extruded 5 mm From the slope, runs from z 22 - 4 / 2 = 18 at x 24 up to 22 + 5 = 27 at x 16.
/// A design saved before keeps its flat start at the slope's level under the disc's centre,
/// z 20 to 25 (#17639). It keeps that start through an edit that keeps its From face, and an
/// edit that picks another face on the same plane, even with no name to match, and an edit that
/// picks a face on another plane, the top of a ramp z = 15 + x / 2 over the wedge, starts on that
/// face: z 25 - 2 = 23 at x 16 up to 25 + 2 + 6 = 33 at x 24 for a 6 mm post.
#[test]
fn extrude_from_a_slanted_face_starts_on_the_face() {
    let mut s = Session::default();
    slanted_wedge(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "RampSide"}));
    run(&mut s, "sketch.line", json!({"closed": true, "points": [[0, 0], [40, 0], [40, -35], [0, -15]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "RampSide", "distance": 20, "direction": "negative", "operation": "new", "body_name": "Ramp"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Disc"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, -10], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Disc", "from": [20, -10, 20], "distance": 5, "operation": "new", "body_name": "Post"}));
    let disc = PI * 16.0 * 5.0;
    let (lo, hi, v) = z_span_and_volume(&mut s, "Post");
    assert!((lo - 18.0).abs() < 1e-6 && (hi - 27.0).abs() < 1e-6 && rel(v, disc) < 1e-6, "{lo} {hi} {v}");
    // Only the side and the two slanted ends: no piece of the prism's flat caps is left.
    let faces = run(&mut s, "model.faces", json!({"body": "Post"}));
    assert_eq!(faces["faces"].as_array().map(Vec::len), Some(3), "{faces}");

    let mut legacy: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    legacy["format"] = json!("solidcraft/57");
    legacy.as_object_mut().unwrap().remove("format_pending");
    // Without the From face's name, as after a paste or in a design named in an older form, the
    // edits below still find the face by where it is.
    let names =
        legacy["features"].as_array_mut().and_then(|f| f.last_mut()).and_then(Value::as_object_mut).and_then(|post| post.remove("face_names"));
    assert!(names.is_some(), "the post had stored face names");
    let dir = std::env::temp_dir().join(format!("solidcraft-17639-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let design = dir.join("post.solidcraft");
    std::fs::write(&design, legacy.to_string()).unwrap();
    let mut old = Session::default();
    run(&mut old, "doc.open", json!({"path": design.to_string_lossy()}));
    let (lo, hi, v) = z_span_and_volume(&mut old, "Post");
    assert!((lo - 20.0).abs() < 1e-6 && (hi - 25.0).abs() < 1e-6 && rel(v, disc) < 1e-6, "{lo} {hi} {v}");
    let post = s.doc.features.last().map(|f| f.name.to_string()).unwrap_or_default();
    let six = PI * 16.0 * 6.0;
    run(&mut old, "timeline.edit", json!({"feature": post, "set": {"extent": {"distance": "6"}}}));
    let (lo, hi, v) = z_span_and_volume(&mut old, "Post");
    assert!((lo - 20.0).abs() < 1e-6 && (hi - 26.0).abs() < 1e-6 && rel(v, six) < 1e-6, "{lo} {hi} {v}");
    run(&mut old, "timeline.edit", json!({"feature": post, "set": {"extent": {"from": [22, -12, 19]}}}));
    let (lo, hi, v) = z_span_and_volume(&mut old, "Post");
    assert!((lo - 20.0).abs() < 1e-6 && (hi - 26.0).abs() < 1e-6 && rel(v, six) < 1e-6, "{lo} {hi} {v}");
    run(&mut old, "timeline.edit", json!({"feature": post, "set": {"extent": {"from": [20, -10, 25]}}}));
    let (lo, hi, v) = z_span_and_volume(&mut old, "Post");
    assert!((lo - 23.0).abs() < 1e-6 && (hi - 33.0).abs() < 1e-6 && rel(v, six) < 1e-6, "{lo} {hi} {v}");
    // The same through a redefine, which builds the extrude again from the command's inputs.
    run(&mut old, "edit.undo", json!({}));
    let redefine = |s: &mut Session, from: [f64; 3]| {
        let params = json!({"sketch": "Disc", "from": from, "distance": 6, "operation": "new"});
        run(s, "timeline.redefine", json!({"feature": post, "command": "solid.extrude", "params": params}));
        z_span_and_volume(s, "Post")
    };
    let (lo, hi, v) = redefine(&mut old, [18.0, -8.0, 21.0]);
    assert!((lo - 20.0).abs() < 1e-6 && (hi - 26.0).abs() < 1e-6 && rel(v, six) < 1e-6, "{lo} {hi} {v}");
    let (lo, hi, v) = redefine(&mut old, [20.0, -10.0, 25.0]);
    assert!((lo - 23.0).abs() < 1e-6 && (hi - 33.0).abs() < 1e-6 && rel(v, six) < 1e-6, "{lo} {hi} {v}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// To Object on a slanted flat face ends a profile that overhangs the face on the face's plane,
/// as on a face square to the extrusion. An 8 mm deep block from z 40 down to the slope over
/// x 30 to 45, past the wedge's end at x 40, holds 8 (10 * 15 + (45^2 - 30^2) / 4) = 3450 mm3
/// (#17639).
#[test]
fn extrude_to_a_slanted_face_ends_an_overhanging_profile_on_its_plane() {
    let mut s = Session::default();
    slanted_wedge(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 40, "name": "Above"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, -14], "p1": [45, -6]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Above", "to": [35, -10, 12.5], "direction": "negative", "operation": "new", "body_name": "Block"}),
    );
    let (lo, hi, v) = z_span_and_volume(&mut s, "Block");
    assert!((lo - 7.5).abs() < 1e-6 && (hi - 40.0).abs() < 1e-6 && rel(v, 3450.0) < 1e-9, "{lo} {hi} {v}");
}

/// A boss joined From the slope of `slanted_wedge` keeps the history of every face it joins:
/// each face of the result is exact, as after an extrude from the sketch plane, and a sketch on
/// the boss's slanted top end follows it when the boss gets longer. The boss lies wholly above
/// the slope, so it adds its own pi 16 5; the nub on its top adds pi 1 2, and lengthening the
/// boss to 8 mm adds pi 16 3 more (#17639).
#[test]
fn a_boss_joined_from_a_slanted_face_keeps_its_faces_history() {
    let mut s = Session::default();
    slanted_wedge(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Disc"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, -10], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Disc", "from": [20, -10, 20], "distance": 5, "operation": "join", "name": "Boss"}));
    let wedge = 40.0 * 20.0 * 20.0;
    assert!(rel(volume(&mut s), wedge + PI * 80.0) < 1e-9, "{}", volume(&mut s));
    let faces = run(&mut s, "model.faces", json!({"body": "Wedge"}));
    let inexact: Vec<&Value> = faces["faces"].as_array().into_iter().flatten().filter(|f| f["exact"] != json!(true)).collect();
    assert!(inexact.is_empty(), "faces without history: {inexact:?}");
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, -10, 25]}, "name": "OnTop"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "OnTop", "distance": 2, "operation": "join", "name": "Nub"}));
    assert!(rel(volume(&mut s), wedge + PI * 82.0) < 1e-9, "{}", volume(&mut s));
    run(&mut s, "timeline.edit", json!({"feature": "Boss", "set": {"extent": {"distance": "8"}}}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), wedge + PI * 130.0) < 1e-9, "{}", volume(&mut s));
}

/// From the slope with the sketch's normal pointing down, away from the slope's (the other
/// side of each cut): a disc on a flipped sketch at z 50, extruded 5 mm From the slope, runs
/// down from the slope, z 22 - 4 / 2 - 5 = 13 up to 18 + 4 = 22. A cut 3 mm deep From the slope
/// into the wedge takes pi 16 3 (#17639).
#[test]
fn extrude_from_a_slanted_face_against_its_normal_and_as_a_cut() {
    let mut s = Session::default();
    slanted_wedge(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 50, "flip": true, "name": "Down"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, -10], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    let down = run(&mut s, "solid.extrude", json!({"sketch": "Down", "from": [20, -10, 20], "distance": 5, "operation": "new", "body_name": "Post"}));
    let (lo, hi, v) = z_span_and_volume(&mut s, "Post");
    assert!((lo - 13.0).abs() < 1e-6 && (hi - 22.0).abs() < 1e-6 && rel(v, PI * 80.0) < 1e-6, "{lo} {hi} {v} {down}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Disc"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, -10], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Disc", "from": [20, -10, 20], "distance": 3, "direction": "negative", "operation": "cut"}));
    assert!(rel(volume(&mut s), 16000.0 - PI * 48.0) < 1e-9, "{}", volume(&mut s));
}

/// From a face within 5 degrees of running along the extrusion the extrude still starts at the
/// face's level under the disc's middle, and says so: the wedge's end leans 1 mm over its 30 mm
/// height, about 1.9 degrees, and the 5 mm post From it at z 15 runs z 15 to 20 (#17639).
#[test]
fn extrude_from_a_face_nearly_along_the_extrusion_starts_at_its_level_and_says_so() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}));
    run(&mut s, "sketch.line", json!({"closed": true, "points": [[0, 0], [40, 0], [39, -30], [0, -30]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Side", "distance": 20, "direction": "negative", "body_name": "Wedge"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Disc"}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, -10], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Disc", "from": [39.5, -10, 15], "distance": 5, "operation": "new", "body_name": "Post"}));
    let (lo, hi, v) = z_span_and_volume(&mut s, "Post");
    assert!((lo - 15.0).abs() < 1e-6 && (hi - 20.0).abs() < 1e-6 && rel(v, PI * 80.0) < 1e-6, "{lo} {hi} {v}");
    let warning = s.model.results.last().and_then(|r| r.warning.clone()).unwrap_or_default();
    assert!(warning.contains("within 5 degrees"), "{warning:?}");
}

/// To the slope with a profile far past the wedge's end, and over other material: the block
/// over x 30 to 70 ends on the slope's plane all the way, z = 30 - x / 2 down to -5, holding
/// 8 (10 * 40 + (70^2 - 30^2) / 4) = 11200 mm3. With a step 35 mm tall over x 40 to 50, the
/// block over x 30 to 55 ends on the step's top where it lies over it, as a profile that stays
/// over the part does, and on the slope's plane past it: 8 (275 + 50 + 181.25) = 4050 mm3
/// (#17639).
#[test]
fn extrude_to_a_slanted_face_reaches_its_plane_and_stops_at_material_first() {
    let block = |side: Value, p1: [f64; 2]| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}));
        run(&mut s, "sketch.line", json!({"closed": true, "points": side}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Side", "distance": 20, "direction": "negative", "body_name": "Wedge"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 40, "name": "Above"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, -14], "p1": p1}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Above", "to": [20, -10, 20], "direction": "negative", "operation": "new", "body_name": "Block"}),
        );
        z_span_and_volume(&mut s, "Block")
    };
    let (lo, hi, v) = block(json!([[0, 0], [40, 0], [40, -10], [0, -30]]), [70.0, -6.0]);
    assert!((lo + 5.0).abs() < 1e-6 && (hi - 40.0).abs() < 1e-6 && rel(v, 11200.0) < 1e-9, "{lo} {hi} {v}");
    let (lo, hi, v) = block(json!([[0, 0], [50, 0], [50, -35], [40, -35], [40, -10], [0, -30]]), [55.0, -6.0]);
    assert!((lo - 2.5).abs() < 1e-6 && (hi - 40.0).abs() < 1e-6 && rel(v, 4050.0) < 1e-9, "{lo} {hi} {v}");
}

/// A cut To a curved face the profile does not lie over ends where it first meets that face's
/// body, so it takes nothing from it, and says why: "removes no material" alone sent the reader
/// to the profile, the direction and the distance, none of which was wrong (#25529). A plate,
/// z 0 to 10, carries a dome of radius 8 about its top's middle. A circle 15 mm from the middle,
/// drawn 30 mm up, lies over the plate and beside the dome: cut To the dome, it stops on the
/// plate's top. The same circle over the dome ends on the dome and has nothing to explain, and
/// with a Distance it cuts a hole 2 mm across through the plate's 10 mm.
#[test]
fn a_cut_to_a_face_beside_its_profile_says_why_it_removes_nothing() {
    let domed = |x: f64, extent: Value| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.sphere", json!({"radius": 8, "center": [0, 0, 10], "operation": "join", "targets": ["Plate"]}));
        let before = volume(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30, "name": "Above"}));
        run(&mut s, "sketch.circle.center", json!({"center": [x, 0], "radius": 1}));
        run(&mut s, "sketch.finish", json!({}));
        let mut params = json!({"sketch": "Above", "direction": "negative", "operation": "cut", "name": "Bore"});
        for (k, v) in extent.as_object().into_iter().flatten() {
            params[k] = v.clone();
        }
        run(&mut s, "solid.extrude", params);
        let removed = before - volume(&mut s);
        (removed, s.model.results.last().and_then(|r| r.warning.clone()).unwrap_or_default())
    };
    let to_dome = json!({"to": [0, 0, 18]});
    let (removed, said) = domed(15.0, to_dome.clone());
    assert!(removed.abs() < 1e-6, "{removed}");
    assert!(said.contains("the To face does not lie over the whole profile, so the cut ends where it first meets `Plate`"), "{said:?}");
    assert!(said.contains("the cut removes no material"), "{said:?}");
    let (removed, said) = domed(0.0, to_dome);
    assert!(removed.abs() < 1e-6 && !said.contains("does not lie over the whole profile"), "{removed} {said:?}");
    let (removed, said) = domed(15.0, json!({"distance": 40}));
    assert!(rel(removed, std::f64::consts::PI * 10.0) < 1e-6 && said.is_empty(), "{removed} {said:?}");
}

/// A 20 mm block, z 0 to 10, with a slot 2 mm wide cut through it whose walls slant across X:
/// x = 4 (y + 11) / 7 and 2 mm further along x, from the block's side at y -10 to y -4, where
/// the slot ends. Its volume is 4000 - 6 * 2 * 10 = 3880 mm3. Ends in an open sketch on the
/// plane x 3, whose x and y run along world Y and Z.
fn slanted_slot_block(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block", "name": "Block"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "SlotSketch"}));
    run(s, "sketch.line", json!({"closed": true, "points": [[0, -11], [2, -11], [6, -4], [4, -4]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "SlotSketch", "distance": 20, "operation": "cut", "name": "Slot"}));
    run(s, "sketch.create", json!({"plane": "YZ", "offset": 3, "name": "Across"}));
}

/// From one slanted wall of a slot To the other runs between the two walls' planes (#18825).
/// The walls lie 2 mm apart along the extrusion everywhere, so the prism over a square 2 mm
/// across, y -5 to -3 and z 4 to 6, holds 8 mm3: a new body over x 4 (6 / 7) to 2 + 4 (8 / 7).
/// As a cut it removes only the half past the slot's end, y -4 to -3, 4 mm3. The same square
/// moved to y -7 to -5 lies wholly in the slot, so its cut removes nothing and says so. From the
/// slanted wall To the block's flat side at x 10, the square at y -3 to -1 starts on the wall's
/// plane, x 4 (8 / 7) at y -3, and holds 2 (2 * 10 - 4 * 18 / 7) = 136 / 7 mm3.
#[test]
fn extrude_from_a_slanted_face_to_another_runs_between_their_planes() {
    let square = |s: &mut Session, y: f64| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [y, 4], "p1": [y + 2.0, 6]}));
        run(s, "sketch.finish", json!({}));
    };
    let walls = json!({"sketch": "Across", "from": [20.0 / 7.0, -6, 5], "to": [2.0 + 20.0 / 7.0, -6, 5]});
    let with = |base: &Value, extra: Value| {
        let mut p = base.clone();
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        p
    };
    let x_span_and_volume = |s: &mut Session, body: &str| {
        let m = run(s, "inspect.measure", json!({"bodies": [body]}));
        let b = &m["bodies"][0];
        let f = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
        (f(&b["bbox"]["min"][0]), f(&b["bbox"]["max"][0]), f(&b["volume_mm3"]))
    };
    let warning = |s: &Session| s.model.results.last().and_then(|r| r.warning.clone()).unwrap_or_default();

    let mut s = Session::default();
    slanted_slot_block(&mut s);
    assert!(rel(volume(&mut s), 3880.0) < 1e-9, "{}", volume(&mut s));
    square(&mut s, -5.0);
    run(&mut s, "solid.extrude", with(&walls, json!({"operation": "new", "body_name": "Fill"})));
    let (lo, hi, v) = x_span_and_volume(&mut s, "Fill");
    assert!((lo - 24.0 / 7.0).abs() < 1e-6 && (hi - (2.0 + 32.0 / 7.0)).abs() < 1e-6 && rel(v, 8.0) < 1e-9, "{lo} {hi} {v}");
    assert!(!warning(&s).contains("From Object starts on a plane"), "{:?}", warning(&s));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.extrude", with(&walls, json!({"operation": "cut", "name": "Notch"})));
    assert!(rel(volume(&mut s), 3876.0) < 1e-9, "{} {:?}", volume(&mut s), warning(&s));
    assert!(!warning(&s).contains("removes no material"), "{:?}", warning(&s));

    let mut s = Session::default();
    slanted_slot_block(&mut s);
    square(&mut s, -7.0);
    run(&mut s, "solid.extrude", with(&walls, json!({"operation": "cut", "name": "InTheSlot"})));
    assert!(rel(volume(&mut s), 3880.0) < 1e-9, "{}", volume(&mut s));
    assert!(warning(&s).contains("the cut removes no material"), "{:?}", warning(&s));

    let mut s = Session::default();
    slanted_slot_block(&mut s);
    square(&mut s, -3.0);
    run(&mut s, "solid.extrude", json!({"sketch": "Across", "from": [20.0 / 7.0, -6, 5], "to": [10, 5, 5], "operation": "new", "body_name": "Fill"}));
    let (lo, hi, v) = x_span_and_volume(&mut s, "Fill");
    assert!((lo - 32.0 / 7.0).abs() < 1e-6 && (hi - 10.0).abs() < 1e-6 && rel(v, 136.0 / 7.0) < 1e-9, "{lo} {hi} {v}");
}

/// What an extrude From a slanted wall of `slanted_slot_block` with To Object does not run
/// between the two planes for (#18825). With a second side it starts at the From pick's level,
/// x 20 / 7, as before, and says why: the square at y -3 to -1 runs from x 20 / 7 - 3 to the
/// block's side at x 10, 4 (10 + 1 / 7) = 284 / 7 mm3. To the plane x 4.6, which crosses the
/// wall's plane over the square at y -5 to -1, it is refused rather than dropping part of the
/// profile. An extrude marked to start at the From face's level (`from_level`, as a design saved
/// with From and To is) starts on the wall once an edit takes To off, as a new one does: x 4 (8 /
/// 7) to 4 (10 / 7) + 3. A pin hole 1 mm across in a 1 m cube is a cut, and says nothing.
#[test]
fn extrude_from_a_slanted_face_with_to_and_a_second_side_crossing_planes_or_to_taken_off() {
    let warning = |s: &Session| s.model.results.last().and_then(|r| r.warning.clone()).unwrap_or_default();
    let x_span_and_volume = |s: &mut Session, body: &str| {
        let m = run(s, "inspect.measure", json!({"bodies": [body]}));
        let b = &m["bodies"][0];
        let f = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
        (f(&b["bbox"]["min"][0]), f(&b["bbox"]["max"][0]), f(&b["volume_mm3"]))
    };
    let wall = json!([20.0 / 7.0, -6, 5]);
    let square = |s: &mut Session, y0: f64, y1: f64| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [y0, 4], "p1": [y1, 6]}));
        run(s, "sketch.finish", json!({}));
    };

    let mut s = Session::default();
    slanted_slot_block(&mut s);
    square(&mut s, -3.0, -1.0);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Across", "from": wall, "to": [10, 5, 5], "distance2": 3, "operation": "new", "body_name": "Fill"}),
    );
    let (lo, hi, v) = x_span_and_volume(&mut s, "Fill");
    assert!((lo - (20.0 / 7.0 - 3.0)).abs() < 1e-6 && (hi - 10.0).abs() < 1e-6 && rel(v, 284.0 / 7.0) < 1e-9, "{lo} {hi} {v}");
    assert!(warning(&s).contains("second side"), "{:?}", warning(&s));

    let mut s = Session::default();
    slanted_slot_block(&mut s);
    square(&mut s, -5.0, -1.0);
    let crossed =
        s.execute("solid.extrude", &json!({"sketch": "Across", "from": wall, "to": [4.6, 30, 30], "operation": "new", "body_name": "Fill"}));
    assert!(crossed.as_ref().is_err_and(|e| e.to_string().contains("cross over the profile")), "{crossed:?}");

    let mut s = Session::default();
    slanted_slot_block(&mut s);
    square(&mut s, -3.0, -1.0);
    run(&mut s, "solid.extrude", json!({"sketch": "Across", "from": wall, "to": [10, 5, 5], "operation": "new", "body_name": "Fill", "name": "FT"}));
    run(&mut s, "timeline.edit", json!({"feature": "FT", "set": {"extent": {"from_level": true}}}));
    let (lo, _, _) = x_span_and_volume(&mut s, "Fill");
    assert!((lo - 20.0 / 7.0).abs() < 1e-6, "{lo}");
    // Kept on the level start, it still says why.
    assert!(warning(&s).contains("because the design was saved before the start followed the slanted face"), "{:?}", warning(&s));
    run(&mut s, "timeline.edit", json!({"feature": "FT", "set": {"extent": {"to": null, "distance": "3"}}}));
    let (lo, hi, v) = x_span_and_volume(&mut s, "Fill");
    assert!((lo - 32.0 / 7.0).abs() < 1e-6 && (hi - (40.0 / 7.0 + 3.0)).abs() < 1e-6 && rel(v, 12.0) < 1e-9, "{lo} {hi} {v}");

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 1000, "width": 1000, "height": 1000, "name": "Big"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 1000, "name": "Pin"}));
    run(&mut s, "sketch.circle.center", json!({"center": [500, 500], "radius": 0.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Pin", "distance": -1, "operation": "cut", "name": "PinHole"}));
    assert!(rel(volume(&mut s), 1e9 - PI * 0.25) < 1e-12, "{}", volume(&mut s));
    assert!(!warning(&s).contains("removes no material"), "{:?}", warning(&s));
}

/// The "removes no material" warning on cuts that remove very little from a large body, and From
/// and To planes that cross over a curved profile by a hair (#18825). A groove 0.2 mm across
/// turned round Z at radius 5 into the top of a 1 m cube removes 2 pi 5 pi 0.01 / 2 = 0.49 mm3.
/// A cut that takes away a wall 0.005 mm thick between two pockets removes 0.005 * 10 * 10 = 0.5
/// mm3, and every face it leaves lies on a plane the pockets had already. Neither warns. A circle
/// of radius 1 at y -4 on the plane x 3, From the slot's slanted wall To the plane x 3.4303,
/// which the wall's plane crosses 0.003 mm above the circle's lowest point, is refused.
#[test]
fn a_cut_that_removes_very_little_says_nothing_and_planes_crossing_a_curved_profile_are_refused() {
    let warning = |s: &Session| s.model.results.last().and_then(|r| r.warning.clone()).unwrap_or_default();
    let big = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [-500, -500, 0], "length": 1000, "width": 1000, "height": 1000, "body_name": "Big", "name": "Big"}));
    };

    let mut s = Session::default();
    big(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center": [5, -1000], "radius": 0.1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Ring", "axis": "Z", "operation": "cut", "name": "Groove"}));
    let removed = 1e9 - volume(&mut s);
    assert!((removed - PI * PI * 0.05).abs() < 1e-3, "{removed}");
    assert!(!warning(&s).contains("removes no material"), "{:?}", warning(&s));

    let mut s = Session::default();
    big(&mut s);
    run(&mut s, "solid.box", json!({"corner": [-500, -500, 990], "length": 10, "width": 10, "height": 10, "operation": "cut", "name": "PocketA"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-489.995, -500, 990], "length": 10, "width": 10, "height": 10, "operation": "cut", "name": "PocketB"}),
    );
    let pockets = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 1000, "name": "Wall"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-491, -500], "p1": [-489, -490]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Wall", "distance": -10, "operation": "cut", "name": "WallGone"}));
    let removed = pockets - volume(&mut s);
    assert!((removed - 0.5).abs() < 1e-3, "{removed}");
    assert!(!warning(&s).contains("removes no material"), "{:?}", warning(&s));

    let mut s = Session::default();
    slanted_slot_block(&mut s);
    run(&mut s, "sketch.circle.center", json!({"center": [-4, 5], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    let p = json!({"sketch": "Across", "from": [20.0 / 7.0, -6, 5], "to": [3.430285714285714, 30, 30], "operation": "new", "body_name": "Fill"});
    let crossed = s.execute("solid.extrude", &p);
    assert!(crossed.as_ref().is_err_and(|e| e.to_string().contains("cross over the profile")), "{crossed:?}");
}

/// The extrude window's start rule (`from_slope_height`, which places its arrow) and the build
/// agree on whether an extrude From the slanted wall of `slanted_slot_block` starts on it, for
/// seven To picks (none, a point, a face square to the extrusion, the other slanted wall, a
/// cylinder's side, the tangent edge between a block's side and a fillet, the fillet) with and
/// without Through All, a taper and a second side (#18825). With To and Through All both set,
/// To decides the end and the warning doesn't blame Through All.
#[test]
fn the_arrow_and_the_build_agree_where_an_extrude_from_a_slanted_face_starts() {
    let wall = [20.0 / 7.0, -6.0, 5.0];
    let tos: Vec<(&str, Option<[f64; 3]>)> = vec![
        ("none", None),
        ("point", Some([30.0, 30.0, 30.0])),
        ("square face", Some([10.0, 5.0, 5.0])),
        ("other wall", Some([2.0 + 20.0 / 7.0, -6.0, 5.0])),
        ("cylinder side", Some([11.0, -2.0, 5.0])),
        ("fillet tangent edge", Some([16.0, 10.0, 7.0])),
        ("fillet face", Some([16.0, 10.0 - 3.0 + 3.0 * std::f64::consts::FRAC_1_SQRT_2, 7.0 + 3.0 * std::f64::consts::FRAC_1_SQRT_2])),
    ];
    let mut report = Vec::new();
    for (to_name, to) in &tos {
        for through_all in [false, true] {
            for taper in [false, true] {
                for two_sided in [false, true] {
                    let mut s = Session::default();
                    slanted_slot_block(&mut s);
                    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, 4], "p1": [-1, 6]}));
                    run(&mut s, "sketch.finish", json!({}));
                    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 12, "base": [14, -2, -1], "body_name": "Cyl"}));
                    run(&mut s, "solid.box", json!({"corner": [12, 0, 0], "length": 8, "width": 10, "height": 10, "body_name": "Edge"}));
                    run(&mut s, "solid.fillet", json!({"edges": [[16, 10, 10]], "radius": 3}));
                    let mut p = json!({"sketch": "Across", "from": wall, "distance": 4, "operation": "new", "body_name": "Fill", "name": "FT"});
                    if let Some(t) = to {
                        p["to"] = json!(t);
                    }
                    if through_all {
                        p["through_all"] = json!(true);
                    }
                    if taper {
                        p["taper"] = json!("5 deg");
                    }
                    if two_sided {
                        p["distance2"] = json!(3);
                    }
                    let built = s.execute("solid.extrude", &p);
                    // The other wall with a level start lies in the empty slot and is refused;
                    // every other row builds, a taper with two sides too (#22419).
                    let refused = *to_name == "other wall" && (two_sided || taper || through_all);
                    assert_eq!(built.is_ok(), !refused, "to {to_name} all {through_all} taper {taper} two {two_sided}: {built:?}");
                    let warn = s.model.results.last().and_then(|r| r.warning.clone()).unwrap_or_default();
                    let level_build = warn.contains("From Object starts on a plane parallel");
                    let st = s.world_state().unwrap();
                    let centre = cad_values::Vec3::new(3.0, -2.0, 5.0);
                    let plane = cad_values::Plane::from_normal(centre, cad_values::Vec3::new(1.0, 0.0, 0.0)).unwrap();
                    let ends = solidcraft_doc::ExtrudeEnds { to: None, through_all, tapered: taper, two_sided };
                    let arrow = solidcraft_doc::from_slope_height(
                        &st,
                        &plane,
                        centre,
                        cad_values::Vec3::new(wall[0], wall[1], wall[2]),
                        to.map(|t| cad_values::Vec3::new(t[0], t[1], t[2])),
                        ends,
                    );
                    let line = format!(
                        "to={to_name:20} all={through_all:5} taper={taper:5} two={two_sided:5} | build ok={:5} level={level_build:5} | arrow level={:5} {}",
                        built.is_ok(),
                        arrow.is_none(),
                        if built.is_ok() && level_build != arrow.is_none() { "MISMATCH" } else { "" }
                    );
                    if to.is_some() && through_all {
                        assert!(!warn.contains("because Through All is set"), "{line}: {warn}");
                    }
                    report.push(line);
                }
            }
        }
    }
    let mismatched: Vec<&String> = report.iter().filter(|l| l.ends_with("MISMATCH")).collect();
    assert!(mismatched.is_empty(), "{}", report.join("\n"));
}

/// Revolve Two Sides, Symmetric and To Object.
#[test]
fn revolve_two_sides_symmetric_and_to_object() {
    let ring = |extra: Value| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[10, 0], [15, 0], [15, 5], [10, 5]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "S", "axis": "y", "angle": "90 deg"});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        run(&mut s, "solid.revolve", p);
        let m = run(&mut s, "inspect.measure", json!({}));
        (m["total"]["volume_mm3"].as_f64().unwrap_or(0.0), m["bodies"][0]["bbox"].clone())
    };
    let full = PI * (225.0 - 100.0) * 5.0;
    let (v, _) = ring(json!({}));
    assert!(rel(v, full / 4.0) < 1e-3);
    let (v, _) = ring(json!({"angle2": "45 deg"}));
    assert!(rel(v, full * 135.0 / 360.0) < 1e-3, "{v}");
    let (v, b) = ring(json!({"direction": "symmetric"}));
    assert!(rel(v, full / 4.0) < 1e-3);
    // Split evenly: the extent either side of the sketch plane (y = 0) is the same.
    assert!((b["max"][1].as_f64().unwrap_or(0.0) + b["min"][1].as_f64().unwrap_or(0.0)).abs() < 1e-3, "{b}");
    // To a point a quarter turn round: the same as 90°.
    let (v90, b90) = ring(json!({}));
    let corner = if b90["max"][1].as_f64().unwrap_or(0.0) > 1.0 { json!([0, 12, 0]) } else { json!([0, -12, 0]) };
    let (v, _) = ring(json!({"to": corner}));
    assert!(rel(v, v90) < 1e-3, "{v} {v90}");
}

/// A ring section on XZ (x from 10 to 15, z from 0 to 5) to turn about Z, a parameter `A` and a
/// construction plane `Wall` through Z at `A` from XZ (#8527). Also whether a revolve turns the
/// section from +X towards +Y, found from a quarter turn.
fn revolve_reference_ring() -> (Session, bool) {
    let section = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(s, "sketch.line", json!({"points": [[10, 0], [15, 0], [15, 5], [10, 5]], "closed": true}));
        run(s, "sketch.finish", json!({}));
    };
    let mut probe = Session::default();
    section(&mut probe);
    run(&mut probe, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": "90 deg"}));
    let m = run(&mut probe, "inspect.measure", json!({}));
    let towards_y = m["bodies"][0]["bbox"]["max"][1].as_f64().unwrap_or(0.0) > 1.0;
    let mut s = Session::default();
    section(&mut s);
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "60 deg"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": "A", "name": "Wall"}));
    (s, towards_y)
}

/// The ring of [`revolve_reference_ring`] turned `degrees`: pi (15² - 10²) 5 degrees / 360.
fn ring_turned(degrees: f64) -> f64 {
    PI * (225.0 - 100.0) * 5.0 * degrees / 360.0
}

/// The turn to a plane through Z at `a` degrees from XZ, its halves at `a` and `a + 180`: the half
/// met first, `a` turning towards +Y, else `180 - a` (to the half at `a + 180`).
fn turn_to_wall(towards_y: bool, a: f64) -> f64 {
    if towards_y { a } else { 180.0 - a }
}

/// Revolve To Object on a construction plane through the axis keeps the plane, so the revolve
/// follows it when a parameter turns it, also after a save and reload (#8527). It stops at the
/// half of the plane it meets first: XZ, whose other half holds the section, stops it half a
/// turn round, either way.
#[test]
fn revolve_to_a_construction_plane_through_its_axis_follows_it() {
    let (mut s, towards_y) = revolve_reference_ring();
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": {"plane": "Wall"}}));
    let want = ring_turned(turn_to_wall(towards_y, 60.0));
    assert!(rel(volume(&mut s), want) < 1e-6, "{} {want}", volume(&mut s));
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut cold = Session::new(doc);
    let want = ring_turned(turn_to_wall(towards_y, 30.0));
    for current in [&mut s, &mut cold] {
        run(current, "parameters.change", json!({"name": "A", "expression": "30 deg"}));
        assert!(rel(volume(current), want) < 1e-6, "{} {want}", volume(current));
    }
    let (mut s, _) = revolve_reference_ring();
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": "XZ"}));
    assert!(rel(volume(&mut s), ring_turned(180.0)) < 1e-6, "{}", volume(&mut s));
}

/// Revolve To Object on a point of another sketch turns to it, as to a construction point there
/// (#29553), with the parameter schema checked: a point at 90° from +X towards +Y, a quarter turn
/// one way or three quarters the other.
#[test]
fn revolve_to_a_sketch_point_turns_to_it() {
    let (mut s, towards_y) = revolve_reference_ring();
    s.param_check = crate::schema::ParamCheck::Strict;
    let mark = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mark"}))["sketch"].as_u64().unwrap();
    let point = run(&mut s, "sketch.point", json!({"point": [0, 12]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": {"sketch": mark, "point": point}}));
    let want = ring_turned(if towards_y { 90.0 } else { 270.0 });
    assert!(rel(volume(&mut s), want) < 1e-6, "{} {want}", volume(&mut s));
}

/// Revolve To Object on a construction point turns to the point, as a picked point does (#8527):
/// a point at 90° from +X towards +Y, a quarter turn one way or three quarters the other. A plane
/// that does not hold the axis ends the solid where the turn meets it, but the ring never meets
/// these: XY, square to the axis under the ring, and one beside it at x = 20.
#[test]
fn revolve_to_a_construction_point_and_a_plane_off_its_axis_is_refused() {
    let (mut s, towards_y) = revolve_reference_ring();
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [0, 12, 3]}, "name": "Stop"}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": {"construct_point": "Stop"}}));
    let want = ring_turned(if towards_y { 90.0 } else { 270.0 });
    assert!(rel(volume(&mut s), want) < 1e-6, "{} {want}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": "20 mm", "name": "Beside"}));
    for plane in ["XY", "Beside"] {
        let e =
            s.execute("solid.revolve", &json!({"sketch": "S", "axis": "Z", "to": {"plane": plane}})).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("the plane is out of reach for the revolved profile"), "{plane}: {e}");
    }
}

/// A revolve to a construction plane follows a rename of the plane, and the stored point on it
/// names no face. A plane moved after the revolve in the timeline is refused, by name (#8527).
#[test]
fn a_revolve_reference_follows_a_rename_and_must_come_first() {
    let (mut s, towards_y) = revolve_reference_ring();
    let id = run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": {"plane": "Wall"}, "name": "Turn"}))["feature"].clone();
    assert!(s.doc.feature(id.as_u64().unwrap()).unwrap().face_names.is_empty());
    run(&mut s, "timeline.rename", json!({"feature": "Wall", "name": "Door"}));
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "30 deg"}));
    let want = ring_turned(turn_to_wall(towards_y, 30.0));
    assert!(rel(volume(&mut s), want) < 1e-6, "{} {want}", volume(&mut s));
    run(&mut s, "timeline.reorder", json!({"feature": "Door", "position": 3, "allow_errors": true}));
    let error = s.model.results.iter().find_map(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("`Door` must come before the feature that uses it"), "{error}");
}

/// An edit that sends back the point stored with a Revolve's To plane keeps the plane, as the
/// Revolve dialog reopens it as that point; another point turns the revolve to it (#8527): a
/// point on the half of the plane at 60° the revolve met, which stays there when `A` turns the
/// plane to 30°.
#[test]
fn a_revolve_edit_that_sends_the_stored_to_point_keeps_the_plane() {
    for other in [false, true] {
        let (mut s, towards_y) = revolve_reference_ring();
        let id = run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": {"plane": "Wall"}}))["feature"].clone();
        let solidcraft_doc::FeatureKind::Revolve { to: Some(stored), .. } = &s.doc.feature(id.as_u64().unwrap()).unwrap().kind else {
            panic!("a revolve to an object")
        };
        let side = if towards_y { 1.0 } else { -1.0 };
        let point = if other { [side * 6.0, side * 6.0 * 3f64.sqrt(), 0.0] } else { [stored.0.x, stored.0.y, stored.0.z] };
        let params = json!({"sketch": "S", "axis": "Z", "to": point});
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.revolve", "params": params}));
        run(&mut s, "parameters.change", json!({"name": "A", "expression": "30 deg"}));
        let want = ring_turned(turn_to_wall(towards_y, if other { 60.0 } else { 30.0 }));
        assert!(rel(volume(&mut s), want) < 1e-6, "{other}: {} {want}", volume(&mut s));
    }
}

/// A revolve's To plane that was deleted since is not brought back by a redefine that sends the
/// stored point: the point stays what the revolve turns to, and the redefine succeeds.
#[test]
fn a_revolve_redefined_with_its_stored_point_after_its_plane_was_deleted_keeps_the_point() {
    let (mut s, _) = revolve_reference_ring();
    let id = run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": {"plane": "Wall"}}))["feature"].as_u64().unwrap();
    let solidcraft_doc::FeatureKind::Revolve { to: Some(at), .. } = s.doc.feature(id).unwrap().kind.clone() else { panic!("a revolve to a plane") };
    run(&mut s, "timeline.delete", json!({"feature": "Wall"}));
    let params = json!({"sketch": "S", "axis": "Z", "to": [at.0.x, at.0.y, at.0.z]});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.revolve", "params": params}));
    let solidcraft_doc::FeatureKind::Revolve { to, to_ref, .. } = &s.doc.feature(id).unwrap().kind else { panic!("a revolve") };
    assert!(to_ref.is_none() && to.is_some_and(|p| p.0.dist(at.0) < 1e-9), "{to:?} {to_ref:?}");
}

/// The Revolve dialog sends the point stored with a To plane back on a redefine (#8527). That
/// point is 1 mm off the axis, here on the side of a Ø2 mm pin round the axis (z from -5 to 5,
/// 10π mm³). A redefine that sends it back keeps the plane, names no face, and builds the ring
/// as before; the turn follows `A` from 60° to 30°.
#[test]
fn a_revolve_redefined_with_its_stored_to_point_on_a_curved_face_keeps_the_plane() {
    let (mut s, towards_y) = revolve_reference_ring();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -5], "radius": 1, "height": 10, "body_name": "Pin"}));
    let pin = PI * 10.0;
    let id = run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": {"plane": "Wall"}, "operation": "new"}))["feature"].clone();
    let want = ring_turned(turn_to_wall(towards_y, 60.0)) + pin;
    assert!(rel(volume(&mut s), want) < 1e-6, "{} {want}", volume(&mut s));
    let solidcraft_doc::FeatureKind::Revolve { to: Some(stored), .. } = &s.doc.feature(id.as_u64().unwrap()).unwrap().kind else {
        panic!("a revolve to an object")
    };
    assert!(((stored.0.x.det_powi(2) + stored.0.y.det_powi(2)).sqrt() - 1.0).abs() < 1e-9, "{stored:?}");
    let params = json!({"sketch": "S", "axis": "Z", "to": [stored.0.x, stored.0.y, stored.0.z], "operation": "new"});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.revolve", "params": params}));
    let r = s.model.result(id.as_u64().unwrap()).and_then(|r| r.error.clone());
    assert!(r.is_none(), "{r:?}");
    let revolve = s.doc.feature(id.as_u64().unwrap()).unwrap();
    assert!(matches!(&revolve.kind, solidcraft_doc::FeatureKind::Revolve { to_ref: Some(_), .. }));
    assert!(revolve.face_names.is_empty(), "{:?}", revolve.face_names);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} {want}", volume(&mut s));
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "30 deg"}));
    let want = ring_turned(turn_to_wall(towards_y, 30.0)) + pin;
    assert!(rel(volume(&mut s), want) < 1e-6, "{} {want}", volume(&mut s));
}

/// A redefine that sends the stored point back keeps the plane even when it also moves the axis
/// through that point (#8527). The revolve turns the ring about Z to XZ, so it stores a point
/// 1 mm off Z on XZ's far half. The redefine moves the axis onto that point: XZ still holds the
/// axis, the ring now lies 11 to 16 mm from it, and the half-turn to XZ's far half gives
/// π (16² - 11²) 5 / 2 mm³. As a plain point the sent point would lie on the axis.
#[test]
fn a_revolve_redefined_about_an_axis_through_its_stored_to_point_keeps_the_plane() {
    let (mut s, _) = revolve_reference_ring();
    let id = run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": {"plane": "XZ"}}))["feature"].clone();
    let solidcraft_doc::FeatureKind::Revolve { to: Some(stored), .. } = &s.doc.feature(id.as_u64().unwrap()).unwrap().kind else {
        panic!("a revolve to an object")
    };
    let at = [stored.0.x, stored.0.y, stored.0.z];
    assert!((at[0] + 1.0).abs() < 1e-9 && at[1].abs() < 1e-9, "{at:?}");
    let params = json!({"sketch": "S", "axis": {"origin": at, "dir": [0, 0, 1]}, "to": at});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.revolve", "params": params}));
    let revolve = s.doc.feature(id.as_u64().unwrap()).unwrap();
    assert!(matches!(&revolve.kind, solidcraft_doc::FeatureKind::Revolve { to_ref: Some(_), .. }));
    let want = PI * (256.0 - 121.0) * 5.0 / 2.0;
    assert!(rel(volume(&mut s), want) < 1e-6, "{} {want}", volume(&mut s));
}

/// A revolve To Object on the construction point of another component turns to where that
/// component puts the point (#8527). The point is stored at (0, 12, 3) in a component moved 12 mm
/// along X, so it stands at (12, 12, 3): 45° from the ring on XZ, or 315° the other way.
#[test]
fn a_revolve_to_the_construction_point_of_another_component_turns_to_where_it_is_placed() {
    let (mut s, towards_y) = revolve_reference_ring();
    let c = run(&mut s, "component.create", json!({"name": "Owner", "grounded": false}));
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [0, 12, 3]}, "name": "Stop"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "translate": [12, 0, 0]}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": {"construct_point": "Stop"}}));
    let want = ring_turned(if towards_y { 45.0 } else { 315.0 });
    assert!(rel(volume(&mut s), want) < 1e-6, "{} {want}", volume(&mut s));
}

/// A revolve's To plane is found again after its component turns (#8527), also when the revolve
/// keeps the plane without a stored point. The ring and its revolve sit in a component; `Wall`
/// is the root's, at 60° from XZ about Z. Turning the component 15° about Z puts `Wall` at 45° in
/// the component's frame, so the turn becomes 45° (or 135° the other way).
#[test]
fn a_revolve_in_a_component_to_a_root_plane_follows_the_component_turning() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": "60 deg", "name": "Wall"}));
    let mut probe = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    for s in [&mut s, &mut probe] {
        run(s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(s, "sketch.line", json!({"points": [[10, 0], [15, 0], [15, 5], [10, 5]], "closed": true}));
        run(s, "sketch.finish", json!({}));
    }
    run(&mut probe, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": "90 deg"}));
    let towards_y = run(&mut probe, "inspect.measure", json!({}))["bodies"][0]["bbox"]["max"][1].as_f64().unwrap_or(0.0) > 1.0;
    let id = run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": {"plane": "Wall"}}))["feature"].clone();
    let solidcraft_doc::FeatureKind::Revolve { to_ref: Some(r), .. } = &s.doc.feature(id.as_u64().unwrap()).unwrap().kind else {
        panic!("a revolve to an object")
    };
    let reference = serde_json::to_value(r).unwrap();
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"to": null, "to_ref": reference}}));
    let revolve = s.doc.feature(id.as_u64().unwrap()).unwrap();
    assert!(matches!(&revolve.kind, solidcraft_doc::FeatureKind::Revolve { to: None, to_ref: Some(_), .. }), "{:?}", revolve.kind);
    run(&mut s, "component.activate", json!({"component": 0}));
    assert!(rel(volume(&mut s), ring_turned(turn_to_wall(towards_y, 60.0))) < 1e-6, "{}", volume(&mut s));
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "axis": [0, 0, 1], "angle": "15 deg"}));
    let want = ring_turned(turn_to_wall(towards_y, 45.0));
    assert!(rel(volume(&mut s), want) < 1e-6, "{} {want}", volume(&mut s));
}

/// A revolve To a plane turns as far with a long axis line of its own sketch as with a short one
/// (#8527), in the legacy convention too, which measures the turn with the axis's vector.
#[test]
fn a_revolve_to_a_plane_turns_alike_about_a_long_and_a_short_axis_line() {
    let turned = |length: f64| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[10, 0], [15, 0], [15, 5], [10, 5]], "closed": true}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, length]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": "45 deg", "name": "Wall"}));
        let p = json!({"sketch": "S", "axis": "l5", "to": {"plane": "Wall"}, "convention": "legacy_axis_start"});
        run(&mut s, "solid.revolve", p);
        volume(&mut s)
    };
    let (short, long) = (turned(1.0), turned(10.0));
    assert!(rel(long, short) < 1e-6, "{long} {short}");
    assert!([45.0, 135.0].iter().any(|d| rel(short, ring_turned(*d)) < 1e-6), "{short}");
}

/// A circle revolved two-sided by 130° and 40° builds, as 40° and 130° does: a 170° sector of
/// a torus, V = 2 π² R r² (170 / 360) by Pappus, for the report's three circles (the centre
/// R from the axis and at a height, radius r: 30, 0, 5; 25, 10, 4; 40, 10, 8). The kernel's
/// check refused it as "Bad Infinite Region": the ray that looks for the infinite region
/// entered and left the torus face 2.5° and 2° off its surface within one leaf of the face's
/// cache, and the line/surface solve gave it the exit as its first hit (#20499).
#[test]
fn revolve_two_sides_130_and_40_builds_like_40_and_130() {
    let sector = |centre: [f64; 2], radius: f64, angle: &str, angle2: &str| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "YZ"}));
        run(&mut s, "sketch.circle.center", json!({"center": centre, "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Sketch1", "axis": "Z", "angle": angle, "exact_regions": true, "angle2": angle2}));
        let m = run(&mut s, "inspect.measure", json!({}));
        m["total"]["volume_mm3"].as_f64().unwrap_or(0.0)
    };
    for (centre, radius) in [([30.0, 0.0], 5.0), ([25.0, 10.0], 4.0), ([40.0, 10.0], 8.0)] {
        let pappus = 2.0 * PI * PI * centre[0] * radius * radius * 170.0 / 360.0;
        for (angle, angle2) in [("130 deg", "40 deg"), ("40 deg", "130 deg")] {
            let v = sector(centre, radius, angle, angle2);
            assert!(rel(v, pappus) < 1e-9, "centre {centre:?} r {radius} {angle} / {angle2}: {v} against {pappus}");
        }
    }
}

/// A through cut along a cubic sketch spline keeps one curved wall, which Shell can offset.
#[test]
fn a_sketch_spline_cut_keeps_one_wall_and_shells_at_two_mm() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[-10,15],[10,17],[30,13],[50,15]], "connect": false}));
    run(&mut s, "sketch.line", json!({"points": [[50,15],[50,40],[-10,40],[-10,15]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "operation": "cut"}));
    let before = volume(&mut s);
    // x(t) = -10 + 60t. The cubic's displacement from y=15 is
    // 6t(1-t)(1-2t), odd about t=1/2: its integral over x=0..40 vanishes.
    assert!(rel(before, 40.0 * 15.0 * 20.0) < 1e-6, "{before}");
    {
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        let body = &state.bodies[0].body;
        assert_eq!(body.face_count(), 6, "one spline wall, three straight walls and two caps");
        assert!(body.is_manifold_solid().unwrap());
    }
    run(&mut s, "solid.shell", json!({"faces": [[20,7,20]], "thickness": 2}));
    let after = volume(&mut s);
    // The spline stays above y=14. The cavity therefore contains the box
    // x=2..38, y=2..12, z=2..20, strictly inside its offset walls.
    assert!(after > 0.0 && after < before - 36.0 * 10.0 * 18.0, "{after} of {before}");
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    assert!(state.bodies[0].body.is_manifold_solid().unwrap());
}

/// Opening the bottom disconnects the blind pocket's liner from the block (#24814).
/// The block is 100² × 50 less its 96² × 48 cavity. The liner has a
/// 20..22 radius wall 30 high and a radius 22 cap 2 thick.
#[test]
fn shell_separates_a_free_standing_pocket_liner() {
    let steps = json!([
        {"command": "solid.box", "params": {"length": 100, "width": 100, "height": 50, "corner": [-50, -50, 0], "operation": "new", "body_name": "Part"}},
        {"command": "solid.cylinder", "params": {"radius": 20, "height": 31, "base": [0, 0, -1], "operation": "cut", "targets": ["Part"]}},
        {"command": "solid.shell", "params": {"faces": [[40, 0, 0]], "thickness": 2, "direction": "inside", "body": "Part"}}
    ]);
    let mut s = Session::default();
    for step in steps.as_array().unwrap() {
        run(&mut s, step["command"].as_str().unwrap(), step["params"].clone());
    }
    let check = |s: &Session| {
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 2);
        assert_eq!(bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Part", "Part (1)"]);
        for b in bodies {
            assert!(b.body.validity().is_empty(), "{} must be closed", b.name);
            assert_eq!(b.body.material_region_count(), 1);
        }
        let volumes: Vec<_> = bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
        let outer = 100.0 * 100.0 * 50.0 - 96.0 * 96.0 * 48.0;
        let liner = PI * ((22.0 * 22.0 - 20.0 * 20.0) * 30.0 + 22.0 * 22.0 * 2.0);
        assert!((volumes[0] - outer).abs() < outer * 1e-9, "{volumes:?}");
        assert!((volumes[1] - liner).abs() < liner * 1e-9, "{volumes:?}");
        assert!((volumes.iter().sum::<f64>() - outer - liner).abs() < (outer + liner) * 1e-9);
    };
    check(&s);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.model.state().bodies.len(), 1);
    s.execute("edit.redo", &json!({})).unwrap();
    check(&s);
    // This pick was authored against the unsplit Part: the cap at z=32 belongs
    // to the liner. Moving it up 1 adds a radius-22 disc of material.
    run(&mut s, "solid.offset_face", json!({"body": "Part (1)", "faces": [[0, 0, 32]], "distance": 1}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let feature = saved["features"].as_array_mut().unwrap().last_mut().unwrap();
    feature["body"] = json!("Part");
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&saved.to_string()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{:?}", reopened.model.results);
    let state = reopened.model.state();
    let liner = solidcraft_kernel::measure(&state.body("Part (1)").unwrap().body).unwrap().volume;
    let want = PI * ((22.0 * 22.0 - 20.0 * 20.0) * 30.0 + 22.0 * 22.0 * 3.0);
    assert!((liner - want).abs() < want * 1e-9, "{liner}, want {want}");
    let outer = solidcraft_kernel::measure(&state.body("Part").unwrap().body).unwrap().volume;
    assert!((outer - (100.0 * 100.0 * 50.0 - 96.0 * 96.0 * 48.0)).abs() < outer * 1e-9);
}

/// Shell Inside, Outside and Both, and a tangent chain of open faces.
#[test]
fn shell_directions_and_tangent_chain() {
    let shell = |extra: Value| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
        let mut p = json!({"faces": [[20, 15, 20]], "thickness": 2});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        run(&mut s, "solid.shell", p);
        let m = run(&mut s, "inspect.measure", json!({}));
        (m["total"]["volume_mm3"].as_f64().unwrap_or(0.0), m["bodies"][0]["bbox"].clone())
    };
    let (v, _) = shell(json!({}));
    assert!(rel(v, 40.0 * 30.0 * 20.0 - 36.0 * 26.0 * 18.0) < 1e-6, "{v}");
    // Outside: the walls grow out; the original box is the cavity.
    let (v, b) = shell(json!({"direction": "outside"}));
    assert!(rel(v, 44.0 * 34.0 * 22.0 - 40.0 * 30.0 * 20.0) < 1e-6, "{v} {b}");
    // Both: 1 mm out, 1 mm in.
    let (v, _) = shell(json!({"direction": "both"}));
    assert!(rel(v, 42.0 * 32.0 * 21.0 - 38.0 * 28.0 * 19.0) < 1e-6, "{v}");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    assert!(s.execute("solid.shell", &json!({"faces": [[20, 15, 20]], "thickness": 2, "direction": "sideways"})).is_err());
}

/// #209: selecting a tangent chain must explain why no shell can remain.
#[test]
fn shell_tangent_chain_that_opens_every_face_explains_how_to_keep_walls() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 60}));
    run(
        &mut s,
        "solid.fillet",
        json!({
            "edges": [[0,0,30], [40,0,30], [40,30,30], [0,30,30],
                      [20,0,60], [20,30,60], [0,15,60], [40,15,60],
                      [20,0,0], [20,30,0], [0,15,0], [40,15,0]],
            "radius": 1.5
        }),
    );
    let before = s.doc.to_json();
    for direction in ["inside", "outside", "both"] {
        let error = s
            .execute(
                "solid.shell",
                &json!({
                    "faces": [[20,0,30]], "thickness": 2, "tangent_chain": true, "direction": direction
                }),
            )
            .unwrap_err()
            .to_string();
        assert!(error.contains("Tangent Chain") && error.contains("every face") && error.contains("turn off"), "{direction}: {error}");
        assert_eq!(s.doc.to_json(), before, "a refused shell must preserve the design");
    }
    run(&mut s, "solid.shell", json!({"faces": [[20,0,30]], "thickness": 2, "tangent_chain": false}));
    // The rounded box (its 37 x 27 x 57 core grown by the 1.5 ball) less the cavity, which the
    // 2 mm walls leave sharp, open through the front: 36 x 56 x 28. To the measure's 2e-7.
    let (a, b, c, r) = (37.0, 27.0, 57.0, 1.5);
    let rounded = a * b * c + 2.0 * r * (a * b + b * c + a * c) + PI * r * r * (a + b + c) + 4.0 / 3.0 * PI * r * r * r;
    let want = rounded - 36.0 * 56.0 * 28.0;
    assert!((volume(&mut s) - want).abs() < 2e-7 * rounded, "{} vs {want}", volume(&mut s));
    assert_eq!(s.model.state().bodies.len(), 1);
}

#[test]
fn shell_explicitly_opening_every_face_explains_how_to_keep_walls() {
    for (command, params, faces) in [
        ("solid.sphere", json!({"radius": 10}), json!([[10, 0, 0]])),
        (
            "solid.box",
            json!({"length": 20, "width": 20, "height": 20}),
            json!([[0, 10, 10], [20, 10, 10], [10, 0, 10], [10, 20, 10], [10, 10, 0], [10, 10, 20]]),
        ),
    ] {
        let mut s = Session::default();
        run(&mut s, command, params);
        let before = s.doc.to_json();
        for tangent_chain in [true, false] {
            for direction in ["inside", "outside", "both"] {
                let error = s
                    .execute("solid.shell", &json!({"faces": faces, "thickness": 1, "tangent_chain": tangent_chain, "direction": direction}))
                    .unwrap_err()
                    .to_string();
                assert!(error.contains("Removing every face leaves no walls") && error.contains("closed hollow body"), "{error}");
                assert!(!error.contains("turn off Tangent Chain"), "{error}");
                assert_eq!(s.doc.to_json(), before, "a refused shell must preserve the design");
            }
        }
        run(&mut s, "solid.shell", json!({"faces": [], "thickness": 1}));
        assert_eq!(s.model.state().bodies.len(), 1, "the suggested closed shell must succeed");
    }
}

#[test]
fn shell_repeated_picks_on_one_face_leave_walls() {
    for tangent_chain in [true, false] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20}));
        run(&mut s, "solid.shell", json!({"faces": vec![[10, 10, 20]; 6], "thickness": 1, "tangent_chain": tangent_chain}));
        assert_eq!(s.model.state().bodies.len(), 1);
    }
}

#[test]
fn shell_invalid_pick_keeps_the_selection_error() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 10}));
    let before = s.doc.to_json();
    let error =
        s.execute("solid.shell", &json!({"faces": [[10, 0, 0], [100, 0, 0]], "thickness": 1, "tangent_chain": false})).unwrap_err().to_string();
    assert!(error.contains("no face"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// #29460: Shell hollows one body. Faces picked on two bodies are refused with both bodies named,
/// in either pick order and every direction, not as "no face at" the pick on the other body.
#[test]
fn shell_faces_picked_on_two_bodies_name_both_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [100, 0, 0], "operation": "new"}));
    let before = s.doc.to_json();
    for direction in ["inside", "outside", "both"] {
        for faces in [json!([[20, 15, 20], [120, 15, 20]]), json!([[120, 15, 20], [20, 15, 20]])] {
            let error = s.execute("solid.shell", &json!({"faces": faces, "thickness": 3, "direction": direction})).unwrap_err().to_string();
            assert!(error.contains("more than one body (Body1 and Body2)") && error.contains("one body at a time"), "{direction} {faces}: {error}");
            assert!(!error.contains("no face at"), "{direction} {faces}: {error}");
            assert_eq!(s.doc.to_json(), before, "a refused shell must preserve the design");
        }
    }
    // Every face of Body1 and a face of Body2, with Tangent Chain on: Body1's chain alone covers
    // every face of Body1, and the refusal still names both bodies in either order, rather than
    // asking to turn Tangent Chain off.
    let body1_faces = [[0, 15, 10], [40, 15, 10], [20, 0, 10], [20, 30, 10], [20, 15, 0], [20, 15, 20]];
    for body2_first in [false, true] {
        let mut faces = body1_faces.to_vec();
        if body2_first {
            faces.insert(0, [120, 15, 20]);
        } else {
            faces.push([120, 15, 20]);
        }
        let error = s.execute("solid.shell", &json!({"faces": faces, "thickness": 3, "tangent_chain": true})).unwrap_err().to_string();
        assert!(error.contains("more than one body (Body1 and Body2)") && !error.contains("Tangent Chain"), "{faces:?}: {error}");
        assert_eq!(s.doc.to_json(), before, "a refused shell must preserve the design");
    }
    // A pick on no body at all keeps the selection error.
    let error = s.execute("solid.shell", &json!({"faces": [[20, 15, 20], [300, 15, 20]], "thickness": 3})).unwrap_err().to_string();
    assert!(error.contains("no face at"), "{error}");
    // Each body still shells on its own: 40 x 30 x 20 less a 34 x 24 x 17 cavity open at the top.
    run(&mut s, "solid.shell", json!({"faces": [[20, 15, 20]], "thickness": 3}));
    run(&mut s, "solid.shell", json!({"faces": [[120, 15, 20]], "thickness": 3}));
    let want = 2.0 * (40.0 * 30.0 * 20.0 - 34.0 * 24.0 * 17.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
}

/// #25895: shelling a slot-to-circle loft must not fail with a cusp or collapsed control
/// polygon on the bottom edge of the offset loft faces.
#[test]
fn shell_loft_slot_to_circle_builds_across_thicknesses() {
    let make_loft = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bottom"}));
        run(&mut s, "sketch.slot.center_to_center", json!({"p0": [-20, 0], "p1": [20, 0], "width": 20}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "TopPlane"}));
        run(&mut s, "sketch.create", json!({"plane": "TopPlane", "name": "Top"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 8}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Bottom"}, {"sketch": "Top"}]}));
        s
    };

    // Independently integrated (Gauss-Legendre divergence theorem over exact NURBS surfaces
    // and their analytical inward offset S - t n) shell volumes for bottom cap removed.
    let expected: [(f64, f64); 3] = [(2.0, 4182.252655), (1.0, 2226.593454), (0.5, 1148.229002)];
    let mut bottom_2mm = 0.0;
    for (thickness, want) in expected {
        let mut s = make_loft();
        run(&mut s, "solid.shell", json!({"faces": [[0, 0, 0]], "thickness": thickness}));
        assert_eq!(s.model.state().bodies.len(), 1, "t={thickness}");
        let m = run(&mut s, "inspect.measure", json!({}));
        let body = &m["bodies"][0];
        assert_eq!(body["closed"], json!(true), "t={thickness}: {m}");
        let v = body["volume_mm3"].as_f64().unwrap();
        assert!(rel(v, want) < 1e-5, "t={thickness}: got {v}, want {want}");
        if (thickness - 2.0).abs() < 1e-9 {
            bottom_2mm = v;
        }
    }

    // Both end caps removed at 2 mm and 1 mm: removing the top 2 mm disk (~241 mm³) leaves a
    // closed open-ended duct strictly smaller than the bottom-only shell.
    for thickness in [2.0, 1.0] {
        let mut s = make_loft();
        run(&mut s, "solid.shell", json!({"faces": [[0, 0, 0], [0, 0, 20]], "thickness": thickness}));
        assert_eq!(s.model.state().bodies.len(), 1, "both caps t={thickness}");
        let m = run(&mut s, "inspect.measure", json!({}));
        let body = &m["bodies"][0];
        assert_eq!(body["closed"], json!(true), "both caps t={thickness}: {m}");
        let v = body["volume_mm3"].as_f64().unwrap();
        assert!(v > 0.0 && v < bottom_2mm, "both caps t={thickness}: v={v}");
    }
}

/// Hole To Object (a face it meets, or a point) and holes at every point of a sketch.
#[test]
fn hole_to_object_and_at_sketch_points() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    // A pocket from below: its ceiling is at z = 10.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pocket"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Pocket", "distance": 10, "operation": "cut"}));
    let v0 = volume(&mut s);
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 4, "to": [25, 15, 10]}));
    assert!(rel(v0 - volume(&mut s), PI * 4.0 * 10.0) < 1e-3, "{}", v0 - volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.hole", json!({"position": [5, 5, 20], "diameter": 4, "to": [5, 5, 12]}));
    assert!(rel(v0 - volume(&mut s), PI * 4.0 * 8.0) < 1e-3, "{}", v0 - volume(&mut s));
    // Every point of a sketch: three points (the rectangle's corners are not hole points).
    let mut t = Session::default();
    run(&mut t, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    run(&mut t, "sketch.create", json!({"plane": {"face": [20, 15, 10]}, "name": "Spots"}));
    for x in [10, 20, 30] {
        run(&mut t, "sketch.point", json!({"point": [x, 15]}));
    }
    run(&mut t, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [6, 6]}));
    run(&mut t, "sketch.finish", json!({}));
    let w0 = volume(&mut t);
    let r = run(&mut t, "solid.hole", json!({"sketch": "Spots", "diameter": 3}));
    assert!(rel(w0 - volume(&mut t), 3.0 * PI * 2.25 * 10.0) < 1e-3, "{r} {}", w0 - volume(&mut t));
}

/// Hole To the cut face of a split: both halves keep that face under one name, on one plane, so
/// the hole ends there, from one position or at each point of a sketch (#31138). A 3 mm hole from
/// x = 27 to the cut face at x = 10 removes pi 2.25 17 mm³ each. It was refused, saying the face
/// "no longer exists as it was picked", though it was picked a moment before.
#[test]
fn hole_to_the_cut_face_of_a_split_ends_on_it() {
    let split = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 27, "width": 35, "height": 11, "operation": "new"}));
        run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
        s
    };
    let one = PI * 2.25 * 17.0;
    let mut s = split();
    let v0 = volume(&mut s);
    run(&mut s, "solid.hole", json!({"position": [27, 17.5, 5.5], "direction": [-1, 0, 0], "diameter": 3, "to": [10, 17.5, 5.5]}));
    assert!(rel(v0 - volume(&mut s), one) < 1e-3, "{} {one}", v0 - volume(&mut s));
    // Two sketch points on the end face x = 27: the To face is the hole's first face slot.
    let mut t = split();
    run(&mut t, "sketch.create", json!({"plane": "YZ", "name": "Spots", "offset": 27}));
    for y in [10, 25] {
        run(&mut t, "sketch.point", json!({"point": [y, 5]}));
    }
    run(&mut t, "sketch.finish", json!({}));
    let w0 = volume(&mut t);
    run(&mut t, "solid.hole", json!({"sketch": "Spots", "diameter": 3, "to": [10, 17.5, 5.5]}));
    assert!(rel(w0 - volume(&mut t), 2.0 * one) < 1e-3, "{} {}", w0 - volume(&mut t), 2.0 * one);
}

/// A hole To a slanted cut face shared by two halves ends where its axis meets that face, not
/// level with the picked point: the cut x + z = 15 meets the axis z = 3 at x = 12, 15 mm in from
/// x = 27, though the pick [10, 17.5, 5] is 17 mm in. A tunnel across the starting half (x 18 to
/// 22, z 1 to 5) is the first thing its axis meets there, so only the other half shows where the
/// axis meets the face; with the halves in either order the hole removes what a 15 mm hole does.
#[test]
fn hole_to_a_slanted_cut_face_ends_where_its_axis_meets_it() {
    for normal in [[1, 0, 1], [-1, 0, -1]] {
        let removed = |hole: Value| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 27, "width": 35, "height": 11, "operation": "new"}));
            run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [15, 0, 0], "normal": normal}}));
            run(&mut s, "solid.box", json!({"corner": [18, 0, 1], "length": 4, "width": 35, "height": 4, "operation": "cut"}));
            let v0 = volume(&mut s);
            run(&mut s, "solid.hole", hole);
            v0 - volume(&mut s)
        };
        let to = removed(json!({"position": [27, 17.5, 3], "direction": [-1, 0, 0], "diameter": 3, "to": [10, 17.5, 5]}));
        let deep = removed(json!({"position": [27, 17.5, 3], "direction": [-1, 0, 0], "diameter": 3, "depth": 15}));
        assert!(rel(to, deep) < 1e-6, "normal {normal:?}: To removes {to}, a 15 mm hole {deep}");
    }
}

/// A Single hole at one sketch point To a round face that two bodies hold under one name: a
/// Combine that keeps its round tool leaves the bar's hollow and the tool's side both named after
/// the tool's face (#25379). The hole takes the face its axis enters, as it did before #31265,
/// and ends where the axis meets it: 27 mm into the bar, removing pi 2.25 27 mm³. The lookup the
/// To face of a split takes finds only flat faces, and refused this one.
#[test]
fn a_sketch_point_hole_to_a_round_face_a_kept_tool_shares_ends_on_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Bar"}));
    run(&mut s, "solid.cylinder", json!({"base": [30, 5, -5], "radius": 3, "height": 20, "operation": "new", "body_name": "Clip"}));
    run(&mut s, "solid.combine", json!({"target": "Bar", "tools": ["Clip"], "operation": "cut", "keep_tools": true}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Spot"}));
    run(&mut s, "sketch.point", json!({"point": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    let v0 = volume(&mut s);
    run(&mut s, "solid.hole", json!({"sketch": "Spot", "points": ["p1"], "single": true, "diameter": 3, "to": [27, 5, 5]}));
    let want = PI * 2.25 * 27.0;
    assert!(rel(v0 - volume(&mut s), want) < 1e-3, "{} {want}", v0 - volume(&mut s));
}

/// A 40 x 30 x 20 box and `D` = 12 mm: a construction plane `Floor` at z = 20 - D, inside it.
fn hole_reference_box() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "12 mm"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "20 mm - D", "name": "Floor"}));
    s
}

/// Hole To Object on a construction plane keeps the plane, so the hole follows it when a
/// parameter moves it, also after a save and reload, and at each point of a sketch (#8527). A
/// 4 mm hole from the top face to z = 20 - D removes 4 pi D mm³.
#[test]
fn hole_to_a_construction_plane_follows_it() {
    let mut s = hole_reference_box();
    let v0 = volume(&mut s);
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 4, "to": {"plane": "Floor"}}));
    assert!(rel(v0 - volume(&mut s), PI * 4.0 * 12.0) < 1e-6, "{}", v0 - volume(&mut s));
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut cold = Session::new(doc);
    for current in [&mut s, &mut cold] {
        run(current, "parameters.change", json!({"name": "D", "expression": "6 mm"}));
        assert!(rel(v0 - volume(current), PI * 4.0 * 6.0) < 1e-6, "{}", v0 - volume(current));
    }
    // Two sketch points on the top face, each drilled down to the plane.
    let mut t = hole_reference_box();
    run(&mut t, "sketch.create", json!({"plane": {"face": [20, 15, 20]}, "name": "Spots"}));
    for x in [10, 30] {
        run(&mut t, "sketch.point", json!({"point": [x, 15]}));
    }
    run(&mut t, "sketch.finish", json!({}));
    let w0 = volume(&mut t);
    run(&mut t, "solid.hole", json!({"sketch": "Spots", "diameter": 4, "to": "Floor"}));
    assert!(rel(w0 - volume(&mut t), 2.0 * PI * 4.0 * 12.0) < 1e-6, "{}", w0 - volume(&mut t));
}

/// Hole To Object on a construction point beside the hole ends level with it, along the hole's
/// axis (#8527): from z = 20 to z = 13, 4 pi 7 mm³.
#[test]
fn hole_to_a_construction_point_ends_level_with_it() {
    let mut s = hole_reference_box();
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [30, 20, 13]}, "name": "Stop"}));
    let v0 = volume(&mut s);
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 4, "to": {"construct_point": "Stop"}}));
    assert!(rel(v0 - volume(&mut s), PI * 4.0 * 7.0) < 1e-6, "{}", v0 - volume(&mut s));
}

/// A To point near a face but not on it (within the 5% of the body a click would take for that
/// face) ends the hole level with the point, not on the face: typed coordinates, a construction
/// point and a sketch point 2 mm above the floor of a 20 mm box all give 18 mm, 4 pi 18 mm³.
#[test]
fn hole_to_a_point_near_a_face_ends_level_with_it_not_on_the_face() {
    let mut s = hole_reference_box();
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [30, 20, 2]}, "name": "Stop"}));
    let side = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}))["sketch"].as_u64().unwrap();
    let point = run(&mut s, "sketch.point", json!({"point": [20, -2]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let v0 = volume(&mut s);
    for to in [json!([20, 15, 2]), json!({"construct_point": "Stop"}), json!({"sketch": side, "point": point})] {
        run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 4, "to": to}));
        assert!(rel(v0 - volume(&mut s), PI * 4.0 * 18.0) < 1e-6, "{to}: {}", (v0 - volume(&mut s)) / (4.0 * PI));
        run(&mut s, "edit.undo", json!({}));
    }
    // A flat face on a small part, where the display tolerance is under the curved faces' band.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
    let v0 = volume(&mut s);
    run(&mut s, "solid.hole", json!({"position": [5, 5, 10], "diameter": 2, "to": [5, 5, 0.02]}));
    assert!(rel(v0 - volume(&mut s), PI * 9.98) < 1e-6, "{}", (v0 - volume(&mut s)) / PI);
}

/// A To point on a slanted floor under a roof: each hole ends where its axis meets the floor,
/// though it meets the roof's underside first. A 60 x 40 x 40 block with a tunnel along Y whose
/// floor rises 0.2 mm per mm from z = 5 and whose roof is 10 mm thick. A flat 4 mm drill from the
/// top that ends on the floor at its axis removes the roof, 4 pi 10 mm³, and the sliver of the
/// uphill half of the floor, 0.2 x (2/3) x 2³ mm³. Ending level with the To point instead, z = 10,
/// would cut 3 mm into the floor at x = 45 and stop 3 mm short of it at x = 15.
#[test]
fn hole_to_a_slanted_floor_under_a_roof_ends_on_the_floor_at_each_axis() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "End"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, -40], [0, -40], [0, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[5, -5], [55, -15], [55, -30], [5, -30], [5, -5]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "End", "distance": 40, "operation": "new"}));
    let v0 = volume(&mut s);
    assert!(rel(v0, 56000.0) < 1e-9, "{v0}");
    let y = s.model.state().bodies[0].body.exact_bounds().unwrap().center().y;
    for x in [15, 45] {
        run(&mut s, "solid.hole", json!({"position": [x, y, 40], "diameter": 4, "to": [30, y, 10]}));
        let removed = v0 - volume(&mut s);
        assert!(rel(removed, PI * 4.0 * 10.0 + 16.0 / 15.0) < 1e-6, "x = {x}: {removed}");
        run(&mut s, "edit.undo", json!({}));
    }
}

/// Hole To Object on a point of another sketch ends level with it where its part puts it, and
/// follows the part (#29553). A 4 mm hole from the box's top at z = 20 removes 4 pi mm³ per mm.
/// The point is 14 mm up in a part moved down 6: z = 8, 12 mm deep; the part moved down 4 more:
/// z = 4, 16 mm deep. In a second part moved up 5 with its own box (z 5 to 25), a hole to a point
/// 14 mm up in that part ends at z = 19, 6 mm deep, whatever the first part does.
#[test]
fn hole_to_a_point_of_a_parts_sketch_ends_where_the_part_puts_it() {
    let mut s = hole_reference_box();
    run(&mut s, "component.create", json!({"name": "Marker"}));
    let marker = s.doc.occurrence_of(s.doc.find_component("Marker").unwrap()).unwrap().id;
    let side = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}))["sketch"].as_u64().unwrap();
    let point = run(&mut s, "sketch.point", json!({"point": [50, -14]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": marker, "translate": [0, 0, -6], "move_grounded": true}));
    let v0 = volume(&mut s);
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 4, "to": {"sketch": side, "point": point}}));
    assert!(rel(v0 - volume(&mut s), PI * 4.0 * 12.0) < 1e-6, "{}", (v0 - volume(&mut s)) / (4.0 * PI));
    run(&mut s, "occurrence.move", json!({"occurrence": marker, "translate": [0, 0, -4], "move_grounded": true}));
    assert!(rel(v0 - volume(&mut s), PI * 4.0 * 16.0) < 1e-6, "{}", (v0 - volume(&mut s)) / (4.0 * PI));
    run(&mut s, "component.create", json!({"name": "Holder", "parent": 0}));
    let holder = s.doc.occurrence_of(s.doc.find_component("Holder").unwrap()).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": holder, "translate": [100, 0, 5], "move_grounded": true}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Held"}));
    let own = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "OwnSide"}))["sketch"].as_u64().unwrap();
    let own_point = run(&mut s, "sketch.point", json!({"point": [50, -14]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let held = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Held"]}))["total"]["volume_mm3"].as_f64().unwrap();
    let w0 = held(&mut s);
    // The middle of Held's top, in the world: (100 + 20, 15, 5 + 20).
    run(&mut s, "solid.hole", json!({"position": [120, 15, 25], "diameter": 4, "to": {"sketch": own, "point": own_point}}));
    assert!(rel(w0 - held(&mut s), PI * 4.0 * 6.0) < 1e-6, "{}", (w0 - held(&mut s)) / (4.0 * PI));
    run(&mut s, "occurrence.move", json!({"occurrence": marker, "translate": [0, 0, 3], "move_grounded": true}));
    assert!(rel(w0 - held(&mut s), PI * 4.0 * 6.0) < 1e-6, "{}", (w0 - held(&mut s)) / (4.0 * PI));
}

/// A hole at the points of a sketch in a moved part, made with the root active, starts in that
/// part's frame, and so does a To Object point of a sketch in the same part (#29553): the part's
/// 40 x 30 x 20 box moved up 100, a point on its top and a point 10 mm up in the part give a
/// 10 mm hole, 4 pi 10 mm³. Read in the root's frame, the point would be 90 mm behind the start.
/// The same for a hole placed by its position on the box's top.
#[test]
fn hole_at_a_parts_sketch_points_to_a_point_of_that_part_starts_in_its_frame() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    let part = s.doc.occurrence_of(s.doc.find_component("Part").unwrap()).unwrap().id;
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Alpha"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}, "name": "Spots"}));
    run(&mut s, "sketch.point", json!({"point": [20, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    let mark = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Mark"}))["sketch"].as_u64().unwrap();
    let point = run(&mut s, "sketch.point", json!({"point": [50, -10]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": [0, 0, 100], "move_grounded": true}));
    let alpha = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Alpha"]}))["total"]["volume_mm3"].as_f64().unwrap();
    let v0 = alpha(&mut s);
    run(&mut s, "solid.hole", json!({"sketch": "Spots", "diameter": 4, "to": {"sketch": mark, "point": point}}));
    assert!(rel(v0 - alpha(&mut s), PI * 4.0 * 10.0) < 1e-6, "{}", (v0 - alpha(&mut s)) / (4.0 * PI));
    // A hole placed on the box's top where it is shown (the pick kept in the box's frame) to the
    // same point: 10 mm deep too.
    let v1 = alpha(&mut s);
    run(&mut s, "solid.hole", json!({"position": [10, 10, 120], "diameter": 4, "to": {"sketch": mark, "point": point}}));
    assert!(rel(v1 - alpha(&mut s), PI * 4.0 * 10.0) < 1e-6, "{}", (v1 - alpha(&mut s)) / (4.0 * PI));
}

/// A hole placed on a body with an offset of its own (as an inserted design places its bodies in a
/// part) starts in that body's frame, offset included, and so is a To Object sketch point read
/// there (#29553): the part's 40 x 30 x 20 box offset up 100 shows its top at z = 120; a point of a root sketch at
/// z = 110 gives a 10 mm hole, 4 pi 10 mm³. Read without the offset, the point would be 90 mm
/// behind the start.
#[test]
fn hole_on_an_offset_body_to_a_sketch_point_reads_it_in_the_bodys_frame() {
    let mut s = Session::default();
    // As an inserted design places a body: in a part, with an offset of its own.
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Alpha"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let mut up = solidcraft_doc::IDENTITY;
    up[3][2] = 100.0;
    std::sync::Arc::make_mut(&mut s.doc).body_offsets.insert("Alpha".into(), up);
    s.model.evaluate(&s.doc);
    // On XZ the sketch's y runs down the world's Z.
    let mark = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Mark"}))["sketch"].as_u64().unwrap();
    let point = run(&mut s, "sketch.point", json!({"point": [50, -110]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let alpha = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Alpha"]}))["total"]["volume_mm3"].as_f64().unwrap();
    let v0 = alpha(&mut s);
    run(&mut s, "solid.hole", json!({"position": [10, 10, 120], "diameter": 4, "to": {"sketch": mark, "point": point}}));
    assert!(rel(v0 - alpha(&mut s), PI * 4.0 * 10.0) < 1e-6, "{}", (v0 - alpha(&mut s)) / (4.0 * PI));
}

/// A hole picked on one of two parts whose boxes are alike in their own frames reads its To
/// sketch point in the frame of the part picked (#29553): Alpha's part is moved up 100 and
/// Beta's up 200; a hole on Beta's top (z = 220) to a root sketch point at z = 210 is 10 mm deep,
/// 4 pi 10 mm³ out of Beta, and Alpha is not cut. In Alpha's frame the point would be 90 mm
/// behind the start.
#[test]
fn hole_on_one_of_two_alike_parts_reads_its_to_point_in_the_part_picked() {
    let mut s = Session::default();
    let part = |s: &mut Session, name: &str, body: &str, up: f64| {
        run(s, "component.create", json!({"name": name}));
        let occ = s.doc.occurrence_of(s.doc.find_component(name).unwrap()).unwrap().id;
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": body}));
        run(s, "component.activate", json!({"component": 0}));
        run(s, "occurrence.move", json!({"occurrence": occ, "translate": [0, 0, up], "move_grounded": true}));
    };
    part(&mut s, "A", "Alpha", 100.0);
    part(&mut s, "B", "Beta", 200.0);
    let mark = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Mark"}))["sketch"].as_u64().unwrap();
    let point = run(&mut s, "sketch.point", json!({"point": [50, -210]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let vol = |s: &mut Session, b: &str| run(s, "inspect.measure", json!({"bodies": [b]}))["total"]["volume_mm3"].as_f64().unwrap();
    let (a0, b0) = (vol(&mut s, "Alpha"), vol(&mut s, "Beta"));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 220], "diameter": 4, "to": {"sketch": mark, "point": point}}));
    assert!(rel(b0 - vol(&mut s, "Beta"), PI * 4.0 * 10.0) < 1e-6, "{}", (b0 - vol(&mut s, "Beta")) / (4.0 * PI));
    assert!((a0 - vol(&mut s, "Alpha")).abs() < 1e-9);
}

/// Hole To Object on a plane at a slant ends where the hole's axis meets it, as on a slanted face
/// (#8527): the plane z = 10 + (x - 20) / 2 meets the axis x = 20 at z = 10, 4 pi 10 mm³. A
/// plane the hole runs along gives no end.
#[test]
fn hole_to_a_slanted_plane_ends_where_its_axis_meets_it_and_one_along_it_is_refused() {
    let mut s = hole_reference_box();
    let slope = json!({"a": {"point": [20, 0, 10]}, "b": {"point": [40, 0, 20]}, "c": {"point": [20, 30, 10]}, "name": "Slope"});
    run(&mut s, "construct.plane.three_points", slope);
    let v0 = volume(&mut s);
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 4, "to": {"plane": "Slope"}}));
    assert!(rel(v0 - volume(&mut s), PI * 4.0 * 10.0) < 1e-6, "{}", v0 - volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let e = s
        .execute("solid.hole", &json!({"position": [20, 15, 20], "diameter": 4, "to": {"plane": "YZ"}}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("gives no end"), "{e}");
}

/// A hole to a construction plane follows a rename of the plane, and the stored point on it names
/// no face. A plane moved after the hole in the timeline is refused, by name (#8527).
#[test]
fn a_hole_reference_follows_a_rename_and_must_come_first() {
    let mut s = hole_reference_box();
    let v0 = volume(&mut s);
    let id = run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 4, "to": {"plane": "Floor"}, "name": "H"}))["feature"].clone();
    // Only the position names a face: the plane's origin, at x = y = 0, lies on the box's edge.
    assert_eq!(s.doc.feature(id.as_u64().unwrap()).unwrap().face_names.len(), 1);
    run(&mut s, "timeline.rename", json!({"feature": "Floor", "name": "Bottom"}));
    run(&mut s, "parameters.change", json!({"name": "D", "expression": "6 mm"}));
    assert!(rel(v0 - volume(&mut s), PI * 4.0 * 6.0) < 1e-6, "{}", v0 - volume(&mut s));
    run(&mut s, "timeline.reorder", json!({"feature": "Bottom", "position": 2, "allow_errors": true}));
    let error = s.model.results.iter().find_map(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("`Bottom` must come before the feature that uses it"), "{error}");
}

/// Copies of a hole to a construction plane drill to the plane too, and follow it (#8527): a row
/// of three 4 mm holes to z = 20 - D removes 3 x 4 pi D mm³.
#[test]
fn a_patterned_hole_to_a_construction_plane_follows_it() {
    let mut s = hole_reference_box();
    let v0 = volume(&mut s);
    run(&mut s, "solid.hole", json!({"position": [10, 15, 20], "diameter": 4, "to": {"plane": "Floor"}, "name": "H"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10, "name": "Row"}));
    assert!(rel(v0 - volume(&mut s), 3.0 * PI * 4.0 * 12.0) < 1e-6, "{}", v0 - volume(&mut s));
    run(&mut s, "parameters.change", json!({"name": "D", "expression": "6 mm"}));
    assert!(rel(v0 - volume(&mut s), 3.0 * PI * 4.0 * 6.0) < 1e-6, "{}", v0 - volume(&mut s));
}

/// An edit that sends back the point stored with a Hole's To plane keeps the plane, as the Hole
/// dialog reopens it as that point; another point ends the hole there (#8527).
#[test]
fn a_hole_edit_that_sends_the_stored_to_point_keeps_the_plane() {
    for (to, depth) in [(None, 6.0), (Some([20.0, 15.0, 10.0]), 10.0)] {
        let mut s = hole_reference_box();
        let v0 = volume(&mut s);
        let id = run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 4, "to": {"plane": "Floor"}}))["feature"].clone();
        let solidcraft_doc::FeatureKind::Hole { to: Some(stored), .. } = &s.doc.feature(id.as_u64().unwrap()).unwrap().kind else {
            panic!("a hole to an object")
        };
        let point = to.unwrap_or([stored.0.x, stored.0.y, stored.0.z]);
        let params = json!({"position": [20, 15, 20], "diameter": 4, "to": point});
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.hole", "params": params}));
        run(&mut s, "parameters.change", json!({"name": "D", "expression": "6 mm"}));
        assert!(rel(v0 - volume(&mut s), PI * 4.0 * depth) < 1e-6, "{to:?}: {}", v0 - volume(&mut s));
    }
}

/// A Hole redefined with the point stored with its To plane keeps drilling to the plane, also when
/// that point (the plane's origin) lies behind the hole (#8527). The plane z = 25 - x meets a
/// downward hole at x = 20 at z = 5, 15 mm below the top: a 4 mm hole removes 4 pi 15 mm³, and
/// one redefined to 6 mm removes 9 pi 15 mm³.
#[test]
fn a_hole_redefined_with_a_stored_to_point_behind_it_keeps_the_plane() {
    let mut s = hole_reference_box();
    let v0 = volume(&mut s);
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"point": [0, 0, 25]}, "b": {"point": [10, 0, 15]}, "c": {"point": [0, 10, 25]}, "name": "Ramp"}),
    );
    let id = run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 4, "to": {"plane": "Ramp"}}))["feature"].clone();
    assert!(rel(v0 - volume(&mut s), PI * 4.0 * 15.0) < 1e-6, "{}", v0 - volume(&mut s));
    let solidcraft_doc::FeatureKind::Hole { to: Some(stored), .. } = &s.doc.feature(id.as_u64().unwrap()).unwrap().kind else {
        panic!("a hole to an object")
    };
    assert!(stored.0.z > 20.0, "the stored point lies behind the hole: {stored:?}");
    let params = json!({"position": [20, 15, 20], "diameter": 6, "to": [stored.0.x, stored.0.y, stored.0.z]});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.hole", "params": params}));
    assert!(rel(v0 - volume(&mut s), PI * 9.0 * 15.0) < 1e-6, "{}", v0 - volume(&mut s));
    let f = s.doc.feature(id.as_u64().unwrap()).unwrap();
    assert!(matches!(&f.kind, solidcraft_doc::FeatureKind::Hole { to_ref: Some(_), .. }), "{:?}", f.kind);
    assert_eq!(f.face_names.len(), 1, "only the position names a face: {:?}", f.face_names);
}

/// The same in a component placed 10 mm up, for a hole placed 2 mm above the top face (kept in
/// its component's frame): the Hole dialog shows it where the component puts it, so it sends the
/// stored point 10 mm up too. The redefine
/// still knows it as the stored point and keeps drilling to the plane (#8527).
#[test]
fn a_hole_in_a_placed_component_redefined_with_its_stored_to_point_keeps_the_plane() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"point": [0, 0, 25]}, "b": {"point": [10, 0, 15]}, "c": {"point": [0, 10, 25]}, "name": "Ramp"}),
    );
    let v0 = volume(&mut s);
    let hole = json!({"position": [20, 15, 22], "direction": [0, 0, -1], "diameter": 4, "to": {"plane": "Ramp"}});
    let id = run(&mut s, "solid.hole", hole)["feature"].clone();
    assert!(rel(v0 - volume(&mut s), PI * 4.0 * 15.0) < 1e-6, "{}", v0 - volume(&mut s));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Part:1", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 0, 10]}));
    let f = s.doc.feature(id.as_u64().unwrap()).unwrap();
    let solidcraft_doc::FeatureKind::Hole { to: Some(stored), position_in_component: true, .. } = &f.kind else {
        panic!("a hole kept in its component's frame, to an object: {:?}", f.kind)
    };
    assert!(stored.0.z > 20.0, "the stored point lies behind the hole: {stored:?}");
    let shown = [stored.0.x, stored.0.y, stored.0.z + 10.0];
    let params = json!({"position": [20, 15, 32], "direction": [0, 0, -1], "diameter": 6, "to": shown});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.hole", "params": params}));
    assert!(rel(v0 - volume(&mut s), PI * 9.0 * 15.0) < 1e-6, "{}", v0 - volume(&mut s));
    let f = s.doc.feature(id.as_u64().unwrap()).unwrap();
    assert!(matches!(&f.kind, solidcraft_doc::FeatureKind::Hole { to_ref: Some(_), .. }), "{:?}", f.kind);
}

/// A `timeline.edit` that replaces a Hole's To plane with a point on a face makes that point a
/// face pick again: it takes the face's name, as a hole made to that point does (#8527).
#[test]
fn a_hole_edit_that_replaces_its_to_plane_with_a_point_names_its_face() {
    let mut s = hole_reference_box();
    let id = run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 4, "to": {"plane": "Floor"}, "name": "H"}))["feature"].clone();
    run(&mut s, "timeline.edit", json!({"feature": "H", "set": {"to": [20, 15, 0]}}));
    let f = s.doc.feature(id.as_u64().unwrap()).unwrap();
    assert!(matches!(&f.kind, solidcraft_doc::FeatureKind::Hole { to_ref: None, .. }), "{:?}", f.kind);
    let made = run(&mut s, "solid.hole", json!({"position": [30, 15, 20], "diameter": 4, "to": [30, 15, 0]}))["feature"].clone();
    let plain = s.doc.feature(made.as_u64().unwrap()).unwrap().face_names.len();
    assert_eq!(plain, 2);
    assert_eq!(s.doc.feature(id.as_u64().unwrap()).unwrap().face_names.len(), plain, "{:?}", s.doc.feature(id.as_u64().unwrap()).unwrap().face_names);
}

/// #8087: deleting one sketch point of a Hole drilled at several points drops only that point's
/// hole, and the Hole's warning names it; the feature keeps the point's id, so undo brings the hole
/// back. With every point gone the Hole fails, naming them.
#[test]
fn a_deleted_sketch_point_drops_only_its_own_hole() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 20, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [15, 10], "id": "a"}));
    run(&mut s, "sketch.point", json!({"point": [45, 10], "id": "b"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["a", "b"], "diameter": 8, "name": "Holes"}));
    let bore = PI * 16.0 * 10.0;
    assert!(rel(volume(&mut s), 12000.0 - 2.0 * bore) < 1e-4, "{}", volume(&mut s));
    let delete = |s: &mut Session, points: Value| {
        run(s, "sketch.edit", json!({"sketch": "Pts"}));
        run(s, "sketch.delete", json!({ "entities": points }));
        run(s, "sketch.finish", json!({}));
    };
    let holes = |s: &Session| s.model.results.iter().find(|r| r.name == "Holes").cloned().unwrap();

    delete(&mut s, json!(["b"]));
    assert!(rel(volume(&mut s), 12000.0 - bore) < 1e-4, "one Ø8 hole is left: {}", volume(&mut s));
    let h = holes(&s);
    assert_eq!(h.error, None);
    assert_eq!(h.warning.as_deref(), Some("sketch point(s) `b` no longer in the sketch: not drilled there (edit the Hole to drop them)"));
    assert!(
        s.model.state().bodies.iter().all(|b| b.body.classify_point(cad_values::Vec3::new(15.0, 10.0, 5.0)).expect("classify the point at `a`")
            == solidcraft_kernel::PointClass::Outside),
        "the hole at `a` is drilled"
    );
    assert!(
        s.model.state().bodies.iter().any(|b| b.body.classify_point(cad_values::Vec3::new(45.0, 10.0, 5.0)).expect("classify the point at `b`")
            == solidcraft_kernel::PointClass::Inside),
        "`b`'s spot is solid"
    );
    let f = s.doc.find_feature("Holes").unwrap();
    assert!(matches!(&f.kind, solidcraft_doc::FeatureKind::Hole { points: Some(sp), .. } if sp.ids == ["a", "b"]), "{:?}", f.kind);

    // Undo puts `b` back, and its hole with it.
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), 12000.0 - 2.0 * bore) < 1e-4, "{}", volume(&mut s));
    assert_eq!(holes(&s).warning, None);

    delete(&mut s, json!(["a", "b"]));
    let h = holes(&s);
    assert_eq!(h.error.as_deref(), Some("unknown sketch point(s) `a`, `b` (none of the hole's points is left in its sketch)"));
    assert!(rel(volume(&mut s), 12000.0) < 1e-9, "{}", volume(&mut s));
}

/// #24862: a coincident constraint merges two sketch points into one, and the merged-away point's
/// id (`c1.center`) still names the merged point through its curve, as the sketch commands read
/// it. A Hole at that id is drilled there, whether the Hole names it after the merge or the merge
/// comes later in the sketch, and both ids of the point drill one hole. A Ø3 through hole at
/// (10, 0) in a Ø60 disc 5 thick: π·30²·5 − π·1.5²·5. The disc keeps four faces: top, bottom, rim
/// and bore. A Single hole 3 deep there, from the disc's bottom face: π·30²·5 − π·1.5²·3, five
/// faces with the hole's floor.
#[test]
fn a_hole_at_a_merged_sketch_point_is_drilled_under_the_points_old_id() {
    let want = PI * 900.0 * 5.0 - PI * 2.25 * 5.0;
    let plate = |s: &mut Session| {
        run(s, "sketch.create", json!({"name": "Plate", "plane": "XY"}));
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 30}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Plate", "profiles": [{"point": [0, 0]}], "distance": 5, "name": "Extrude1"}));
        run(s, "sketch.create", json!({"name": "Holes", "plane": "XY"}));
        run(s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "construction": true, "connect": false}));
        run(s, "sketch.circle.center", json!({"center": [10, 0], "radius": 2, "construction": true, "connect": false}));
    };
    let merge = |s: &mut Session| {
        let r = run(s, "sketch.constraint.coincident", json!({"a": "c1.center", "b": "l1.end"}));
        assert_eq!(r["point"], "l1.end", "the two points are one, under the line's end's id: {r}");
    };
    let hole = json!({"sketch": "Holes", "points": ["c1.center"], "diameter": 3, "type": "simple", "name": "Hole1"});
    let drilled = |s: &mut Session, ids: &[&str]| {
        let h = s.model.results.iter().find(|r| r.name == "Hole1").cloned().unwrap();
        assert_eq!((h.error, h.warning), (None, None));
        assert!(rel(volume(s), want) < 1e-9, "{} vs {want}", volume(s));
        let st = s.model.state();
        let [body] = st.bodies.as_slice() else { panic!("one body, got {}", st.bodies.len()) };
        assert_eq!(body.body.face_count(), 4);
        let at = |x: f64| body.body.classify_point([x, 0.0, 2.5].into()).expect("classify a point in the disc");
        assert_eq!(at(10.0), solidcraft_kernel::PointClass::Outside, "the hole is at the merged point");
        assert_eq!(at(0.0), solidcraft_kernel::PointClass::Inside, "and nowhere else");
        let f = s.doc.find_feature("Hole1").unwrap();
        assert!(matches!(&f.kind, solidcraft_doc::FeatureKind::Hole { points: Some(sp), .. } if sp.ids == ids), "{:?}", f.kind);
    };

    // The issue's script: merged, dimensioned through `c1.center`, then the Hole at `c1.center`.
    let mut s = Session::default();
    plate(&mut s);
    merge(&mut s);
    run(&mut s, "sketch.dimension", json!({"entities": ["c1.center", "l1.start"], "value": "10", "if_redundant": "driven", "type": "distance"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", hole.clone());
    drilled(&mut s, &["c1.center"]);
    // Both ids of the merged point: one hole, not two at one place.
    run(&mut s, "edit.undo", json!({}));
    let mut both = hole.clone();
    both["points"] = json!(["c1.center", "l1.end"]);
    run(&mut s, "solid.hole", both);
    drilled(&mut s, &["c1.center", "l1.end"]);
    // A Single hole at `c1.center`, 3 deep from the disc's bottom face (z = 0) up.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Holes", "points": ["c1.center"], "single": true, "diameter": 3, "depth": 3, "name": "Single"}));
    let single = PI * 900.0 * 5.0 - PI * 2.25 * 3.0;
    assert!(rel(volume(&mut s), single) < 1e-9, "{} vs {single}", volume(&mut s));
    let st = s.model.state();
    let [body] = st.bodies.as_slice() else { panic!("one body, got {}", st.bodies.len()) };
    assert_eq!(body.body.face_count(), 5);
    let at = |z: f64| body.body.classify_point([10.0, 0.0, z].into()).expect("classify a point in the disc");
    assert_eq!((at(1.5), at(4.0)), (solidcraft_kernel::PointClass::Outside, solidcraft_kernel::PointClass::Inside));

    // The Hole first, at the circle's own centre point; the merge comes later, in the sketch.
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", hole);
    drilled(&mut s, &["c1.center"]);
    run(&mut s, "sketch.edit", json!({"sketch": "Holes"}));
    merge(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    drilled(&mut s, &["c1.center"]);
}

/// #24862: a Hole at `c1.center` and `l1.end`, two points, and a chamfer on the bore at `l1.end`.
/// The sketch later merges `c1.center` into `l1.end`, so the Hole drills one hole there. Before
/// #24862 that hole was the one at `l1.end` (the id the sketch keeps for the point), and its faces
/// were named after it; they still are, so the chamfer still finds its edge, and no face is named
/// after `c1.center`.
#[test]
fn a_hole_whose_two_points_merge_keeps_the_face_names_of_the_surviving_point() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "Plate", "plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 30}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "profiles": [{"point": [0, 0]}], "distance": 5, "name": "Extrude1"}));
    run(&mut s, "sketch.create", json!({"name": "Holes", "plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "construction": true, "connect": false}));
    run(&mut s, "sketch.circle.center", json!({"center": [-10, 0], "radius": 2, "construction": true, "connect": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Holes", "points": ["c1.center", "l1.end"], "diameter": 3, "type": "simple", "name": "Hole1"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[11.5, 0, 5]], "distance": 0.5, "name": "Bevel"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Holes"}));
    let r = run(&mut s, "sketch.constraint.coincident", json!({"a": "c1.center", "b": "l1.end"}));
    assert_eq!(r["point"], "l1.end", "{r}");
    run(&mut s, "sketch.finish", json!({}));
    let bevel = s.model.results.iter().find(|r| r.name == "Bevel").cloned().unwrap();
    assert_eq!((bevel.error, bevel.warning), (None, None), "the chamfer still finds the bore's edge");
    let faces = run(&mut s, "model.faces", json!({"body": "Body1"}));
    let names: Vec<&str> = faces["faces"].as_array().unwrap().iter().filter_map(|f| f["name"].as_str()).collect();
    assert!(names.iter().any(|n| n.contains(":point:l1.end:")), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("c1.center")), "{names:?}");
}

/// Refs #1865: a quarter annulus shares both cylindrical walls with a tube.
/// The union keeps 20 mm of the full annulus and 10 mm of the quarter:
/// V = π (20² − 15²) (20 + 10/4), with no faceted approximation.
#[test]
fn combine_tube_and_overlapping_quarter_sector() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "T"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 15}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "T", "profiles": [{"point": [17.5, 0]}], "distance": 20, "body_name": "Tube"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[15, 0], [20, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [20, 0], "end": [0, 20]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 15]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [15, 0], "end": [0, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "S", "profiles": [{"point": [12.374, 12.374]}], "distance": 20, "operation": "new_body", "body_name": "Sector"}),
    );
    run(&mut s, "solid.combine", json!({"target": "Tube", "tools": ["Sector"], "operation": "join"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    assert_eq!(m["bodies"][0]["closed"], json!(true), "{m}");
    let want = PI * (20.0 * 20.0 - 15.0 * 15.0) * (20.0 + 10.0 / 4.0);
    let volume = m["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(volume, want) < 1e-9, "{volume} vs {want}");
}

/// Combine keeps its tools on request and can put its result in a new component.
#[test]
fn combine_keep_tools_and_new_component() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B"}));
    let r = run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "cut", "keep_tools": true, "new_component": true}));
    let comp = r["component"].as_u64().unwrap_or(0);
    assert!(comp > 0, "{r}");
    let st = s.model.state();
    assert!(st.body("B").is_some(), "the tool is kept");
    let a = st.body("A").unwrap();
    assert_eq!(s.doc.body_component("A", a.feature), comp);
    assert!(rel(solidcraft_kernel::measure(&a.body).unwrap().volume, 4000.0) < 1e-9);
}

/// A Combine cut with an offset grows the tool before it cuts (#3774): a 10 mm cube inside a
/// 40 × 40 × 20 block, offset `gap`, cuts the cube (10 + 2 gap)³ out of the block's 32000 mm³ and
/// leaves the tool as it is. The offset follows its parameter.
#[test]
fn combine_cut_offset_leaves_a_clearance() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "0.5 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"corner": [15, 15, 5], "length": 10, "width": 10, "height": 10, "body_name": "Pin"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Pin"], "operation": "cut", "keep_tools": true, "offset": "gap"}));
    let vol = |s: &Session, name: &str| solidcraft_kernel::measure(&s.model.state().body(name).unwrap().body).unwrap().volume;
    assert!(rel(vol(&s, "Block"), 32000.0 - 11.0f64.det_powi(3)) < 1e-9, "{}", vol(&s, "Block"));
    assert!(rel(vol(&s, "Pin"), 1000.0) < 1e-9, "the tool is not grown: {}", vol(&s, "Pin"));
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "1 mm"}));
    assert!(rel(vol(&s, "Block"), 32000.0 - 12.0f64.det_powi(3)) < 1e-9, "{}", vol(&s, "Block"));
    // Shrunk 1 mm, for a press fit: the cube 8³.
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "-1 mm"}));
    assert!(rel(vol(&s, "Block"), 32000.0 - 8.0f64.det_powi(3)) < 1e-9, "{}", vol(&s, "Block"));
}

/// With `offset_edges: round` the grown cube's edges and corners are rounded with the offset
/// as their radius: every point within d of the cube (Steiner's formula for a box of side a),
/// a³ + 6 a² d + 3 π a d² + (4/3) π d³, comes out of the block.
#[test]
fn combine_cut_offset_round_edges() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"corner": [15, 15, 5], "length": 10, "width": 10, "height": 10, "body_name": "Pin"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Pin"], "operation": "cut", "offset": 1, "offset_edges": "round"}));
    let st = s.model.state();
    assert!(st.body("Pin").is_none(), "the cut uses the tool up");
    let (a, d) = (10.0f64, 1.0f64);
    let grown = a.det_powi(3) + 6.0 * a * a * d + 3.0 * PI * a * d * d + 4.0 / 3.0 * PI * d.det_powi(3);
    let v = solidcraft_kernel::measure(&st.body("Block").unwrap().body).unwrap().volume;
    assert!(rel(v, 32000.0 - grown) < 1e-9, "{v} vs {}", 32000.0 - grown);
    let saved = serde_json::to_value(&s.doc.features.last().unwrap().kind).unwrap();
    assert_eq!(saved["offset_edges"], "round", "{saved}");
}

/// Regression for #34848: when `solid.combine` cuts with a clearance offset whose grown tool body
/// fails the kernel validity check, the cut must refuse with a message naming the offset and the
/// tool body rather than leaving the target unchanged with "the cut removes no material; check
/// that the tool bodies overlap".
#[test]
fn combine_cut_offset_round_invalid_tool_is_refused_naming_offset() {
    let build = || {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"diameter": 64, "height": 70, "base": [0, 0, 36], "name": "Ring", "body_name": "Band"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"diameter": 55, "height": 110, "base": [0, 0, 34], "operation": "cut", "targets": ["Band"], "name": "Bore"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-40, -7.5, 31], "length": 20, "width": 15, "height": 120, "operation": "intersect", "targets": ["Band"], "name": "Trim"}),
        );
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "ArmSketch"}));
        run(
            &mut s,
            "sketch.line",
            json!({"points": [[-28.6264, -36.3648], [1.6885, -30.6], [24, -30.6], [24, -26.6], [1.3115, -26.6], [-29.3736, -32.4352]], "closed": true}),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 15, "direction": "symmetric", "operation": "join", "name": "Arm"}));
        run(&mut s, "solid.box", json!({"corner": [-45, -20, 20], "length": 40, "width": 40, "height": 30, "name": "Target", "body_name": "Target"}));
        s
    };

    // Control: without an offset, Band overlaps Target and cuts ~2416 mm^3 cleanly.
    let mut without_offset = build();
    run(
        &mut without_offset,
        "solid.combine",
        json!({"target": "Target", "tools": ["Band"], "operation": "cut", "keep_tools": true, "name": "Direct cut"}),
    );
    let direct_vol = solidcraft_kernel::measure(&without_offset.model.state().body("Target").unwrap().body).unwrap().volume;
    assert!(direct_vol < 46_000.0, "Band must overlap Target without offset, got volume {direct_vol}");

    // With a 0.5 mm round offset: either a valid grown tool cuts material from Target, or the
    // invalid grown tool is refused naming the offset and `Band` (never silently leaving Target
    // at 48000 mm^3 with "the cut removes no material").
    let mut s = build();
    let res = s.execute(
        "solid.combine",
        &json!({"target": "Target", "tools": ["Band"], "operation": "cut", "keep_tools": true, "offset": "0.5", "offset_edges": "round", "name": "Clearance cut"}),
    );
    match res {
        Ok(val) => {
            let vol = solidcraft_kernel::measure(&s.model.state().body("Target").unwrap().body).unwrap().volume;
            assert!(
                vol < direct_vol,
                "if the 0.5 mm round offset cut succeeds it must remove more material than the un-offset cut ({direct_vol:.2}), got {vol:.2} (reply={val})"
            );
        }
        Err(err) => {
            let msg = err.to_string();
            assert!(msg.contains("offset") && msg.contains("Band"), "refusal must name the offset and tool body `Band`, got: {msg}");
            assert!(!msg.contains("removes no material"), "must not blame tool overlap when the grown offset failed: {msg}");
        }
    }
}

/// A 100 × 60 × 10 plate with a 4 mm pilot hole at (`hx`, 20), and a 10 mm pin 30 tall standing far
/// off at (200, 200). The pin is kept, so a Combine cut with a placement shows where its copy went.
fn plate_and_far_pin() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "hx", "expression": "30 mm"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 2, "height": 12, "base": ["hx", 20, -1], "operation": "cut", "targets": ["Plate"], "name": "Pilot"}),
    );
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "base": [200, 200, 0], "body_name": "Pin"}));
    s
}

/// The placement of a Combine cut against the pilot hole's wall and the plate's top face (#23542).
fn pin_into_pilot() -> Value {
    json!([
        {"type": "concentric", "target": {"circle": [32, 20, 5]}, "tool": {"circle": [205, 200, 15]}},
        {"type": "flush", "target": {"face": [80, 50, 10]}, "tool": {"face": [200, 200, 30]}}
    ])
}

/// A Combine's placement moves its tool against the target by assembly constraints (#23542): the
/// pin, standing 200 mm off, is made concentric with the pilot hole and flush with the plate's top,
/// so it cuts its 10 mm hole through the plate there, π·5²·10 out of 60000 mm³ in all. The pin
/// itself stays where it stands, and the cut follows the pilot hole when `hx` moves it.
#[test]
fn combine_placement_puts_the_tool_against_the_target() {
    use cad_values::Vec3;
    use solidcraft_kernel::PointClass;
    let mut s = plate_and_far_pin();
    let p = json!({"target": "Plate", "tools": ["Pin"], "operation": "cut", "keep_tools": true, "placement": pin_into_pilot()});
    let reply = run(&mut s, "solid.combine", p);
    // Concentric and flush leave the pin free only to turn about its axis.
    assert_eq!(reply["dof"], 1, "{reply}");
    let vol = |s: &Session, name: &str| solidcraft_kernel::measure(&s.model.state().body(name).unwrap().body).unwrap().volume;
    let class = |s: &Session, at: Vec3| s.model.state().body("Plate").unwrap().body.classify_point(at).unwrap();
    let want = 60000.0 - PI * 25.0 * 10.0;
    assert!(rel(vol(&s, "Plate"), want) < 1e-6, "{} vs {want}", vol(&s, "Plate"));
    assert!(rel(vol(&s, "Pin"), PI * 25.0 * 30.0) < 1e-9, "the pin is not cut or moved");
    let pin = solidcraft_kernel::measure(&s.model.state().body("Pin").unwrap().body).unwrap();
    assert!((pin.centroid - Vec3::new(200.0, 200.0, 15.0)).len() < 1e-6, "the pin stays where it stands: {:?}", pin.centroid);
    // The 10 mm hole is round the pilot: 4.5 mm off its axis is cut, 5.5 mm is not.
    assert_eq!(class(&s, Vec3::new(34.5, 20.0, 5.0)), PointClass::Outside);
    assert_eq!(class(&s, Vec3::new(35.5, 20.0, 5.0)), PointClass::Inside);
    // The cut follows the pilot hole.
    run(&mut s, "parameters.change", json!({"name": "hx", "expression": "60 mm"}));
    assert!(rel(vol(&s, "Plate"), want) < 1e-6, "{} vs {want}", vol(&s, "Plate"));
    assert_eq!(class(&s, Vec3::new(64.5, 20.0, 5.0)), PointClass::Outside);
    assert_eq!(class(&s, Vec3::new(34.5, 20.0, 5.0)), PointClass::Inside, "the old place is solid again");
    // Saved with the feature, and older keys alone read as before.
    let saved = serde_json::to_value(&s.doc.features.last().unwrap().kind).unwrap();
    assert_eq!(saved["placement"].as_array().map(Vec::len), Some(2), "{saved}");
    assert_eq!(saved["placement"][1]["type"], "flush", "{saved}");
}

/// A placement places one tool; rules that disagree are refused, naming the one that can't be met;
/// a rule whose references don't fit it is refused as `assembly.constraint.create` refuses it.
#[test]
fn combine_placement_refusals() {
    let mut s = plate_and_far_pin();
    run(&mut s, "solid.box", json!({"corner": [300, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Other"}));
    let refused = |s: &mut Session, p: Value| s.execute("solid.combine", &p).expect_err(&p.to_string()).to_string();
    let e = refused(&mut s, json!({"target": "Plate", "tools": ["Pin", "Other"], "operation": "cut", "placement": pin_into_pilot()}));
    assert!(e.contains("places one tool"), "{e}");
    // The pin's top flush with the plate's top and with its bottom: 10 mm apart.
    let mut both = pin_into_pilot();
    if let Some(a) = both.as_array_mut() {
        a.push(json!({"type": "flush", "target": {"face": [80, 50, 0]}, "tool": {"face": [200, 200, 30]}}));
    }
    let e = refused(&mut s, json!({"target": "Plate", "tools": ["Pin"], "operation": "cut", "placement": both}));
    assert!(e.contains("disagree") && e.contains("flush 3"), "{e}");
    let e = refused(
        &mut s,
        json!({"target": "Plate", "tools": ["Pin"], "placement": [{"type": "insert", "target": {"face": [80, 50, 10]}, "tool": {"face": [200, 200, 30]}}]}),
    );
    assert!(e.contains("placement 1") && e.contains("insert needs"), "{e}");
    let e = refused(&mut s, json!({"target": "Plate", "tools": ["Pin"], "placement": []}));
    assert!(e.contains("placement"), "{e}");
    // A saved reference on an occurrence the design doesn't have.
    let ghost = json!({"occurrence": 99, "snap": {"type": "face_center", "pick": [80, 50, 10]}});
    let e = refused(&mut s, json!({"target": "Plate", "tools": ["Pin"], "placement": [{"type": "mate", "target": ghost, "tool": ghost}]}));
    assert!(e.contains("not in the design"), "{e}");
}

/// A placement sent back as the feature saved it (a Redefine) is taken as it is, its facing
/// included, and the plate comes out the same (#23542).
#[test]
fn combine_placement_round_trips_as_saved() {
    let mut s = plate_and_far_pin();
    let p = json!({"target": "Plate", "tools": ["Pin"], "operation": "cut", "keep_tools": true, "placement": pin_into_pilot()});
    run(&mut s, "solid.combine", p);
    let vol = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap().volume;
    let before = vol(&s);
    let saved = serde_json::to_value(&s.doc.features.last().unwrap().kind).unwrap();
    run(&mut s, "edit.undo", json!({}));
    let again = json!({"target": "Plate", "tools": ["Pin"], "operation": "cut", "keep_tools": true, "placement": saved["placement"]});
    run(&mut s, "solid.combine", again);
    assert!(rel(vol(&s), before) < 1e-9, "{} vs {before}", vol(&s));
    let now = serde_json::to_value(&s.doc.features.last().unwrap().kind).unwrap();
    assert_eq!(now["placement"], saved["placement"]);
}

/// A placement reference on a face must be on the body it is given for: the target's on the
/// target, the tool's on the tool. One picked on a third body is refused, naming it, rather than
/// placing the tool against that body (#23542).
#[test]
fn combine_placement_refuses_a_reference_on_another_body() {
    let mut s = plate_and_far_pin();
    run(&mut s, "solid.box", json!({"corner": [300, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Other"}));
    let refused = |s: &mut Session, placement: Value| {
        let p = json!({"target": "Plate", "tools": ["Pin"], "operation": "cut", "placement": placement});
        s.execute("solid.combine", &p).expect_err(&p.to_string()).to_string()
    };
    let e = refused(&mut s, json!([{"type": "flush", "target": {"face": [302, 2, 5]}, "tool": {"face": [200, 200, 30]}}]));
    assert!(e.contains("`target` is on the body `Other`") && e.contains("`Plate`"), "{e}");
    // The tool's reference on the target.
    let e = refused(&mut s, json!([{"type": "flush", "target": {"face": [80, 50, 10]}, "tool": {"face": [80, 50, 0]}}]));
    assert!(e.contains("`tool` is on the body `Plate`") && e.contains("`Pin`"), "{e}");
    // Saved references are checked the same way (a Redefine sends them back).
    let p = json!({"target": "Plate", "tools": ["Pin"], "operation": "cut", "keep_tools": true, "placement": pin_into_pilot()});
    run(&mut s, "solid.combine", p);
    let saved = serde_json::to_value(&s.doc.features.last().unwrap().kind).unwrap()["placement"].clone();
    run(&mut s, "edit.undo", json!({}));
    let mut swapped = saved.clone();
    swapped[1]["target"] = saved[1]["tool"].clone();
    swapped[1]["tool"] = saved[1]["target"].clone();
    let e = refused(&mut s, swapped);
    assert!(e.contains("placement 2") && e.contains("is on the body"), "{e}");
}

/// A placement's numbers are read as the Combine's other lengths are: a bare gap in an inch
/// design is inches, saved as "1 in"; an angle stays in degrees (#23542).
#[test]
fn combine_placement_numbers_take_the_design_unit() {
    let mut s = plate_and_far_pin();
    run(&mut s, "document.units", json!({"units": "in"}));
    let mut placement = pin_into_pilot();
    placement[1]["offset"] = json!(1);
    placement[1]["angle"] = json!(15);
    let p = json!({"target": "Plate", "tools": ["Pin"], "operation": "join", "keep_tools": true, "placement": placement});
    run(&mut s, "solid.combine", p);
    let saved = serde_json::to_value(&s.doc.features.last().unwrap().kind).unwrap();
    assert_eq!(saved["placement"][1]["offset"], "1 in", "{saved}");
    assert_eq!(saved["placement"][1]["angle"], "15 deg", "{saved}");
    let gap = solidcraft_doc::Document::eval_as_features(&s.doc.evaluation_values(), "1 in", solidcraft_doc::expr::Kind::Length).unwrap();
    assert!((gap - 25.4).abs() < 1e-9, "{gap}");
}

/// A between-faces pick can name the point it centres in its own `snap`: it is a pick, read as
/// joint.create reads it, not a saved reference (#23542). A 10 mm key centred both ways on the
/// plate and flush with its bottom cuts a 10 × 10 × 10 pocket out of the 60000 mm³ plate.
#[test]
fn combine_placement_takes_a_between_faces_pick_with_a_snap() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [200, 200, 0], "length": 10, "width": 10, "height": 30, "body_name": "Key"}));
    let placement = json!([
        {"type": "center", "target": {"faces": [[0, 30, 5], [100, 30, 5]], "snap": {"face": [50, 30, 10]}},
         "tool": {"faces": [[200, 205, 15], [210, 205, 15]], "snap": {"face": [205, 205, 30]}}},
        {"type": "center", "target": {"faces": [[50, 0, 5], [50, 60, 5]], "snap": {"face": [50, 30, 10]}},
         "tool": {"faces": [[205, 200, 15], [205, 210, 15]], "snap": {"face": [205, 205, 30]}}},
        {"type": "flush", "target": {"face": [50, 30, 0]}, "tool": {"face": [205, 205, 0]}}
    ]);
    let p = json!({"target": "Plate", "tools": ["Key"], "operation": "cut", "keep_tools": true, "placement": placement});
    let reply = run(&mut s, "solid.combine", p);
    let plate = solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap().volume;
    assert!(rel(plate, 59000.0) < 1e-9, "{plate}: {reply}");
}

/// A renamed parameter reaches a placement reference on an offset plane, and the Combine still
/// builds: before, the reference kept the old name and the Combine failed (#23542).
#[test]
fn combine_placement_follows_a_renamed_parameter_in_its_references() {
    let mut s = plate_and_far_pin();
    run(&mut s, "parameters.add", json!({"name": "zoff", "expression": "-10 mm"}));
    let plane = json!({"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "zoff"});
    let placement = json!([
        {"type": "concentric", "target": {"circle": [32, 20, 5]}, "tool": {"circle": [205, 200, 15]}},
        {"type": "mate", "target": {"plane": plane}, "tool": {"face": [200, 200, 0]}}
    ]);
    let p = json!({"target": "Plate", "tools": ["Pin"], "operation": "cut", "keep_tools": true, "placement": placement});
    run(&mut s, "solid.combine", p);
    let vol = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap().volume;
    let want = 60000.0 - PI * 25.0 * 10.0;
    assert!(rel(vol(&s), want) < 1e-6, "{} vs {want}", vol(&s));
    run(&mut s, "parameters.rename", json!({"name": "zoff", "new_name": "pin_drop"}));
    let saved = serde_json::to_value(&s.doc.features.last().unwrap().kind).unwrap();
    assert_eq!(saved["placement"][1]["target"]["snap"]["plane"]["distance"], "pin_drop", "{saved}");
    let id = s.doc.features.last().unwrap().id;
    assert!(s.model.result(id).is_some_and(|r| r.error.is_none()), "{:?}", s.model.result(id).map(|r| &r.error));
    assert!(rel(vol(&s), want) < 1e-6, "{} vs {want}", vol(&s));
}

/// The placement's freedom and preview read the parameters as the Combine does: a gap naming a
/// driven dimension of a sketch moved after the Combine is refused there as it is by the feature,
/// rather than read from the dimension's stored value (#23542).
#[test]
fn combine_placement_refuses_a_driven_dimension_from_later_in_the_timeline() {
    let mut s = plate_and_far_pin();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Gauge"}));
    run(&mut s, "sketch.line", json!({"points": [[300, 0], [301, 0]]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "driven": true, "name": "gauge"}));
    run(&mut s, "sketch.finish", json!({}));
    let mut placement = pin_into_pilot();
    placement[1]["offset"] = json!("gauge");
    let p = json!({"target": "Plate", "tools": ["Pin"], "operation": "cut", "keep_tools": true, "placement": placement});
    let id = run(&mut s, "solid.combine", p)["feature"].as_u64().unwrap();
    assert!(matches!(s.model.combine_placement(&s.doc, id), Some(Ok(_))));
    let last = s.doc.features.len() - 1;
    run(&mut s, "timeline.reorder", json!({"feature": "Gauge", "position": last, "allow_errors": true}));
    let feature = s.model.result(id).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(feature.contains("forward reference"), "{feature}");
    match s.model.combine_placement(&s.doc, id) {
        Some(Err(e)) => assert!(e.to_string().contains("forward reference"), "{e}"),
        other => panic!("{:?}", other.map(|r| r.map(|p| p.dof))),
    }
}

/// A 40 × 40 × 20 block, a 10 mm square pin from z 5 to 35 standing in it (its pocket is 15
/// deep), and the block's volume after `params` (a Combine cut of the pin, kept) from 32000 mm³.
fn pin_pocket(extra: &[(&str, [f64; 3], [f64; 3])], params: Value) -> (Session, f64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"corner": [15, 15, 5], "length": 10, "width": 10, "height": 30, "body_name": "Pin"}));
    for (name, corner, size) in extra {
        run(&mut s, "solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": name}));
    }
    let mut p = json!({"target": "Block", "operation": "cut", "keep_tools": true});
    if let (Some(o), Some(extra)) = (p.as_object_mut(), params.as_object()) {
        o.extend(extra.clone());
    }
    run(&mut s, "solid.combine", p);
    let v = solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap().volume;
    (s, v)
}

/// Only the picked faces move: the pin's two sides at x 15 and 25 grown 0.5 make its pocket
/// 11 × 10 × 15; the other faces stay where they are.
#[test]
fn combine_cut_offset_of_picked_faces() {
    // A face is a point on it, in any of the forms a face takes (`{point}` too).
    let (s, v) = pin_pocket(&[], json!({"tools": ["Pin"], "offset": 0.5, "offset_faces": [{"point": [15, 20, 10]}, [25, 20, 10]]}));
    assert!(rel(v, 32000.0 - 11.0 * 10.0 * 15.0) < 1e-9, "{v}");
    let pin = solidcraft_kernel::measure(&s.model.state().body("Pin").unwrap().body).unwrap().volume;
    assert!(rel(pin, 3000.0) < 1e-9, "the tool is not changed: {pin}");
}

/// Two adjacent sides grown 1 and rounded: the edge between them becomes a quarter cylinder of
/// radius 1 about the old edge, the edges to the faces that don't move stay sharp. The pocket's
/// section is 11 × 11 less the corner's 1 − π/4, 15 deep.
#[test]
fn combine_cut_offset_of_picked_faces_rounds_the_edge_between_them() {
    let (_, v) = pin_pocket(&[], json!({"tools": ["Pin"], "offset": 1, "offset_edges": "round", "offset_faces": [[25, 20, 10], [20, 25, 10]]}));
    let pocket = 15.0 * (121.0 - (1.0 - PI / 4.0));
    assert!(rel(v, 32000.0 - pocket) < 1e-9, "{v} vs {}", 32000.0 - pocket);
}

/// Every face grown 1 with rounds of 0.5: the 12 × 12 × 32 box from z 4 with its edges rounded
/// 0.5 and its corners balls of 0.5. Below z 20: the bottom layer (z 4 to 4.5),
/// 11² · 0.5 + 22 · π 0.5² / 2 + (2/3) π 0.5³, and the rest (z 4.5 to 20) of section
/// 144 − (4 − π) 0.5², 15.5 high.
#[test]
fn combine_cut_offset_with_its_own_rounding_radius() {
    let (_, v) = pin_pocket(&[], json!({"tools": ["Pin"], "offset": 1, "offset_edges": "round", "offset_radius": "0.5 mm"}));
    let r: f64 = 0.5;
    let bottom = 11.0 * 11.0 * r + 22.0 * PI * r * r / 2.0 + 2.0 / 3.0 * PI * r.det_powi(3);
    let rest = 15.5 * (144.0 - (4.0 - PI) * r * r);
    assert!(rel(v, 32000.0 - bottom - rest) < 1e-6, "{v} vs {}", 32000.0 - bottom - rest);
}

/// A tool none of whose faces is picked cuts as it is: the 5 mm post's pocket 5 × 5 × 15 beside
/// the pin's, whose side at x 25 alone grows 1 (11 × 10 × 15).
#[test]
fn combine_cut_offset_leaves_a_tool_without_picked_faces_as_it_is() {
    let (_, v) =
        pin_pocket(&[("Post", [2.0, 2.0, 5.0], [5.0, 5.0, 30.0])], json!({"tools": ["Pin", "Post"], "offset": 1, "offset_faces": [[25, 20, 10]]}));
    assert!(rel(v, 32000.0 - 11.0 * 10.0 * 15.0 - 5.0 * 5.0 * 15.0) < 1e-9, "{v}");
}

/// A picked point on no tool face is named.
#[test]
fn combine_cut_offset_refusals_of_picked_faces() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"corner": [15, 15, 5], "length": 10, "width": 10, "height": 30, "body_name": "Pin"}));
    let p = json!({"target": "Block", "tools": ["Pin"], "operation": "cut", "offset": 1, "offset_faces": [[0, 20, 10]]});
    let said = s.execute("solid.combine", &p).expect_err(&p.to_string()).to_string();
    assert!(said.contains("no tool face"), "{said}");
}

/// An offset is a cut's only, and `offset_edges` needs one.
#[test]
fn combine_offset_refusals() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B"}));
    for (p, says) in [
        (json!({"target": "A", "tools": ["B"], "operation": "join", "offset": 1}), "only for a cut"),
        (json!({"target": "A", "tools": ["B"], "operation": "intersect", "offset": 1}), "only for a cut"),
        (json!({"target": "A", "tools": ["B"], "operation": "cut", "offset_edges": "round"}), "needs an `offset`"),
        (json!({"target": "A", "tools": ["B"], "operation": "cut", "offset": 1, "offset_edges": "wavy"}), "sharp or round"),
        (json!({"target": "A", "tools": ["B"], "operation": "cut", "offset": "2 deg"}), "offset"),
        (json!({"target": "A", "tools": ["B"], "operation": "cut", "offset_faces": [[0, 0, 0]]}), "needs an `offset`"),
        (json!({"target": "A", "tools": ["B"], "operation": "cut", "offset": 1, "offset_radius": 2}), "needs `offset_edges: round`"),
        (json!({"target": "A", "tools": ["B"], "operation": "cut", "offset": 1, "offset_edges": "round", "offset_radius": -2}), "must be positive"),
    ] {
        let e = s.execute("solid.combine", &p).expect_err(&p.to_string()).to_string();
        assert!(e.contains(says), "{p}: {e}");
    }
    assert_eq!(s.doc.features.len(), 2, "nothing was added");
    // Without the schema check too, a value that is no expression is refused, never read as
    // none: the cut would otherwise be saved without its clearance.
    let mut s = Session { param_check: crate::schema::ParamCheck::Off, ..Session::default() };
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B"}));
    for (p, says) in [
        (json!({"target": "A", "tools": ["B"], "operation": "cut", "offset": [0.2]}), "`offset`"),
        (json!({"target": "A", "tools": ["B"], "operation": "cut", "offset": 1, "offset_edges": true}), "sharp or round"),
        (json!({"target": "A", "tools": ["B"], "operation": "cut", "offset": 1, "offset_edges": "round", "offset_radius": [2]}), "`offset_radius`"),
    ] {
        let e = s.execute("solid.combine", &p).expect_err(&p.to_string()).to_string();
        assert!(e.contains(says), "{p}: {e}");
    }
    assert_eq!(s.doc.features.len(), 2, "nothing was added");
}

/// Align with snap points: a box's vertex onto another's face centre, an edge midpoint onto a
/// hole's circle centre.
#[test]
fn align_with_snap_points() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Base"}));
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    // Cube's corner (100, 0, 0) onto Base's top face centre (20, 20, 10).
    run(
        &mut s,
        "solid.align",
        json!({"bodies": ["Cube"], "from": {"snap": "vertex", "at": [100.4, 0.3, 0.2]}, "to": {"snap": "face_center", "at": [5, 5, 10]}}),
    );
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["Cube"]}));
    let min = |i: usize| m["bodies"][0]["bbox"]["min"][i].as_f64().unwrap_or(f64::NAN);
    assert!((min(0) - 20.0).abs() < 1e-6 && (min(1) - 20.0).abs() < 1e-6 && (min(2) - 10.0).abs() < 1e-6, "{m}");
    assert!(s.execute("solid.align", &json!({"bodies": ["Cube"], "from": {"snap": "nope", "at": [0, 0, 0]}, "to": [0, 0, 0]})).is_err());
}

/// Boundary Fill: the lens two overlapping boxes share, and one box less the other.
#[test]
fn boundary_fill_cells() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B"}));
    let r = run(&mut s, "solid.boundary_fill", json!({"tools": ["A", "B"], "cells": [[15, 10, 10]], "remove_tools": true}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{r} {m}");
    assert!(rel(m["total"]["volume_mm3"].as_f64().unwrap_or(0.0), 10.0 * 20.0 * 20.0) < 1e-9);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.boundary_fill", json!({"tools": ["A", "B"], "cells": [[5, 10, 10], [25, 10, 10]], "remove_tools": true}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!(rel(m["total"]["volume_mm3"].as_f64().unwrap_or(0.0), 2.0 * 10.0 * 20.0 * 20.0) < 1e-9, "{m}");
    assert!(s.execute("solid.boundary_fill", &json!({"tools": ["A"], "cells": [[100, 100, 100]]})).is_err());
}

/// A cup: a cylinder of radius 10 and height 40 with a blind bore of radius 6 from height 10 up,
/// open at the top, and a plane `Cap` across the bore at the height of the parameter `cap_z`.
fn plane_fill_cup(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "cap_z", "expression": "30 mm"}));
    run(s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [0, 0, 0], "body_name": "Cup"}));
    run(s, "solid.cylinder", json!({"radius": 6, "height": 30, "base": [0, 0, 10], "operation": "cut", "targets": ["Cup"]}));
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": "cap_z", "name": "Cap"}));
}

/// Boundary Fill takes planes as tools (#20679): a plane across the open end of a cup closes the
/// bore, so the bore is a cell that exists only with the plane. Its volume follows the plane.
#[test]
fn boundary_fill_plane_closes_an_open_cup() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    plane_fill_cup(&mut s);
    let cup = (100.0 * 40.0 - 36.0 * 30.0) * PI;
    assert!(rel(body_volume(&s.model.state()), cup) < 1e-6, "the cup alone");
    // The bore is outside the cup: without the plane there is no cell there.
    assert!(s.execute("solid.boundary_fill", &json!({"tools": ["Cup"], "cells": [[0, 0, 20]]})).is_err());
    run(&mut s, "solid.boundary_fill", json!({"tools": ["Cup"], "planes": ["Cap"], "cells": [[0, 0, 20]]}));
    // The bore between its floor (height 10) and the plane (height 30): pi * 6^2 * 20.
    assert!(rel(body_volume(&s.model.state()), cup + 36.0 * 20.0 * PI) < 1e-6, "{}", body_volume(&s.model.state()));
    // Moving the plane changes the filled volume: the saved feature follows it.
    run(&mut s, "parameters.change", json!({"name": "cap_z", "expression": "25 mm"}));
    assert!(rel(body_volume(&s.model.state()), cup + 36.0 * 15.0 * PI) < 1e-6, "{}", body_volume(&s.model.state()));
}

/// A plane that leaves the region open (the cup's bore, cut off below its mouth) closes no cell.
#[test]
fn boundary_fill_refuses_a_region_the_planes_leave_open() {
    let mut s = Session::default();
    plane_fill_cup(&mut s);
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "5 mm", "name": "Low"}));
    let before = s.model.state().bodies.len();
    // Above the low plane the bore is open at the top.
    let error = s.execute("solid.boundary_fill", &json!({"tools": ["Cup"], "planes": ["Low"], "cells": [[0, 0, 20]]})).unwrap_err().to_string();
    assert!(error.contains("leave open"), "{error}");
    assert_eq!(s.model.state().bodies.len(), before);
    // A name that is no plane is refused.
    assert!(s.execute("solid.boundary_fill", &json!({"tools": ["Cup"], "planes": ["Nope"], "cells": [[0, 0, 20]]})).is_err());
    // A cell point on a plane is refused.
    assert!(s.execute("solid.boundary_fill", &json!({"tools": ["Cup"], "planes": ["Cap"], "cells": [[0, 0, 30]]})).is_err());
}

/// Bodies and planes mix: the half of a box on one side of a plane.
#[test]
fn boundary_fill_mixes_a_body_and_a_plane() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": "10 mm", "name": "Mid"}));
    run(&mut s, "solid.boundary_fill", json!({"tools": ["A"], "planes": ["Mid"], "cells": [[15, 10, 10]]}));
    assert!(rel(body_volume(&s.model.state()), 8000.0 + 10.0 * 20.0 * 20.0) < 1e-9, "{}", body_volume(&s.model.state()));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.boundary_fill", json!({"tools": ["A"], "planes": ["Mid"], "cells": [[5, 10, 10], [15, 10, 10]], "remove_tools": true}));
    assert!(rel(body_volume(&s.model.state()), 8000.0) < 1e-9, "{}", body_volume(&s.model.state()));
    assert_eq!(s.model.state().bodies.len(), 2);
}

/// An open square tube crossing two cylinders cannot be treated as a solid operand.
#[test]
fn boundary_fill_refuses_open_tube_tools_without_changing_the_design() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [100, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Section"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, 0], "p1": [10, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Section", "distance": 180, "body_name": "Tube"}));
    run(&mut s, "solid.cylinder", json!({"radius": 105, "height": 100, "base": [0, 0, -40], "body_name": "Inner"}));
    run(&mut s, "solid.cylinder", json!({"radius": 270, "height": 100, "base": [0, 0, -40], "body_name": "Outer"}));
    assert!(s.model.state().body("Tube").unwrap().body.is_surface());
    for remove_tools in [false, true] {
        let before = s.doc.to_json();
        let error = s
            .execute("solid.boundary_fill", &json!({"tools": ["Tube", "Inner", "Outer"], "cells": [[175, 0, 10]], "remove_tools": remove_tools}))
            .unwrap_err()
            .to_string();
        assert!(error.contains("Boundary Fill needs closed solid tools"), "{error}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.model.state().bodies.len(), 3);
    }
}

/// Rectangles name their sides and corners, so they can be dimensioned without inspecting the
/// sketch first, whichever way round the corners were given.
#[test]
fn rectangle_names_sides_and_corners() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 30], "p1": [0, 0]}));
    let pos = |s: &Session, id: &Value| {
        let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
        sk.point(sk.resolve_point(id.as_str().unwrap()).unwrap()).unwrap()
    };
    for (corner, at) in [("bottom_left", [0.0, 0.0]), ("bottom_right", [40.0, 0.0]), ("top_right", [40.0, 30.0]), ("top_left", [0.0, 30.0])] {
        let p = pos(&s, &r["corners"][corner]);
        assert!((p.x - at[0]).abs() < 1e-9 && (p.y - at[1]).abs() < 1e-9, "{corner}: {p:?} in {r}");
    }
    for (side, from, to) in [
        ("bottom", "bottom_left", "bottom_right"),
        ("right", "bottom_right", "top_right"),
        ("top", "top_right", "top_left"),
        ("left", "top_left", "bottom_left"),
    ] {
        let line = r["sides"][side].as_str().unwrap();
        assert!(r["curves"].as_array().unwrap().iter().any(|c| c == line), "{r}");
        assert_eq!(pos(&s, &json!(format!("{line}.start"))), pos(&s, &r["corners"][from]), "{side} in {r}");
        assert_eq!(pos(&s, &json!(format!("{line}.end"))), pos(&s, &r["corners"][to]), "{side} in {r}");
    }
    run(&mut s, "sketch.constraint.coincident", json!({"a": r["corners"]["bottom_left"], "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": [r["sides"]["bottom"]], "value": 50}));
    run(&mut s, "sketch.dimension", json!({"entities": [r["sides"]["left"]], "value": 20}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(si["dof"], 0, "{si}");
    let p = pos(&s, &r["corners"]["top_right"]);
    assert!((p.x - 50.0).abs() < 1e-6 && (p.y - 20.0).abs() < 1e-6, "{p:?}");

    let c = run(&mut s, "sketch.rectangle.center", json!({"center": [100, 0], "corner": [90, 5]}));
    let p = pos(&s, &c["corners"]["bottom_left"]);
    assert!((p.x - 90.0).abs() < 1e-9 && (p.y + 5.0).abs() < 1e-9, "{c}");
    assert_eq!(pos(&s, &json!(format!("{}.start", c["sides"]["top"].as_str().unwrap()))), pos(&s, &c["corners"]["top_right"]), "{c}");
}

/// Points drawn exactly onto an existing point (the origin, a corner) are connected to it;
/// `connect: false` leaves them free, and tying them again by hand is a no-op, not a conflict.
#[test]
fn drawing_on_existing_points_connects_to_them() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let n = |v: &Value| v["constraints"].as_array().map_or(0, Vec::len);
    // Horizontal/vertical x4, plus the corner on the origin.
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    assert_eq!(n(&r), 5, "{r}");
    run(&mut s, "sketch.dimension", json!({"entities": [r["curves"][0]], "value": 40}));
    run(&mut s, "sketch.dimension", json!({"entities": [r["curves"][1]], "value": 30}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(si["dof"], 0, "fully constrained without a hand-made coincident: {si}");
    let again = run(&mut s, "sketch.constraint.coincident", json!({"a": "origin", "b": "l1.start"}));
    assert_eq!(again["existing"], true, "{again}");

    // A line from a corner and a circle on a corner merge onto those points; a point on the
    // protected origin connects with a Coincident constraint.
    let line = run(&mut s, "sketch.line", json!({"points": [[40, 30], [60, 30]]}));
    assert_eq!(n(&line), 0, "{line}");
    let circle = run(&mut s, "sketch.circle.center", json!({"center": [0, 30], "radius": 3}));
    assert_eq!(n(&circle), 0, "{circle}");
    assert_eq!(n(&run(&mut s, "sketch.point", json!({"point": [0, 0]}))), 1);
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    assert_eq!(
        sk.resolve_point(&format!("{}.start", line["curves"][0].as_str().unwrap())),
        sk.resolve_point(r["corners"]["top_right"].as_str().unwrap()),
        "line start merges into top_right corner"
    );
    assert_eq!(
        sk.resolve_point(&format!("{}.center", circle["curves"][0].as_str().unwrap())),
        sk.resolve_point(r["corners"]["top_left"].as_str().unwrap()),
        "circle center merges into top_left corner"
    );
    // Close is not on it, and `connect: false` opts out.
    assert_eq!(n(&run(&mut s, "sketch.point", json!({"point": [40.001, 0]}))), 0);
    assert_eq!(n(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -10]], "connect": false}))), 0);
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_ne!(si["status"], "conflict", "{si}");
}

#[test]
fn computed_import_preserves_file_and_earlier_undo_history() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    s.path = Some("existing.solidcraft".into());
    s.mark_saved();
    let saved = s.doc.clone();
    let mut computed = s.scratch();
    run(&mut computed, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [30, 0, 0]}));
    s.accept_computed(computed).unwrap();
    assert_eq!(s.path.as_deref(), Some("existing.solidcraft"));
    assert!(s.is_dirty());
    assert_eq!(s.model.state().bodies.len(), 2);
    run(&mut s, "edit.undo", json!({}));
    assert!(std::sync::Arc::ptr_eq(&saved, &s.doc));
    assert!(!s.is_dirty());
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().bodies.is_empty());
}

/// Plugin tracking lives in the session, never in authored bytes or undo snapshots.
#[test]
fn design_tokens_stay_outside_authored_documents_and_history() {
    let mut s = Session::default();
    let before = s.doc.to_json();
    let token = s.design_token();
    let value: Value = serde_json::from_str(&before).unwrap();
    assert!(value.get("document_id").is_none() && value.get("revision").is_none());
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
    let edited = s.design_token();
    let edited_bytes = s.doc.to_json();
    assert_ne!(edited, token);
    run(&mut s, "edit.undo", json!({}));
    let undone = s.design_token();
    assert_eq!(s.doc.to_json(), before);
    assert_ne!(undone, token);
    assert_ne!(undone, edited);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), edited_bytes);
    assert_ne!(s.design_token(), undone);
    assert_ne!(s.design_token(), edited);
    assert_eq!(s.design_token().document_id, token.document_id);
    let reopened = Session::opened_at((*s.doc).clone(), None, None);
    assert_eq!(reopened.doc.to_json(), edited_bytes);
    assert_ne!(reopened.design_token().document_id, s.design_token().document_id);
}

/// Plugin result tokens follow committed history for one open session and never
/// give a branched edit the token of a discarded state. Reopening starts a new identity.
#[test]
fn design_tokens_follow_edits_history_save_and_reopen() {
    let folder = Folder::new("design-revision-token");
    let path = folder.path("part.sc");
    let mut s = Session::default();
    let initial = s.design_token();
    assert_ne!(initial.document_id, Session::default().design_token().document_id);
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
    let edited = s.design_token();
    assert_eq!(initial.document_id, edited.document_id);
    assert_ne!(initial, edited);
    run(&mut s, "file.save_as", json!({"path": path}));
    assert_eq!(s.design_token(), edited, "saving is not an edit");
    run(&mut s, "edit.undo", json!({}));
    let undone = s.design_token();
    assert_ne!(undone, edited);
    run(&mut s, "edit.redo", json!({}));
    assert_ne!(s.design_token(), undone);
    assert_ne!(s.design_token(), edited);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "20 mm"}));
    assert_ne!(s.design_token(), edited, "a branched edit never reuses the discarded token");
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": path}));
    assert_ne!(reopened.design_token().document_id, edited.document_id, "reopening starts a new open-design identity");
    run(&mut reopened, "parameters.change", json!({"name": "width", "expression": "30 mm"}));
    assert_ne!(reopened.design_token(), edited);
    assert_ne!(reopened.design_token(), s.design_token(), "independent open copies do not reuse an edit token");
}

/// Per-part undo can combine a drawing snapshot with a model edited later. Such
/// a composite must not inherit either previous whole-document state's token.
#[test]
fn design_tokens_distinguish_composite_drawing_history() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
    run(&mut s, "drawing.create", json!({}));
    let drawing_created = s.design_token();
    run(&mut s, "drawing.set", json!({"name": "Detail"}));
    let drawing_edited = s.design_token();
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
    let model_edited = s.design_token();
    run(&mut s, "edit.undo", json!({}));
    let composite = s.design_token();
    assert_ne!(composite, drawing_created);
    assert_ne!(composite, drawing_edited);
    assert_ne!(composite, model_edited);
    assert!(s.doc.params.iter().any(|p| p.name == "width"), "drawing undo keeps the model edit");
    run(&mut s, "edit.redo", json!({}));
    assert_ne!(s.design_token(), composite);
}

/// Drawing history creates fresh whole-design tokens even when undo restores
/// exactly the saved authored content. Those tokens are not unsaved changes.
#[test]
fn design_tokens_drawing_undo_restores_saved_content_without_dirtying() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
    run(&mut s, "drawing.create", json!({}));
    s.mark_saved();
    let saved = s.design_token();
    assert!(!s.is_dirty());
    run(&mut s, "drawing.set", json!({"name": "Detail"}));
    let edited = s.design_token();
    assert_ne!(edited, saved);
    assert!(s.is_dirty());
    run(&mut s, "edit.undo", json!({}));
    let undone = s.design_token();
    assert_ne!(undone, saved, "drawing undo retains a fresh whole-design token");
    assert_ne!(undone, edited);
    assert_eq!(s.doc.drawings, s.saved.drawings);
    assert!(!s.is_dirty(), "undo restored the saved content despite its new token");
    run(&mut s, "edit.redo", json!({}));
    let redone = s.design_token();
    assert_ne!(redone, saved);
    assert_ne!(redone, edited);
    assert_ne!(redone, undone);
    assert!(s.is_dirty(), "redo restored the drawing edit");
}

#[test]
fn design_tokens_computed_save_preserves_the_saved_token() {
    let folder = Folder::new("computed-save-token");
    let mut s = Session::default();
    let token = s.design_token();
    let commands = vec![("file.save_as".to_string(), json!({"path": folder.path("part.sc")}))];
    let computed = s.scratch().compute_commands(&commands, None).unwrap();
    s.accept_commands(computed).unwrap();
    assert_eq!(s.design_token(), token);
    let mut saved = s.scratch();
    run(&mut saved, "file.save_as", json!({"path": folder.path("renamed.sc")}));
    s.adopt_save(&saved);
    let unchanged = s.scratch();
    s.accept_computed(unchanged).unwrap();
    assert_eq!(s.design_token(), token, "adopting a save preserves the association too");
}

#[test]
fn design_tokens_open_pinning_preserves_token_on_noop_acceptance() {
    let mut original = Session::default();
    run(&mut original, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
    let mut doc = (*original.doc).clone();
    for feature in &mut doc.features {
        feature.body_names.clear();
    }
    doc.reserved_body_names.clear();
    let mut opened = Session::opened_at(doc, None, None);
    let token = opened.design_token();
    let unchanged = opened.scratch();
    opened.accept_computed(unchanged).unwrap();
    assert_eq!(opened.design_token(), token);
}

#[test]
fn design_tokens_direct_computed_mutations_after_commands_get_a_fresh_token() {
    let mut s = Session::default();
    let mut computed = s.scratch();
    run(&mut computed, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
    let executed = computed.design_token();
    computed.doc_mut().name = "Direct candidate edit".into();
    s.accept_computed(computed).unwrap();
    assert_ne!(s.design_token(), executed);
}

#[test]
fn design_tokens_accepting_historical_candidates_never_reuses_their_tokens() {
    let mut s = Session::default();
    let older = s.scratch();
    let historical = older.design_token();
    let bytes = s.doc.to_json();
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
    let edited = s.design_token();
    let edited_bytes = s.doc.to_json();
    let older_edited = s.scratch();
    run(&mut s, "edit.undo", json!({}));
    let current = s.design_token();
    s.accept_computed(older).unwrap();
    assert_eq!(s.design_token(), current, "an identical historical candidate keeps the live token");
    assert_eq!(s.doc.to_json(), bytes);
    s.accept_computed(older_edited).unwrap();
    assert_eq!(s.doc.to_json(), edited_bytes);
    assert_ne!(s.design_token(), historical);
    assert_ne!(s.design_token(), edited);
    assert_ne!(s.design_token(), current);
}

#[test]
fn design_tokens_sketch_cancel_restores_authored_bytes_with_a_fresh_token() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
    let bytes = s.doc.to_json();
    let original = s.design_token();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
    let edited = s.design_token();
    run(&mut s, "sketch.cancel", json!({}));
    assert_eq!(s.doc.to_json(), bytes);
    assert_ne!(s.design_token(), original);
    assert_ne!(s.design_token(), edited);
}

/// Selection, view refresh and a refused edit do not invalidate a computed design result.
#[test]
fn design_tokens_ignore_view_changes_and_refused_commands() {
    let mut s = Session::default();
    let token = s.design_token();
    s.invalidate_view(s.revision);
    run(&mut s, "select.clear", json!({}));
    assert!(s.execute("parameters.add", &json!({"name": "width", "expression": "invalid +"})).is_err());
    assert_eq!(s.design_token(), token);
}

/// The unsaved-changes answer is worked out once per pair of documents and revision, and stays
/// right through every way the design changes: an edit in place (`doc_mut`, which stays in
/// place), one that bypasses it, a new document equal to the saved one, Save, a change of what
/// is hidden, and undo back to the saved design. Each answer is checked against the plain
/// comparison it stands for.
#[test]
fn the_unsaved_changes_answer_follows_every_change() {
    let plain = |s: &Session| (!std::sync::Arc::ptr_eq(&s.doc, &s.saved) && *s.doc != *s.saved) || s.visibility != s.saved_visibility;
    let check = |s: &Session, want: bool, why: &str| {
        for _ in 0..2 {
            assert_eq!(s.is_dirty(), want, "{why}");
            assert_eq!(plain(s), want, "{why}: the plain comparison");
        }
    };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    s.mark_saved();
    check(&s, false, "saved");
    // An edit in place: the cached answer holds the document, yet the edit is not a copy.
    s.doc = std::sync::Arc::new((*s.doc).clone());
    check(&s, false, "an equal copy of the saved design");
    let at = std::sync::Arc::as_ptr(&s.doc);
    s.doc_mut().name = "Renamed".into();
    assert_eq!(std::sync::Arc::as_ptr(&s.doc), at, "doc_mut edits in place");
    check(&s, true, "renamed in place, same revision");
    s.doc_mut().name = s.saved.name.clone();
    check(&s, false, "named back in place");
    // An edit that goes around doc_mut while the answer holds the document copies it.
    std::sync::Arc::make_mut(&mut s.doc).name = "Elsewhere".into();
    check(&s, true, "edited past doc_mut");
    s.mark_saved();
    check(&s, false, "saved again");
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [30, 0, 0]}));
    check(&s, true, "a command");
    run(&mut s, "edit.undo", json!({}));
    check(&s, false, "undone back to the saved design");
    s.visibility.hidden_bodies.push("Body1".into());
    check(&s, true, "a body hidden");
    s.visibility.hidden_bodies.clear();
    check(&s, false, "shown again");
}

#[cfg(feature = "solidcore")]
/// The bodies of `state` that keep a kernel form now.
fn warm_bodies(state: &solidcraft_doc::ModelState) -> Vec<&str> {
    state.bodies.iter().filter(|b| b.body.holds_kernel_form()).map(|b| b.name.as_str()).collect()
}

#[cfg(feature = "solidcore")]
/// Every body of `state` is given its SMLib form, as an operation on it would.
fn warm(state: &solidcraft_doc::ModelState) {
    for b in &state.bodies {
        b.body.smlib().unwrap();
    }
}

/// A 5 mm cube `Other`, then `Block`, `w` x 30 x 10 with a 5 x 5 pocket through it
/// (300 w − 250 mm³): `w` changes Block only.
fn block_beside_a_cube() -> Session {
    let mut s = Session::default();
    build_block_beside_a_cube(&mut s);
    s
}

fn build_block_beside_a_cube(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "w", "expression": "40 mm"}));
    run(s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 40, 0], "body_name": "Other"}));
    run(s, "solid.box", json!({"length": "w", "width": 30, "height": 10, "body_name": "Block"}));
    run(s, "solid.box", json!({"length": 5, "width": 5, "height": 20, "corner": [2, 2, 0], "operation": "cut", "targets": ["Block"]}));
}

#[cfg(feature = "solidcore")]
/// #19629: the evaluation cache keeps the states of the values tried before and counts their
/// bodies by their records, so those bodies keep no kernel form (several times the record): a
/// body lets go of it when it leaves the model, and the record gives it again when the value
/// comes back. A body the edit leaves in the model keeps its form.
#[test]
fn bodies_that_leave_the_model_let_go_of_their_kernel_forms() {
    let mut s = block_beside_a_cube();
    let first = s.model.state();
    warm(&first);
    assert_eq!(warm_bodies(&first), ["Other", "Block"]);
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
    assert_eq!(warm_bodies(&first), ["Other"], "Block left the model, Other is still in it");
    let second = s.model.state();
    warm(&second);
    let r = run(&mut s, "parameters.change", json!({"name": "w", "expression": "40 mm"}));
    assert_eq!(r["recomputed"], 0, "the value set back is found in the cache: {r}");
    assert_eq!(warm_bodies(&second), ["Other"]);
    let back = s.model.state();
    assert_eq!(warm_bodies(&back), ["Other"], "Block came back without its form");
    let block = &back.body("Block").unwrap().body;
    assert!(rel(block.smlib().unwrap().volume(1e-8).unwrap(), 11_750.0) < 1e-9, "made again from the record");
    assert!(rel(volume(&mut s), 11_875.0) < 1e-9);
}

/// #19629: a session at rest lets nothing go: a command that changes no state and warms no body
/// that had let go ends without a pass, and so does adopting nothing new.
#[test]
fn a_command_that_changes_nothing_runs_no_pass_over_the_bodies() {
    let mut s = block_beside_a_cube();
    let passes = |s: &Session| s.model.cache.lock().unwrap().release_passes;
    run(&mut s, "inspect.measure", json!({}));
    run(&mut s, "inspect.measure", json!({}));
    let at_rest = passes(&s);
    run(&mut s, "inspect.measure", json!({}));
    run(&mut s, "select.clear", json!({}));
    assert_eq!(passes(&s), at_rest);
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
    assert!(passes(&s) > at_rest, "an edit is followed by one");
}

#[cfg(feature = "solidcore")]
/// #19629: a model put back from an earlier copy of the session (as leaving an editor does) lets
/// go of the bodies it replaces, although that copy held the same states when it was taken.
#[test]
fn a_model_put_back_from_an_earlier_copy_lets_go_of_the_bodies_it_replaces() {
    let mut s = block_beside_a_cube();
    warm(&s.model.state());
    run(&mut s, "inspect.measure", json!({}));
    let original = s.scratch();
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
    let changed = s.model.state();
    warm(&changed);
    run(&mut s, "inspect.measure", json!({}));
    assert_eq!(warm_bodies(&changed), ["Other", "Block"]);
    s.accept_computed(original).unwrap();
    assert_eq!(warm_bodies(&changed), ["Other"]);
}

#[cfg(feature = "solidcore")]
/// #19629: the cache keeps a body in what its feature changed after the state it was in is gone
/// (here at once: the cache keeps one state). The body lets go of its forms all the same.
#[test]
fn a_body_the_cache_keeps_after_its_state_is_gone_lets_go_of_its_forms() {
    let mut s = Session::default();
    *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
    build_block_beside_a_cube(&mut s);
    let first = s.model.state();
    warm(&first);
    let block = first.body("Block").unwrap().body.clone();
    let state = std::sync::Arc::downgrade(&first);
    drop(first);
    // A full cache drops the result that took the least time to compute per byte, which a clock
    // decides: the state goes here, before the edit, and the cache keeps the body in `Change`.
    s.model.cache.lock().unwrap().forget_states();
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
    // The edit's undo step keeps the model's evaluation (`Session::trim_step_evaluations`):
    // without it, nothing but the cache holds the state.
    for step in &mut s.undo {
        step.evaluated = None;
    }
    assert!(state.upgrade().is_none(), "the state is gone");
    assert!(!block.holds_kernel_form());
    assert!(rel(volume(&mut s), 14_875.0) < 1e-9);
}

#[cfg(feature = "solidcore")]
/// #19629: a model whose states no evaluation here made (a saved model opened as it was saved)
/// lets go of the bodies its first edit replaces.
#[test]
fn the_first_edit_of_a_model_not_evaluated_here_lets_go_of_the_bodies_it_replaces() {
    let mut s = block_beside_a_cube();
    // The cache as a design just opened has it: nothing noted of the model it shows.
    *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::default();
    let first = s.model.state();
    warm(&first);
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
    assert_eq!(warm_bodies(&first), ["Other"]);
    // The body was noted in the cache before this one, and this cache hears of its form made
    // again all the same.
    first.body("Block").unwrap().body.smlib().unwrap();
    assert_eq!(warm_bodies(&first), ["Other", "Block"]);
    run(&mut s, "inspect.measure", json!({}));
    assert_eq!(warm_bodies(&first), ["Other"]);
}

#[cfg(feature = "solidcore")]
/// #19629: a copy still using a body after the session let its forms go makes them again; they
/// are let go again at the end of the session's next command, one that only reads included.
#[test]
fn a_body_a_copy_used_after_it_left_the_session_lets_go_again() {
    let mut s = block_beside_a_cube();
    let first = s.model.state();
    warm(&first);
    let reader = s.scratch();
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
    assert_eq!(warm_bodies(&first), ["Other"]);
    reader.model.state().body("Block").unwrap().body.smlib().unwrap();
    assert_eq!(warm_bodies(&first), ["Other", "Block"], "the reader's use keeps the form again");
    drop(reader);
    run(&mut s, "inspect.measure", json!({}));
    assert_eq!(warm_bodies(&first), ["Other"]);
}

#[cfg(feature = "solidcore")]
/// #19629: a copy of the session (a preview, a trial) shares the session's bodies, so it lets
/// go of none; the bodies only the copy evaluated let go at the end of the session's next
/// command, one that only reads included.
#[test]
fn bodies_only_a_copy_evaluated_let_go_after_the_sessions_next_command() {
    let mut s = block_beside_a_cube();
    let first = s.model.state();
    warm(&first);
    let mut trial = s.scratch();
    run(&mut trial, "parameters.change", json!({"name": "w", "expression": "45 mm"}));
    let tried = trial.model.state();
    warm(&tried);
    assert_eq!(warm_bodies(&first), ["Other", "Block"], "the copy lets go of nothing of the session's");
    drop(trial);
    assert_eq!(warm_bodies(&tried), ["Other", "Block"], "kept in the cache as the copy left it");
    run(&mut s, "inspect.measure", json!({}));
    assert_eq!(warm_bodies(&tried), ["Other"], "the copy's own body, which the session never held");
    assert_eq!(warm_bodies(&first), ["Other", "Block"], "the session's model is as it was");
}

#[cfg(feature = "solidcore")]
/// #19629: an edit computed on a copy and adopted in its place (as a dialog's OK does) lets go
/// of the bodies it replaced, as an edit evaluated in place does, also when another command ran
/// here between the computing and the adopting. Block at 50: 14 750 mm³.
#[test]
fn an_edit_adopted_from_a_copy_lets_go_of_the_bodies_it_replaced() {
    let mut s = block_beside_a_cube();
    let first = s.model.state();
    warm(&first);
    let edit = [("parameters.change".to_string(), json!({"name": "w", "expression": "50 mm"}))];
    let prepared = s.scratch().compute_commands(&edit, None).unwrap();
    assert_eq!(warm_bodies(&first), ["Other", "Block"], "computing on the copy lets go of nothing");
    run(&mut s, "inspect.measure", json!({}));
    assert_eq!(warm_bodies(&first), ["Other", "Block"], "the session still holds them");
    s.accept_commands(prepared).unwrap();
    assert_eq!(warm_bodies(&first), ["Other"]);
    assert!(rel(volume(&mut s), 14_875.0) < 1e-9);
}

#[cfg(feature = "solidcore")]
/// #19629: a feature behind the history marker keeps its result, and with it its body's forms;
/// when that result is dropped (the feature built again for another value), they go.
#[test]
fn a_result_kept_behind_the_history_marker_keeps_its_forms_until_it_is_dropped() {
    let mut s = block_beside_a_cube();
    let last = s.model.state();
    warm(&last);
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    assert_eq!(warm_bodies(&last), ["Other", "Block"], "the pocket's result is kept behind the marker");
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
    run(&mut s, "timeline.roll_to", json!({"position": "end"}));
    assert_eq!(warm_bodies(&last), ["Other"], "the pocket was built again for the new value");
    assert!(rel(volume(&mut s), 14_875.0) < 1e-9);
}

/// Commands evaluated ahead (off the window thread) and then run for real take what was
/// evaluated: on a design whose states are past the shared cache's budget the second run
/// evaluated everything again, so an off-thread command cost twice its time.
#[test]
fn commands_evaluated_ahead_are_not_evaluated_again() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "w", "width": 30, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[10, 0, 10]], "distance": 1}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 20, "corner": [2, 2, 0], "operation": "cut"}));
    let commands = vec![("parameters.change".to_string(), json!({"name": "w", "expression": "50 mm"}))];
    let evaluated = s.ahead().evaluate(&commands).unwrap();
    // The shared cache dropped those results (as it does past its budget).
    s.model.cache = Default::default();
    let mut unprimed = s.scratch();
    s.prime(&evaluated);
    let r = run(&mut s, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
    s.unprime();
    assert_eq!((&r["recomputed"], &r["restored"]), (&json!(0), &json!(3)), "every feature taken from the evaluation ahead: {r}");
    let r = run(&mut unprimed, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
    assert_eq!(r["recomputed"], 3, "without it, all evaluated again: {r}");
    for (a, b) in s.model.state().bodies.iter().zip(&unprimed.model.state().bodies) {
        assert_eq!(a.mesh().bounds(), b.mesh().bounds());
    }
    // Inputs that differ from those evaluated ahead are evaluated, as usual.
    s.model.cache = Default::default();
    s.prime(&evaluated);
    let r = run(&mut s, "parameters.change", json!({"name": "w", "expression": "60 mm"}));
    s.unprime();
    assert_eq!(r["recomputed"], 3, "{r}");
    assert!((s.model.state().body("Block").unwrap().mesh().bounds().max.x - 60.0).abs() < 1e-9);
}

/// A run of edits that leave the design to the last of them (`Session::set_defer_edit_refreshes`,
/// as a window's batch runs them) evaluates it once, and takes what evaluating the same run ahead
/// made; the last edit fails when an earlier one left its feature failing, and names it.
#[test]
fn a_run_of_deferred_edits_evaluates_the_design_once() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new_body", "body_name": "B"}));
    let ids: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    let [a, b] = ids[..] else { panic!("two boxes: {ids:?}") };
    let edit = |id: u64, h: &str| ("timeline.edit".to_string(), json!({"feature": id, "set": {"height": h}}));
    let commands = vec![edit(a, "20"), edit(b, "30")];
    let evaluated = s.ahead().evaluate(&commands).unwrap();
    let mut unprimed = s.scratch();
    s.model.cache = Default::default();
    s.prime(&evaluated);
    s.set_defer_edit_refreshes(true);
    let r = run(&mut s, "timeline.edit", commands[0].1.clone());
    assert_eq!(r["recomputed"], 0, "left for the last edit: {r}");
    s.set_defer_edit_refreshes(false);
    let r = run(&mut s, "timeline.edit", commands[1].1.clone());
    s.unprime();
    assert_eq!((&r["recomputed"], &r["restored"]), (&json!(0), &json!(2)), "both boxes from the evaluation ahead: {r}");
    // One by one, as before: the same bodies.
    run(&mut unprimed, "timeline.edit", commands[0].1.clone());
    run(&mut unprimed, "timeline.edit", commands[1].1.clone());
    for (x, y) in s.model.state().bodies.iter().zip(&unprimed.model.state().bodies) {
        assert_eq!((&x.name, x.mesh().bounds()), (&y.name, y.mesh().bounds()));
    }
    assert!((s.model.state().body("B").unwrap().mesh().bounds().max.z - 30.0).abs() < 1e-9);
    // A box of no height fails: the edit after it, evaluating the run, fails for it.
    s.set_defer_edit_refreshes(true);
    let r = s.execute("timeline.edit", &json!({"feature": a, "set": {"height": "0"}}));
    assert!(r.is_ok(), "an edit left for later is not evaluated: {r:?}");
    s.set_defer_edit_refreshes(false);
    let r = s.execute("timeline.edit", &json!({"feature": b, "set": {"height": "35"}}));
    let name = s.doc.feature(a).map(|f| f.name.clone()).unwrap_or_default();
    assert!(r.as_ref().is_err_and(|e| e.to_string().contains(&name)), "{r:?}");
    // Any other command evaluates what an edit left first.
    s.set_defer_edit_refreshes(true);
    run(&mut s, "timeline.edit", json!({"feature": a, "set": {"height": "15"}}));
    s.set_defer_edit_refreshes(false);
    run(&mut s, "select.clear", json!({}));
    assert!((s.model.state().body("A").unwrap().mesh().bounds().max.z - 15.0).abs() < 1e-9);
}

/// A hole's `direction: null` in a run of deferred edits (#26506) looks for the face at its
/// position in the design with the edits before it, as one by one: a plate raised past the
/// hole's position leaves no face there, not the face the design had before the run.
#[test]
fn a_null_hole_direction_in_a_deferred_run_reads_the_design_after_the_edits_before_it() {
    for deferred in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
        let plate = s.doc.features[0].id;
        run(
            &mut s,
            "solid.hole",
            json!({"position": [30, 20, 10], "diameter": 4, "direction": [0.25881904510252074, 0.0, -0.9659258262890683], "name": "Tilted"}),
        );
        s.set_defer_edit_refreshes(deferred);
        run(&mut s, "timeline.edit", json!({"feature": plate, "set": {"height": "20"}}));
        let r = s.execute("timeline.edit", &json!({"feature": "Tilted", "set": {"direction": null}}));
        s.set_defer_edit_refreshes(false);
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("no face at the hole's position")), "deferred {deferred}: {r:?}");
    }
}

#[test]
fn adopting_a_computed_component_keeps_its_warm_world_geometry() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
    let mut computed = s.scratch();
    run(&mut computed, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[30,0,0]}));
    let prepared = computed.world_state().unwrap();
    for b in &prepared.bodies {
        let _ = b.mesh();
    }
    s.accept_computed(computed).unwrap();
    assert!(std::sync::Arc::ptr_eq(&prepared, &s.world_state().unwrap()));
    s.invalidate_view(100);
    assert!(std::sync::Arc::ptr_eq(&prepared, &s.world_state().unwrap()));
}

/// Every file command checked the size with the metadata and then read to the end. A character
/// device reports a length of 0, so the cap passed and the read never finished; a FIFO blocked
/// the calling thread, which over the control channel is the thread drawing the window.
#[cfg(unix)]
#[test]
fn special_files_are_refused_by_every_file_command() {
    let mut s = Session::default();
    for cmd in ["doc.open", "parameters.import"] {
        let r = s.execute(cmd, &json!({"path": "/dev/zero"}));
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("not a regular file")), "{cmd}: {r:?}");
    }
    // The commands that check the extension first need a special file with the right name.
    let dir = std::env::temp_dir().join(format!("solidcraft-special-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    for (cmd, name) in [("file.insert_step", "x.step"), ("file.insert_mesh", "x.3mf"), ("sketch.insert_dxf", "x.dxf")] {
        let p = dir.join(name);
        let _ = std::fs::remove_file(&p);
        if !std::process::Command::new("mkfifo").arg(&p).status().map(|st| st.success()).unwrap_or(false) {
            continue;
        }
        let r = s.execute(cmd, &json!({"path": p.to_string_lossy()}));
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("not a regular file")), "{cmd}: {r:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A cut targeted at one body leaves a non-target body alone, even one the tool covers completely (#260).
#[test]
fn targeted_cut_keeps_a_covered_body_that_is_not_a_target() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "Frame"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new_body", "body_name": "Other"}));
    // Exactly Other's extent; it does not touch Frame.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "cut", "targets": ["Frame"]}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["Frame", "Other"]);
    assert!(rel(volume(&mut s), 2000.0) < 1e-6);
}

/// A frame's opening cut over a separate mesh body that sits in it: the mesh survives (#260).
#[test]
fn targeted_cut_keeps_an_overlapping_body_that_is_not_a_target() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 5, "operation": "new_body", "body_name": "Frame"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 1, "corner": [10, 10, 2], "operation": "new_body", "body_name": "Mesh"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 5, "corner": [10, 10, 0], "operation": "cut", "targets": ["Frame"]}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["Frame", "Mesh"]);
    assert!(rel(volume(&mut s), 50.0 * 50.0 * 5.0 - 30.0 * 30.0 * 5.0 + 900.0) < 1e-6);
}

/// A join with explicit `targets` merges into those bodies only; a touched non-target stays (#259).
#[test]
fn join_with_targets_leaves_other_touched_bodies_alone() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [10, 0, 0], "operation": "new_body", "body_name": "B"}));
    // Straddles the face between A and B; only A is a target.
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [8, 3, 3], "operation": "join", "targets": ["A"]}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["A", "B"], "B is not a target and must stay a body");
    let b = run(&mut s, "inspect.measure", json!({"bodies": ["B"]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(b, 1000.0) < 1e-6, "B is unchanged: {b}");
    // A gains the half of the tool outside it.
    let a = run(&mut s, "inspect.measure", json!({"bodies": ["A"]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(a, 1032.0) < 1e-6, "A: {a}");
}

/// Deleting a sketch takes its extrude with it; a later combine that names the extrude's body must
/// not be left failing silently: it is deleted too, or the reply reports it (#267).
#[test]
fn deleting_a_sketch_leaves_no_silently_failing_feature() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": "10", "body_name": "P"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [18, 5, 0], "operation": "new_body", "body_name": "Q"}));
    run(&mut s, "solid.combine", json!({"target": "P", "tools": ["Q"], "name": "JoinPQ"}));
    let reply = run(&mut s, "timeline.delete", json!({"features": ["S"]}));
    if let Ok(join) = s.execute("timeline.inspect", &json!({"feature": "JoinPQ"})) {
        assert!(
            join["error"].is_null() || reply.to_string().contains("JoinPQ"),
            "JoinPQ now fails ({}) but the reply only says {reply}",
            join["error"]
        );
    }
}

#[test]
fn default_extrude_profiles_preserve_two_holes() {
    let mut sketch = Session::default();
    run(&mut sketch, "sketch.create", json!({"plane": "XY"}));
    run(&mut sketch, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    for x in [15, 45] {
        run(&mut sketch, "sketch.circle.center", json!({"center": [x, 20], "radius": 5}));
    }
    run(&mut sketch, "sketch.finish", json!({}));
    for (selection, expected) in [
        (None, (2400.0 - 50.0 * PI) * 5.0),
        (Some(json!([0])), (2400.0 - 50.0 * PI) * 5.0),
        (Some(json!("all")), 12000.0),
        (Some(json!([0, 1, 2])), 12000.0),
    ] {
        let mut s = Session::new((*sketch.doc).clone());
        let mut params = json!({"distance": 5});
        if let Some(selection) = selection {
            params["profiles"] = selection;
        }
        run(&mut s, "solid.extrude", params);
        let actual = volume(&mut s);
        assert!(rel(actual, expected) < 1e-4, "{actual} vs {expected}");
    }
}

#[test]
fn default_extrude_profiles_keep_even_depth_islands_and_separate_outlines() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    for (p0, p1) in [([0, 0], [30, 30]), ([5, 5], [25, 25]), ([10, 10], [20, 20]), ([40, 0], [50, 10])] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    assert_eq!(s.model.state().bodies.len(), 3);
    let expected = (900.0 - 400.0 + 100.0 + 100.0) * 5.0;
    let actual = volume(&mut s);
    assert!(rel(actual, expected) < 1e-6, "{actual} vs {expected}");
}

/// Four closed strips laid out as a # cross each other and close off a square in the middle that
/// lies inside none of them. A cut with `profiles` left out takes the strips and keeps the middle
/// (#19963); four separate cuts give the same block.
#[test]
fn default_extrude_profiles_leave_the_gap_overlapping_loops_enclose() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 3, "corner": [-5, -5, 0], "operation": "new_body", "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Strips"}));
    for points in [
        [[-6, 3], [6, 3], [6, 4], [-6, 4]],
        [[-6, -4], [6, -4], [6, -3], [-6, -3]],
        [[-4, -6], [-3, -6], [-3, 6], [-4, 6]],
        [[3, -6], [4, -6], [4, 6], [3, 6]],
    ] {
        run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
    }
    run(&mut s, "sketch.solve", json!({}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Strips", "distance": 5, "start_offset": -1, "operation": "cut", "targets": ["Block"]}));
    // The block, 300, less the strips inside it: four 10 x 1 x 3 bars less the four 1 x 1 x 3
    // crossings counted twice. The 6 x 6 middle, the four corners and the four edge pieces stay.
    let expected = 300.0 - (4.0 * 30.0 - 4.0 * 3.0);
    let actual = volume(&mut s);
    assert!(rel(actual, expected) < 1e-6, "{actual} vs {expected}");
}

/// The # of strips drawn on the top face of a block whose corner meets a strip's corner: the
/// face's projected edges end there too, but the gap among the strips is looked for among the
/// drawn loops alone, so the default pick still leaves it out: the strips, 4 x 12 less the four
/// 1 x 1 crossings, not the 6 x 6 gap with them (#19963, #33362).
#[test]
fn default_extrude_profiles_leave_the_gap_where_a_projected_corner_meets_a_strip() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 3, "corner": [6, 4, 0], "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [11, 9, 3]}, "name": "Strips", "project_edges": true}));
    for points in [
        [[-6, 3], [6, 3], [6, 4], [-6, 4]],
        [[-6, -4], [6, -4], [6, -3], [-6, -3]],
        [[-4, -6], [-3, -6], [-3, 6], [-4, 6]],
        [[3, -6], [4, -6], [4, 6], [3, 6]],
    ] {
        run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Strips", "distance": 1, "operation": "new", "body_name": "Grid", "name": "Grid"}));
    assert_eq!(timeline_errors(&s), Vec::<String>::new());
    let state = s.model.state();
    let grid = state.bodies.iter().find(|b| b.name == "Grid").unwrap();
    let v = solidcraft_kernel::measure(&grid.body).unwrap().volume;
    assert!(rel(v, 4.0 * 12.0 - 4.0) < 1e-6, "{v}");
}

/// A closed ellipse 40 x 20 with a round hole 6 across, extruded 5 mm with `profiles` left out,
/// saves the default pick, not the ellipse's whole boundaries (its loop repeats a curve id,
/// span by span), so it follows the sketch once the hole is deleted (#33362).
#[test]
fn default_extrude_profiles_on_an_ellipse_follow_a_deleted_hole() {
    let mut s = Session::default();
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Oval"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 10}));
    let hole = run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}))["curves"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Oval", "distance": 5, "name": "Disc"}));
    assert_eq!(saved_profiles(&s, "Disc"), solidcraft_doc::ProfileSel::DrawnMaterial);
    assert!(rel(volume(&mut s), PI * (200.0 - 9.0) * 5.0) < 1e-6);
    run(&mut s, "sketch.edit", json!({"sketch": sk}));
    let items: Vec<_> = hole.as_array().unwrap().iter().map(|id| json!({"type": "sketch_curve", "id": id})).collect();
    run(&mut s, "selection.delete", json!({"items": items}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(timeline_errors(&s), Vec::<String>::new());
    assert!(rel(volume(&mut s), PI * 200.0 * 5.0) < 1e-6);
}

/// The profiles an extrude saves when `profiles` is left out: the feature named `name`'s.
fn saved_profiles(s: &Session, name: &str) -> solidcraft_doc::ProfileSel {
    use solidcraft_doc::FeatureKind;
    match &s.doc.features.iter().find(|f| f.name == name).unwrap().kind {
        FeatureKind::Extrude { profiles, .. } => profiles.clone(),
        other => panic!("{name} is not an extrude: {other:?}"),
    }
}

/// A square 40 mm across with a round hole 10 mm across in its middle, extruded 5 mm as `Slab`
/// with `profiles` left out; the ids of the square's four lines.
fn holed_slab(s: &mut Session) -> (u64, Vec<serde_json::Value>) {
    let sk = run(s, "sketch.create", json!({"plane": "XY", "name": "Plate"}))["sketch"].as_u64().unwrap();
    let square = run(s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 40], [0, 40]], "closed": true}))["curves"].as_array().unwrap().clone();
    run(s, "sketch.circle.center", json!({"center": [20, 20], "radius": 5}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Plate", "distance": 5, "name": "Slab"}));
    (sk, square)
}

fn timeline_errors(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect()
}

/// An extrude made with `profiles` left out, from a square with a round hole, saves that default
/// as a rule worked out again from the sketch (`drawn_material`), not as the square's curve ids.
/// So it keeps building, hole kept, after the square is deleted and drawn again bigger with new
/// curves, and so does a cut after it (#33362). Before, the new curves bounded "no profile".
#[test]
fn default_extrude_profiles_follow_a_redrawn_outline() {
    let mut s = Session::default();
    let (sk, square) = holed_slab(&mut s);
    assert_eq!(saved_profiles(&s, "Slab"), solidcraft_doc::ProfileSel::DrawnMaterial);
    run(&mut s, "solid.cylinder", json!({"base": [5, 5, -1], "radius": 1, "height": 10, "operation": "cut", "name": "Pin"}));
    let hole = std::f64::consts::PI * 25.0;
    let pin = std::f64::consts::PI * 5.0;
    let expected = (1600.0 - hole) * 5.0 - pin;
    let actual = volume(&mut s);
    assert!(rel(actual, expected) < 1e-6, "{actual} vs {expected}");
    // Draw the square again, 10 mm wider, with new curves.
    run(&mut s, "sketch.edit", json!({"sketch": sk}));
    let items: Vec<_> = square.iter().map(|id| json!({"type": "sketch_curve", "id": id})).collect();
    run(&mut s, "selection.delete", json!({"items": items}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [50, 0], [50, 40], [0, 40]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(timeline_errors(&s), Vec::<String>::new());
    let expected = (2000.0 - hole) * 5.0 - pin;
    let actual = volume(&mut s);
    assert!(rel(actual, expected) < 1e-6, "redrawn: {actual} vs {expected}");
    // Saved and opened, the rule stays a rule.
    let dir = std::env::temp_dir().join(format!("solidcraft-drawn-material-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("slab.json");
    run(&mut s, "file.save", json!({"path": path.to_string_lossy()}));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(r#""drawn_material""#), "the saved design names the rule");
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(saved_profiles(&opened, "Slab"), solidcraft_doc::ProfileSel::DrawnMaterial);
    let actual = volume(&mut opened);
    assert!(rel(actual, expected) < 1e-6, "reopened: {actual} vs {expected}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The default pick follows a sketch whose outline is changed in part (a side replaced by two
/// lines, a roof 10 mm high), and fills the outline once its hole is deleted, as an extrude made
/// then takes every profile (#33362).
#[test]
fn default_extrude_profiles_follow_a_replaced_side_and_a_deleted_hole() {
    let mut s = Session::default();
    let (sk, square) = holed_slab(&mut s);
    let hole = std::f64::consts::PI * 25.0;
    run(&mut s, "sketch.edit", json!({"sketch": sk}));
    run(&mut s, "selection.delete", json!({"items": [{"type": "sketch_curve", "id": square[2]}]}));
    run(&mut s, "sketch.line", json!({"points": [[40, 40], [20, 50], [0, 40]]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(timeline_errors(&s), Vec::<String>::new());
    let expected = (1600.0 + 200.0 - hole) * 5.0;
    let actual = volume(&mut s);
    assert!(rel(actual, expected) < 1e-6, "roofed: {actual} vs {expected}");
    run(&mut s, "sketch.edit", json!({"sketch": sk}));
    let circle = s.doc.sketch(sk).unwrap().curves.iter().find(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Circle { .. })).unwrap().id.clone();
    run(&mut s, "selection.delete", json!({"items": [{"type": "sketch_curve", "id": circle}]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(timeline_errors(&s), Vec::<String>::new());
    let expected = (1600.0 + 200.0) * 5.0;
    let actual = volume(&mut s);
    assert!(rel(actual, expected) < 1e-6, "no hole: {actual} vs {expected}");
}

/// Where the default is every profile (no loop inside another) it is still saved as `all`, as
/// older releases read it, and a pick the caller gave is saved as that pick: its curves (#33362).
#[test]
fn default_extrude_profiles_stay_all_without_holes_and_picks_stay_picks() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plain"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 40], [0, 40]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plain", "distance": 5, "name": "Plain slab"}));
    assert_eq!(saved_profiles(&s, "Plain slab"), solidcraft_doc::ProfileSel::All);
    let mut s = Session::default();
    holed_slab(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 5, "start_offset": 10, "profiles": [{"point": [2, 2]}], "name": "Picked"}));
    assert!(matches!(saved_profiles(&s, "Picked"), solidcraft_doc::ProfileSel::Curves { .. }), "{:?}", saved_profiles(&s, "Picked"));
}

/// `{"type": "drawn_material"}` is held only by the features whose default it is, and not by a
/// thin extrude, whose wall's sides are named by the outline's curves as they are made: given to
/// a patch, or to a thin extrude, or brought to them by Timeline Edit, it is refused. With the
/// parameters checked strictly, an extrude and a redefinition take it (#33362).
#[test]
fn drawn_material_is_taken_only_where_it_is_the_default() {
    let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
    holed_slab(&mut s);
    let given = json!({"type": "drawn_material"});
    let refused = |r: crate::Result<Value>| r.is_err_and(|e| e.to_string().contains("drawn_material"));
    let thin = s.execute("solid.extrude", &json!({"sketch": "Plate", "distance": 5, "thin": true, "thickness": 1, "profiles": given}));
    assert!(refused(thin));
    assert!(refused(s.execute("surface.patch", &json!({"sketch": "Plate", "profiles": given}))));
    let extra = s.execute("solid.extrude", &json!({"sketch": "Plate", "distance": 5, "profiles": {"type": "drawn_material", "loops": []}}));
    assert!(extra.is_err());
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 5, "start_offset": 10, "profiles": given, "name": "Again"}));
    assert_eq!(saved_profiles(&s, "Again"), solidcraft_doc::ProfileSel::DrawnMaterial);
    let redefined = json!({"sketch": "Plate", "distance": 6, "start_offset": 10, "profiles": given});
    run(&mut s, "timeline.redefine", json!({"feature": "Again", "command": "solid.extrude", "params": redefined}));
    assert_eq!(saved_profiles(&s, "Again"), solidcraft_doc::ProfileSel::DrawnMaterial);
    // Timeline Edit can't bring it to a patch, or make an extrude that holds it thin.
    run(&mut s, "surface.patch", json!({"sketch": "Plate", "profiles": [{"point": [2, 2]}], "name": "Skin"}));
    assert!(refused(s.execute("timeline.edit", &json!({"feature": "Skin", "set": {"profiles": given}}))));
    let wall = json!({"curves": ["l1"], "thickness": "1", "outline": true});
    assert!(refused(s.execute("timeline.edit", &json!({"feature": "Slab", "set": {"thin": wall}}))));
    assert_eq!(saved_profiles(&s, "Slab"), solidcraft_doc::ProfileSel::DrawnMaterial);
    // Nor hide it in a mixed list, or in the profiles a thin wall along curves leaves unread.
    let mixed = json!({"type": "mixed", "picks": [given]});
    assert!(refused(s.execute("timeline.edit", &json!({"feature": "Again", "set": {"profiles": mixed}}))));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Plate", "distance": 5, "start_offset": 20, "thin": true, "thickness": 1, "curves": ["l1"], "name": "Fin"}),
    );
    assert!(refused(s.execute("timeline.edit", &json!({"feature": "Fin", "set": {"profiles": mixed}}))));
    assert!(refused(s.execute("timeline.edit", &json!({"feature": "Fin", "set": {"profiles": given}}))));
}

/// On a face sketch, whose projected edges outline the face around the drawing, the default pick
/// names the same regions for an editor and a preview (`profile_selection_indices`) as the
/// feature builds (`select_profiles`): with a hole, the drawn plate less it; once the hole is
/// deleted, the drawn plate, not the face around it. Also on a face 45 long, whose projected edge
/// cuts across the plate (not the hole), so no curve list names the plate's pieces: the hole stays
/// open (#33362).
#[test]
fn the_default_pick_names_the_regions_it_builds_on_a_face_sketch() {
    for length in [60.0, 45.0] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": length, "width": 40, "height": 20}));
        let face = json!({"face": [length / 2.0, 20, 20]});
        let sk = run(&mut s, "sketch.create", json!({"plane": face, "name": "Top", "project_edges": true}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 30]}));
        let hole = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 15], "p1": [40, 25]}))["created"]["curves"].clone();
        run(&mut s, "sketch.finish", json!({}));
        let areas = |s: &Session| {
            let st = s.model.state();
            let ss = st.sketch(sk).unwrap();
            let sel = solidcraft_doc::ProfileSel::DrawnMaterial;
            let named: f64 = solidcraft_doc::profile_selection_indices(ss, &sel).unwrap().iter().map(|i| ss.profiles[*i].area).sum();
            let built: f64 = solidcraft_doc::select_profiles(ss, &sel).unwrap().iter().map(|r| r.area()).sum();
            (named, built)
        };
        let (named, built) = areas(&s);
        assert!((named - 600.0).abs() < 1e-6 && (built - 600.0).abs() < 1e-6, "{length}, with the hole: named {named}, built {built}");
        run(&mut s, "sketch.edit", json!({"sketch": sk}));
        let items: Vec<_> = hole.as_array().unwrap().iter().map(|id| json!({"type": "sketch_curve", "id": id})).collect();
        run(&mut s, "selection.delete", json!({"items": items}));
        run(&mut s, "sketch.finish", json!({}));
        let (named, built) = areas(&s);
        assert!((named - 800.0).abs() < 1e-6 && (built - 800.0).abs() < 1e-6, "{length}, without it: named {named}, built {built}");
    }
}

/// A default pick saved on a 60-long face, whose projected edges stay clear of the drawn plate, is
/// rebuilt once the box is 45 long and its projected edge cuts the plate: the plate's pieces build
/// with the hole still open (#33362).
#[test]
fn the_default_pick_keeps_its_hole_once_a_projected_edge_cuts_the_plate() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "name": "Base"}));
    let sk = run(&mut s, "sketch.create", json!({"plane": {"face": [30, 20, 20]}, "name": "Top", "project_edges": true}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 30]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 15], "p1": [40, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Top", "distance": 5, "name": "Slab"}));
    assert_eq!(saved_profiles(&s, "Slab"), solidcraft_doc::ProfileSel::DrawnMaterial);
    assert!(rel(volume(&mut s), 60.0 * 40.0 * 20.0 + 600.0 * 5.0) < 1e-6);
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"length": "45"}}));
    assert_eq!(timeline_errors(&s), Vec::<String>::new());
    let st = s.model.state();
    let ss = st.sketch(sk).unwrap();
    let named: f64 =
        solidcraft_doc::profile_selection_indices(ss, &solidcraft_doc::ProfileSel::DrawnMaterial).unwrap().iter().map(|i| ss.profiles[*i].area).sum();
    assert!((named - 600.0).abs() < 1e-6, "{named}");
    assert!(rel(volume(&mut s), 45.0 * 40.0 * 20.0 + 600.0 * 5.0) < 1e-6);
}

/// A sketch on a face with a hole in it, nothing drawn: the default takes the face, saved as the
/// face it projects (`linked_faces`), which keeps the face's name on the join, and is left as it
/// was (#33362).
#[test]
fn default_extrude_profiles_on_a_holed_face_keep_the_face_pick() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"base": [20, 20, -1], "radius": 5, "height": 20, "operation": "cut"}));
    let top = {
        let world = s.world_state().unwrap();
        let face = world.body("Block").unwrap().body.faces(0.01).unwrap().into_iter().find(|f| (f.centroid.z - 10.0).abs() < 1e-6).unwrap();
        json!({"body": "Block", "index": face.index, "face": [2.0, 2.0, 10.0]})
    };
    run(&mut s, "sketch.create", json!({"plane": top, "name": "Top"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Top", "distance": 5, "operation": "join", "name": "Riser"}));
    let saved = saved_profiles(&s, "Riser");
    assert!(matches!(saved, solidcraft_doc::ProfileSel::LinkedFaces { .. }), "{saved:?}");
    let expected = (1600.0 - std::f64::consts::PI * 25.0) * 15.0;
    let actual = volume(&mut s);
    assert!(rel(actual, expected) < 1e-6, "{actual} vs {expected}");
}

/// BUG-32: one extrude with two separate profiles joined to a body gives both caps one name;
/// painting the cap of one profile must leave the other cap alone.
#[test]
fn painting_one_cap_of_a_multi_profile_extrude_leaves_the_other_cap() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Base"}));
    let top = {
        let world = s.world_state().unwrap();
        let face = world.body("Base").unwrap().body.faces(0.01).unwrap().into_iter().find(|f| (f.centroid.z - 10.0).abs() < 1e-6).unwrap();
        json!({"body": "Base", "index": face.index, "face": [face.centroid.x, face.centroid.y, face.centroid.z]})
    };
    run(&mut s, "sketch.create", json!({"plane": top}));
    for (p0, p1) in [([10, 10], [30, 30]), ([60, 10], [80, 30])] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "join"}));
    run(&mut s, "appearance.assign", json!({"faces": [[20, 20, 15]], "color": "#ffff00"}));
    let st = s.world_state().unwrap();
    let body = &st.bodies[0];
    // Both caps share one face name; only the picked one is painted.
    let painted: Vec<usize> = s.doc.face_colors(body).into_iter().map(|(i, _)| i).collect();
    assert_eq!(painted.len(), 1, "the other cap was painted too: {painted:?}");
}

/// A painted face that a later cut parts into pieces that share no edge keeps its colour on
/// every piece: paint the top of a box, then cut a slot right across it.
#[test]
fn a_slot_cut_across_a_painted_top_leaves_both_halves_painted() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Base"}));
    run(&mut s, "appearance.assign", json!({"faces": [[20, 20, 10]], "color": "#ffff00"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [45, -1, 5], "length": 10, "width": 42, "height": 10, "operation": "cut", "body_name": "Slot", "targets": ["Base"]}),
    );
    let st = s.world_state().unwrap();
    let body = st.body("Base").unwrap();
    let tops: Vec<usize> = body.body.faces(0.01).unwrap().into_iter().filter(|f| (f.centroid.z - 10.0).abs() < 1e-6).map(|f| f.index).collect();
    assert_eq!(tops.len(), 2, "the slot parts the top in two");
    let painted: Vec<usize> = s.doc.face_colors(body).into_iter().map(|(i, _)| i).collect();
    for top in tops {
        assert!(painted.contains(&top), "half {top} of the top lost its colour: painted {painted:?}");
    }
}

/// Nine 5 x 5 squares in a 3 x 3 grid, 3 apart, overlap their neighbours and together cover
/// [0, 11]². The centre cell [5, 6]² is bounded only by edges of the four squares beside the middle
/// one, none of which holds it, but the middle square [3, 8]² holds it, so it is no gap (#24857).
/// The extrude with `profiles` left out is the box [0, 11]² x 1: 121, with 6 faces.
#[test]
fn default_extrude_profiles_keep_a_cell_another_crossing_loop_holds() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    for x in [0, 3, 6] {
        for y in [0, 3, 6] {
            run(&mut s, "sketch.line", json!({"points": [[x, y], [x + 5, y], [x + 5, y + 5], [x, y + 5]], "closed": true}));
        }
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 1, "operation": "new", "body_name": "E"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let actual = m["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(actual, 121.0) < 1e-9, "{actual} vs 121");
    assert_eq!(m["total"]["faces"].as_u64(), Some(6), "{m}");
}

/// The face of `body` whose normal points along +x, as a plane pick.
fn side_face_pick(s: &Session, body: &str) -> Value {
    let world = s.world_state().unwrap();
    let b = world.body(body).unwrap();
    let face = b
        .body
        .faces(0.01)
        .unwrap()
        .into_iter()
        .filter(|f| f.plane_normal.is_some_and(|n| n.dot(cad_values::Vec3::X) > 0.999))
        .max_by(|a, b| a.centroid.x.total_cmp(&b.centroid.x))
        .unwrap();
    json!({"body": b.name, "index": face.index, "face": [face.centroid.x, face.centroid.y, face.centroid.z]})
}

#[test]
fn extruding_a_sketch_on_a_side_face_takes_the_whole_drawn_profile() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Base"}));
    let pick = side_face_pick(&s, "Base");
    let id = run(&mut s, "sketch.create", json!({"plane": pick, "name": "Side"}))["sketch"].as_u64().unwrap();
    // The rectangle straddles the top edge of the face, so the projected outline cuts it in two.
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 15], "p1": [20, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    for selection in [json!([1]), json!([2]), json!([{"point": [15, 17]}]), json!([{"point": [15, 22]}])] {
        let mut s2 = Session::new((*s.doc).clone());
        run(&mut s2, "solid.extrude", json!({"sketch": id, "distance": 5, "operation": "new", "body_name": "Rib", "profiles": selection.clone()}));
        let state = s2.model.state();
        let rib = state.bodies.iter().find(|b| b.name == "Rib").unwrap();
        let v = rib.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-2)).unwrap().measure().volume;
        assert!(rel(v, 500.0) < 1e-6, "{selection}: {v}");
    }
}

/// A pick on a region of a drawn profile that reference geometry bounds from inside (the rim of
/// a hole in the face) takes only that region: the rim is a real boundary of the material, and
/// the drawn outline around it is not cut by it (#5302).
#[test]
fn a_pick_bounded_by_a_projected_rim_takes_only_that_region() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Base"}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 10}));
    let id = run(&mut s, "sketch.create", json!({"plane": {"face": [20, 5, 20]}}))["sketch"].as_u64().unwrap();
    // The square around the hole: the hole's rim is projected into the sketch and bounds an
    // inner region of it, but does not cut the square.
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 5], "p1": [30, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    let mut s2 = Session::new((*s.doc).clone());
    run(&mut s2, "solid.extrude", json!({"sketch": id, "distance": 5, "operation": "new", "body_name": "Pad", "profiles": [{"point": [12, 7]}]}));
    let state = s2.model.state();
    let pad = state.bodies.iter().find(|b| b.name == "Pad").unwrap();
    let v = pad.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-2)).unwrap().measure().volume;
    // The square with the hole's rim cut out of it, not the whole square. The mesh measures the
    // round rim as a polygon, so the volume is a little under the analytic one.
    let want = (400.0 - PI * 25.0) * 5.0;
    assert!(rel(v, want) < 5e-3, "{v} vs {want}");
}

/// With `profiles` left out, the hole's projected rim inside the drawn square neither adds to nor
/// cuts what an extrude takes, as for `"all"` (#15521): the square builds solid over it, and a
/// drawn hole in the square stays open, whether or not the square's curves name its region
/// (#33362). A pick of the region around the rim still takes only that region (above).
#[test]
fn the_default_pick_is_what_was_drawn_around_a_projected_rim() {
    for drawn_hole in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Base"}));
        run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 10}));
        let id = run(&mut s, "sketch.create", json!({"plane": {"face": [20, 5, 20]}}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 5], "p1": [30, 25]}));
        if drawn_hole {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [11, 6], "p1": [14, 9]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": id, "distance": 5, "operation": "new", "body_name": "Pad", "name": "Pad"}));
        let material = if drawn_hole { 400.0 - 9.0 } else { 400.0 };
        let saved = saved_profiles(&s, "Pad");
        let expected = if drawn_hole { solidcraft_doc::ProfileSel::DrawnMaterial } else { solidcraft_doc::ProfileSel::All };
        assert_eq!(saved, expected);
        let state = s.model.state();
        let ss = state.sketch(id).unwrap();
        let built: f64 = solidcraft_doc::select_profiles(ss, &saved).unwrap().iter().map(|r| r.area()).sum();
        // The default pick names the regions it builds; `All` names every solved profile, the
        // face's projected outline among them, as it always has.
        let named: f64 = solidcraft_doc::profile_selection_indices(ss, &solidcraft_doc::ProfileSel::DrawnMaterial)
            .unwrap()
            .iter()
            .map(|i| ss.profiles[*i].area)
            .sum();
        assert!((built - material).abs() < 1e-6 && (named - material).abs() < 1e-6, "drawn hole {drawn_hole}: built {built}, named {named}");
        let pad = state.bodies.iter().find(|b| b.name == "Pad").unwrap();
        let v = solidcraft_kernel::measure(&pad.body).unwrap().volume;
        assert!(rel(v, material * 5.0) < 1e-6, "drawn hole {drawn_hole}: {v}");
    }
}

/// A circle drawn partly past the edge of the top face its sketch is on: the face's projected
/// outline cuts it into a lens on the face and a crescent past it. A pick that asks for exactly
/// its region, as the dialogs do, builds that region alone (#6724); a plain pick still takes the
/// whole drawn circle (#5302).
#[test]
fn an_exact_pick_of_a_region_cut_by_the_face_outline_takes_only_that_region() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Base"}));
    let id = run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 10]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [10, 0], "radius": 6}));
    run(&mut s, "sketch.finish", json!({}));
    // The two circles' lens, and the rest of the drawn circle past the face.
    let (r1, r2, d) = (10.0_f64, 6.0_f64, 10.0_f64);
    let lens = r1 * r1 * ((d * d + r1 * r1 - r2 * r2) / (2.0 * d * r1)).det_acos()
        + r2 * r2 * ((d * d + r2 * r2 - r1 * r1) / (2.0 * d * r2)).det_acos()
        - 0.5 * ((-d + r1 + r2) * (d + r1 - r2) * (d - r1 + r2) * (d + r1 + r2)).sqrt();
    let disc = PI * r2 * r2;
    let crescent = disc - lens;
    let state = s.model.state();
    let ss = state.sketch(id).unwrap();
    assert_eq!(ss.profiles.len(), 3, "the lens, the crescent past the face and the rest of the face");
    let at = |x: f64| ss.profiles.iter().position(|p| p.region.contains(cad_values::Vec2::new(x, 0.0))).unwrap();
    let (on_face, past_face) = (at(7.0), at(14.0));
    // The volume of the new body, and how many profiles its extrude is built from.
    let extrude = |extra: Value| -> (f64, usize) {
        let mut s2 = Session::new((*s.doc).clone());
        let mut p = json!({"sketch": id, "distance": 5, "operation": "new", "body_name": "Pad"});
        if let (Some(p), Value::Object(extra)) = (p.as_object_mut(), extra) {
            p.extend(extra);
        }
        run(&mut s2, "solid.extrude", p);
        let state = s2.model.state();
        let Some(solidcraft_doc::FeatureKind::Extrude { profiles, .. }) = s2.doc.features.last().map(|f| &f.kind) else { panic!("an extrude") };
        let count = solidcraft_doc::profile_selection_indices(state.sketch(id).unwrap(), profiles).unwrap().len();
        let v = state
            .bodies
            .iter()
            .filter(|b| b.name.starts_with("Pad"))
            .map(|b| b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-2)).unwrap().measure().volume)
            .sum();
        (v, count)
    };
    for (profiles, want, n) in [
        (json!([on_face]), lens, 1),
        (json!([past_face]), crescent, 1),
        (json!([{"point": [7, 0]}]), lens, 1),
        (json!([{"point": [14, 0]}]), crescent, 1),
        (json!([on_face, past_face]), disc, 2),
    ] {
        let (v, count) = extrude(json!({"profiles": profiles.clone(), "exact_regions": true}));
        assert!(rel(v, want * 5.0) < 5e-3, "{profiles}: {v} vs {}", want * 5.0);
        assert_eq!(count, n, "{profiles}");
    }
    // Without `exact_regions`, a pick on either piece takes the whole drawn circle (#5302).
    for profiles in [json!([on_face]), json!([{"point": [14, 0]}])] {
        let (v, count) = extrude(json!({"profiles": profiles.clone()}));
        assert!(rel(v, disc * 5.0) < 5e-3, "{profiles}: {v} vs {}", disc * 5.0);
        assert_eq!(count, 2, "{profiles}");
    }
}

/// An outline that folds back on itself for a few micrometres (an imported SVG's coast) extrudes
/// as one picked region as it does as the whole sketch (#22630): the fold's lobe, 6e-6 mm wide,
/// is no spur of the region's outline (two coincident edges the kernel's check refused) and no
/// region of its own.
#[test]
fn a_picked_region_whose_outline_folds_back_for_micrometres_extrudes() {
    let mut s = Session::default();
    let id = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    // The curves s193, s194 and s195 of the reporter's sketch, closed by two lines clear of them.
    for points in [
        json!([[-4.40374, -7.86433], [-4.52194, -7.73448], [-3.75452, -7.79009], [-3.6926, -7.70315]]),
        json!([[-3.6926, -7.70315], [-3.72686, -7.75118], [-3.68916, -7.45021], [-3.67333, -7.49464]]),
        json!([[-3.67333, -7.49464], [-3.78961, -7.16718], [-4.31691, -7.50127], [-4.44598, -7.18056]]),
    ] {
        run(&mut s, "sketch.spline.control_point", json!({"points": points}));
    }
    run(&mut s, "sketch.line", json!({"points": [[-4.44598, -7.18056], [-5.5, -7.5], [-4.40374, -7.86433]]}));
    run(&mut s, "sketch.finish", json!({}));
    let state = s.model.state();
    let ss = state.sketch(id).unwrap();
    assert_eq!(ss.profiles.len(), 1, "{:?}", ss.profiles.iter().map(|p| p.area).collect::<Vec<_>>());
    let area = ss.profiles[0].area;
    for profiles in [json!([{"point": [-4.46, -7.53]}]), json!("all")] {
        let mut s2 = Session::new((*s.doc).clone());
        let p = json!({"sketch": id, "distance": 10, "operation": "new", "body_name": "Coast", "profiles": profiles.clone(), "exact_regions": true});
        run(&mut s2, "solid.extrude", p);
        let state = s2.model.state();
        let body = state.bodies.iter().find(|b| b.name == "Coast").expect("the extruded body");
        let v = body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
        assert!(rel(v, area * 10.0) < 1e-3, "{profiles}: {v} vs {}", area * 10.0);
    }
}

/// A ring (circles of radius 124 and 120) with 40 teeth by a circular pattern, each tooth a 6 x 30
/// rectangle from radius 90 to 120 whose outer side touches the inner circle at its middle
/// (tangency-labs/solidcore#3448). The outer side's ends lie just outside the circle, so two
/// slivers lie between each tooth and the ring, and the ring and a tooth touch only at points: at
/// the tooth's outer corners and where its side touches the circle. Picked together, every tooth
/// gives the same two bodies, the ring and the tooth. Before, the corner where the side touches
/// the circle was passed as the rounding of the tangents fell: for 24 of the 40 teeth the merged
/// outline joined the ring and the tooth at the touching points, and 12 of those failed to
/// extrude (SMLib status 1001 or 1005) while the others built one body.
///
/// A sliver is the strip between the line at 120 and the circle over a half side of 3:
/// s = 3 * 120 - (1.5 * sqrt(120² - 9) + 120²/2 * asin(3/120)). The ring is the annulus less
/// the 80 slivers, a tooth its rectangle less its two.
#[test]
fn every_pattern_tooth_touching_a_ring_at_points_extrudes_beside_it() {
    let mut s = Session::default();
    let id = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 124}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 120}));
    run(&mut s, "sketch.rectangle.three_point", json!({"p0": [-3, 90], "p1": [3, 90], "p2": [3, 120]}));
    run(&mut s, "sketch.pattern.circular", json!({"entities": ["l1", "l2", "l3", "l4"], "center": [0, 0], "count": 40}));
    run(&mut s, "sketch.finish", json!({}));
    let sliver = 3.0 * 120.0 - (1.5 * (120.0f64 * 120.0 - 9.0).sqrt() + 7200.0 * (3.0f64 / 120.0).det_asin());
    let ring_area = PI * (124.0 * 124.0 - 120.0 * 120.0) - 80.0 * sliver;
    let tooth_area = 180.0 - 2.0 * sliver;
    let state = s.model.state();
    let ss = state.sketch(id).unwrap();
    let with_area = |a: f64| (0..ss.profiles.len()).filter(|&i| rel(ss.profiles[i].area, a) < 1e-9).collect::<Vec<_>>();
    let ring = with_area(ring_area);
    let teeth = with_area(tooth_area);
    assert_eq!((ring.len(), teeth.len(), with_area(sliver).len()), (1, 40, 80), "{:?}", ss.profiles.iter().map(|p| p.area).collect::<Vec<_>>());
    // The ring's walls: the outer cylinder, and per tooth its two sides and outer side and the
    // arc to the next tooth; with the caps 163 faces, 322 vertices, 483 edges. A tooth is a
    // four-sided prism (its two arcs on one circle are one wall).
    let ring_body = (163, 483, 322, 6.0 * ring_area);
    let tooth_body = (6, 12, 8, 6.0 * tooth_area);
    for &k in &teeth {
        let mut s2 = Session::new((*s.doc).clone());
        let p = json!({"sketch": id, "distance": 6, "operation": "new", "profiles": [ring[0], k], "exact_regions": true});
        let reply = s2.execute("solid.extrude", &p);
        assert!(reply.is_ok(), "profile {k}: {reply:?}");
        let state = s2.model.state();
        let mut got: Vec<(usize, usize, usize, f64)> =
            state.bodies.iter().map(|b| (b.body.face_count(), b.body.edge_count(), b.body.vertex_count(), b.body.volume_at(1e-8).unwrap())).collect();
        got.sort_by_key(|g| g.0);
        assert_eq!(got.len(), 2, "profile {k}: {got:?}");
        for (g, want) in got.iter().zip([tooth_body, ring_body]) {
            assert_eq!((g.0, g.1, g.2), (want.0, want.1, want.2), "profile {k}: {got:?}");
            assert!(rel(g.3, want.3) < 1e-9, "profile {k}: {} mm³ against {} mm³", g.3, want.3);
        }
    }
}

/// An explicit pick of a drawn hole still fills only that hole (#5176).
#[test]
fn an_explicit_pick_of_a_drawn_hole_fills_only_that_hole() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 20], "radius": 5, "id": "ring"}));
    run(&mut s, "sketch.finish", json!({}));
    let ring = s.model.state().sketches[0].profiles.iter().position(|p| p.outer_curves == ["ring"]).unwrap();
    run(&mut s, "solid.extrude", json!({"distance": 5, "profiles": [ring]}));
    assert!(rel(volume(&mut s), 25.0 * PI * 5.0) < 1e-4, "the hole alone: {}", volume(&mut s));
}

/// Every body a multi-profile `new` extrude creates carries its `body_name`, not a generic BodyN (#266).
#[test]
fn multi_profile_extrude_names_every_body_after_body_name() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "R"}));
    for x in [0, 10, 20] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 5, 30]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10", "operation": "new_body", "body_name": "Ribs"}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert!(names.iter().all(|n| n.starts_with("Ribs")), "{names:?}");
    assert!(rel(volume(&mut s), 4500.0) < 1e-6);
}

/// Renaming one pattern copy leaves the other copies' names alone (#265).
#[test]
fn renaming_a_pattern_copy_keeps_the_other_copies_names() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "X"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["X"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    run(&mut s, "body.rename", json!({"body": "X (2)", "name": "Second"}));
    let third = run(&mut s, "inspect.measure", json!({"bodies": ["X (3)"]}));
    assert_eq!(third["bodies"][0]["bbox"]["min"][0].as_f64().map(f64::round), Some(40.0), "X (3) is still the copy at x = 40: {third}");
    run(&mut s, "body.rename", json!({"body": "X (3)", "name": "Third"}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["X", "Second", "Third"]);
}

/// Three solids in one STEP file that carry the same label: the file written for three boxes, each
/// named `X`.
fn step_three_solids_labelled_x(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::default();
    for (i, label) in ["Aa", "Bb", "Cc"].iter().enumerate() {
        let corner = [30.0 * i as f64, 0.0, 0.0];
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner, "operation": "new_body", "body_name": label}));
    }
    let p = dir.join("Three.step");
    run(&mut s, "file.export", json!({"path": p.to_string_lossy()}));
    let mut text = std::fs::read_to_string(&p).unwrap();
    for label in ["Aa", "Bb", "Cc"] {
        assert!(text.contains(&format!("MANIFOLD_SOLID_BREP('{label}'")), "the file names its solids: {label}");
        text = text.replace(&format!("MANIFOLD_SOLID_BREP('{label}'"), "MANIFOLD_SOLID_BREP('X'");
    }
    std::fs::write(&p, text).unwrap();
    p
}

/// Renaming one of several imported bodies that share a label leaves the names of the others alone:
/// the model lists them as `X`, `X (2)`, `X (3)`, and `X (3)` is still there after `X (2)` is renamed.
#[test]
fn renaming_an_imported_body_keeps_the_names_of_its_duplicates() {
    let p = step_three_solids_labelled_x("duplicate-labels");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": p.to_string_lossy()}));
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&s), ["X", "X (2)", "X (3)"]);
    let x_of =
        |s: &mut Session, body: &str| run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["bbox"]["min"][0].as_f64().map(f64::round);
    assert_eq!(x_of(&mut s, "X (3)"), Some(60.0));
    run(&mut s, "body.rename", json!({"body": "X (2)", "name": "Second"}));
    assert_eq!(names(&s), ["X", "Second", "X (3)"]);
    assert_eq!(x_of(&mut s, "X (3)"), Some(60.0), "X (3) is still the solid at x = 60");
    run(&mut s, "body.rename", json!({"body": "X (3)", "name": "Third"}));
    assert_eq!(names(&s), ["X", "Second", "Third"]);
    assert_eq!(x_of(&mut s, "Third"), Some(60.0));
    // The names survive a rebuild and a reopen of the saved design.
    let design = p.with_file_name("Three.solidcraft");
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
    let mut r = Session::default();
    run(&mut r, "doc.open", json!({"path": design.to_string_lossy()}));
    assert_eq!(names(&r), ["X", "Second", "Third"]);
}

/// The same when the first of the three is renamed: `X (2)` and `X (3)` do not slide down to `X` and
/// `X (2)`, and what is set on one of them (a material) stays with it.
#[test]
fn renaming_the_first_imported_duplicate_keeps_the_numbers_of_the_others() {
    let p = step_three_solids_labelled_x("duplicate-labels-first");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": p.to_string_lossy()}));
    run(&mut s, "material.assign", json!({"bodies": ["X (3)"], "material": "Steel"}));
    run(&mut s, "body.rename", json!({"body": "X", "name": "First"}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["First", "X (2)", "X (3)"]);
    assert!(s.doc.materials.contains_key("X (3)"), "the material is still on X (3): {:?}", s.doc.materials.keys().collect::<Vec<_>>());
}

/// Parameters that work are listed in the command's params doc, which is all agents see (#271).
#[test]
fn params_docs_list_working_parameters() {
    let mut s = Session::default();
    let cmds = run(&mut s, "engine.commands", json!({}));
    let params =
        |id: &str| cmds.as_array().unwrap().iter().find(|c| c["id"] == id).and_then(|c| c["params"].as_str()).unwrap_or_default().to_string();
    // Both work today: a named base flange, and a loft cut limited to its targets.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [50, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "A", "body_name": "Panel A"}));
    assert!(s.model.state().body("Panel A").is_some());
    assert!(params("sheet.flange").contains("body_name"), "sheet.flange: {}", params("sheet.flange"));
    assert!(params("solid.loft").contains("targets"), "solid.loft: {}", params("solid.loft"));
}

/// Every body-creating feature documents the keys `add_feature` reads for all of them (`name`,
/// `body_name`), and those that take `targets` say so (#271). Every feature command whose contract
/// takes `body_names` or `all_bodies_touched` names it in its note (`feature_common_doc!`).
#[test]
fn feature_params_docs_list_shared_keys() {
    let mut s = Session::default();
    let cmds = run(&mut s, "engine.commands", json!({}));
    let params =
        |id: &str| cmds.as_array().unwrap().iter().find(|c| c["id"] == id).and_then(|c| c["params"].as_str()).unwrap_or_default().to_string();
    let with_targets = ["solid.extrude", "solid.revolve", "solid.sweep", "solid.loft", "solid.pipe", "solid.coil"];
    let without_targets = ["solid.box", "solid.cylinder", "solid.sphere", "solid.torus", "solid.cone", "sheet.flange"];
    for id in with_targets.iter().chain(&without_targets) {
        let doc = params(id);
        assert!(doc.contains("name?") && doc.contains("body_name?"), "{id}: {doc}");
    }
    for id in with_targets {
        assert!(params(id).contains("targets?"), "{id}: {}", params(id));
    }

    // The options the shared contract types give many feature commands. `participants` is left
    // out on purpose: the engine writes it itself when a feature is redefined, and a description
    // would invite programs to set it.
    const SHARED: [&str; 2] = ["body_names", "all_bodies_touched"];
    // Only these six families for now; commands of other families that take the same options
    // (body, mesh, parts…) are not checked yet.
    const FAMILIES: [&str; 6] = ["solid.", "surface.", "sheet.", "construct.", "frame.", "plastic."];
    // `key?:` or `key:`, not part of a longer word.
    let names = |doc: &str, key: &str| {
        doc.match_indices(key).any(|(i, _)| {
            let before = doc[..i].chars().next_back();
            let after = doc[i + key.len()..].chars().next();
            !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') && matches!(after, Some('?' | ':'))
        })
    };
    let (mut missing, mut extra) = (Vec::new(), Vec::new());
    for c in crate::cmd::command_specs() {
        if !FAMILIES.iter().any(|f| c.id.starts_with(f)) {
            continue;
        }
        let Some(contract) = c.contract else { continue };
        let keys = contract.allowed_keys();
        for key in SHARED {
            if keys.contains(key) && !names(c.params, key) {
                missing.push(format!("{} ({key})", c.id));
            }
        }
        // The shared text describes `name` and `body_name` too: a note names none of these four
        // unless the contract takes it.
        for key in SHARED.iter().chain(&["name", "body_name"]) {
            if !keys.contains(*key) && names(c.params, key) {
                extra.push(format!("{} ({key})", c.id));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "{} note(s) do not name an option the contract takes (add `feature_common_doc!()`): {}",
        missing.len(),
        missing.join(", ")
    );
    assert!(extra.is_empty(), "{} note(s) name an option the contract does not take: {}", extra.len(), extra.join(", "));
}

#[test]
fn a_pattern_repeats_a_fillet_on_the_edges_it_found() {
    // #219: a filleted pocket patterned along the plate, its height from a parameter. A taller
    // pocket moves its far corner edges away from the points picked for the fillet; the pattern
    // repeats the edges the fillet found (by name), not those points.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "14", "unit": ""}));
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "(419.1 mm - 3.175 mm - (n - 1) * 3.175 mm) / n", "unit": "mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [150, 422.275]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 19.05, "name": "Plate"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 19.05, "name": "PocketPlane"}));
    run(&mut s, "sketch.create", json!({"plane": "PocketPlane"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [3.175, 3.175], "p1": [146.825, 29.9357]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "horizontal", "value": "3.175"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "vertical", "value": "3.175"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": "143.65"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l4"], "type": "length", "value": "h"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 12.7, "direction": "negative", "operation": "cut", "name": "Pocket"}));
    run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[3.175, 3.175, 12.700000000000001], [146.825, 3.175, 12.700000000000001], [146.825, 29.9357, 12.700000000000001], [3.175, 29.9357, 12.700000000000001]], "radius": 3.2}),
    );
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Pocket", "Fillet1"], "dir1": [0, 1, 0], "count1": "n", "spacing1": "h + 3.175 mm"}),
    );
    let r = run(&mut s, "parameters.change", json!({"name": "n", "expression": "10"}));
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
    let (n, h) = (10.0, (419.1 - 3.175 - 9.0 * 3.175) / 10.0);
    let pocket = 143.65 * h * 12.7 - 4.0 * (1.0 - PI / 4.0) * 3.2 * 3.2 * 12.7;
    let expect = 150.0 * 422.275 * 19.05 - n * pocket;
    assert!(rel(volume(&mut s), expect) < 1e-5, "{} vs {expect}", volume(&mut s));
}

/// A body renamed after a join: the next new body does not take the name the rename freed
/// (#4957). The join changed the body, so the rename is followed by a full evaluation of the
/// design; the numbers the design handed out must not go back with it, or a script that names
/// a body finds another one.
#[test]
fn a_renamed_body_keeps_its_number_from_the_next_body() {
    for join in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new"}));
        if join {
            // A second box joined to the first: the join changes the body, so the rename
            // cannot be followed without evaluating the design again.
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [15, 10]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "join"}));
        }
        run(&mut s, "body.rename", json!({"body": "Body1", "name": "First"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [30, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new"}));
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names, ["First", "Body2"], "with a join: {join}");
    }
}

/// A copy added by raising the count after a rename takes the next number, not the freed one (#372).
#[test]
fn raising_a_pattern_count_after_a_rename_numbers_the_new_copy_after_the_others() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "X"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["X"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "name": "Pat"}));
    run(&mut s, "body.rename", json!({"body": "X (2)", "name": "Second"}));
    run(&mut s, "timeline.edit", json!({"feature": "Pat", "set": {"pattern": {"count1": "4"}}}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["X", "Second", "X (3)", "X (4)"]);
    let fourth = run(&mut s, "inspect.measure", json!({"bodies": ["X (4)"]}));
    assert_eq!(fourth["bodies"][0]["bbox"]["min"][0].as_f64().map(f64::round), Some(60.0), "{fourth}");
}

/// A profile added to the sketch after a named multi-profile extrude is named after `body_name`
/// too (#373).
#[test]
fn a_profile_added_later_is_named_after_body_name() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "R"}));
    for x in [0, 10, 20] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 5, 30]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "R", "distance": "10", "operation": "new_body", "body_name": "Ribs"}));
    run(&mut s, "sketch.edit", json!({"sketch": "R"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 0], "p1": [35, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["Ribs", "Ribs (2)", "Ribs (3)", "Ribs (4)"]);
}

/// A multi-profile extrude given one `body_name` is built once: the numbered names it stores on
/// the feature after it is evaluated are the ones its bodies already have, so the refresh at the
/// end of the command rebuilds (and checks) nothing again. Before, every such extrude from a
/// script or an agent was built and its bodies checked twice. The names stay `Peg`, `Peg (2)`…
#[test]
fn a_named_multi_profile_extrude_is_built_once() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pegs"}));
    for i in 0..64 {
        let (x, y) = (f64::from(i % 8) * 6.0, f64::from(i / 8) * 6.0);
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, y], "p1": [x + 2.0, y + 2.0]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "solid.extrude", json!({"sketch": "Pegs", "distance": "1", "profiles": "all", "operation": "new_body", "body_name": "Peg"}));
    assert_eq!(s.model.last_recomputed, 0, "the refresh after the extrude built features again");
    let mut expected = vec!["Peg".to_string()];
    expected.extend((2..=64).map(|k| format!("Peg ({k})")));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, expected);
    assert_eq!(r["created_bodies"], json!(expected), "{r}");
    // stored on the feature, and an evaluation from scratch gives the same names
    let stored = s.doc.features.iter().find(|f| f.body_names.first().is_some_and(|n| n == "Peg")).map(|f| f.body_names.clone());
    assert_eq!(stored, Some(expected.clone()));
    s.model = solidcraft_doc::Model::new();
    s.refresh();
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, expected);
}

/// The reply names the bodies the feature created, apart from the ones already there (#374).
#[test]
fn extrude_reply_lists_the_bodies_it_created() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 50, 0], "operation": "new_body", "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "R"}));
    for x in [0, 10, 20] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 5, 30]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "solid.extrude", json!({"sketch": "R", "distance": "10", "operation": "new_body", "body_name": "Ribs"}));
    assert_eq!(r["created_bodies"], json!(["Ribs", "Ribs (2)", "Ribs (3)"]), "{r}");
}

/// A design saved before format 14 with fewer stored body names than bodies (#373) opens and
/// evaluates: the first body takes its stored name, and every body has a name of its own. (The
/// names the others had when it was saved are not promised.)
#[test]
fn a_design_saved_before_format_14_with_fewer_body_names_opens_and_names_every_body() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "R"}));
    for x in [0, 10, 20] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 5, 30]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "R", "distance": "10", "operation": "new_body", "body_name": "Ribs"}));
    let mut legacy: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    legacy["format"] = json!("solidcraft/13");
    let extrude = legacy["features"].as_array_mut().unwrap().iter_mut().find(|f| f["type"] == "extrude").unwrap();
    extrude["body_names"] = json!(["Ribs"]);
    let dir = std::env::temp_dir().join(format!("solidcraft-373-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let design = dir.join("ribs.solidcraft");
    std::fs::write(&design, legacy.to_string()).unwrap();
    let mut old = Session::default();
    run(&mut old, "doc.open", json!({"path": design.to_string_lossy()}));
    assert!(old.model.results.iter().all(|r| r.error.is_none()), "{:?}", old.model.results);
    let names: Vec<String> = old.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!((names.len(), names.first().map(String::as_str)), (3, Some("Ribs")), "{names:?}");
    assert_eq!(names.iter().collect::<std::collections::BTreeSet<_>>().len(), 3, "{names:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// R21 on the bottom front edge of a 50 x 50 x 20 block overflows the 20 mm front face (its circle
/// about (y, z) = (21, 21) reaches the top only at y = 21 - sqrt(440)) and goes first; the front
/// left upright, picked with it, lies wholly in what it removes (every (0, 0, z) is outside that
/// circle), so it is gone: not rounded, and the feature says so. The block is R21's alone: the
/// section loses 20 (21 - sqrt(440)) + int_0^sqrt(440) (21 - sqrt(441 - u^2)) du, along 50.
#[test]
fn fillet_edge_removed_by_a_larger_overflowing_round_is_noted() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 20}));
    let out = run(&mut s, "solid.fillet", json!({"edges": [[25, 0, 0], [0, 0, 10]], "radius": 21, "tangent_chain": false, "name": "Round"}));
    let w = 440f64.sqrt();
    let f = 0.5 * (w * (441.0 - w * w).sqrt() + 441.0 * (w / 21.0).det_asin());
    let lost = 20.0 * (21.0 - w) + 21.0 * w - f;
    let want = 50.0 * 50.0 * 20.0 - 50.0 * lost;
    assert!(rel(volume(&mut s), want) < 1e-9, "{} vs {want}", volume(&mut s));
    let id = out["feature"].as_u64().unwrap();
    let warning = s.model.result(id).and_then(|r| r.warning.clone()).unwrap_or_default();
    assert_eq!(warning, "the edge at (0, 0, 10) was removed by the larger round, so it is not rounded");
}

/// #16768: a 50 x 35 x 5 plate with a boss 1 mm high, a circular segment (a chord on y = 5.5 and
/// an arc over it), its arc-side top edge rounded at 1 mm. Rounding the flat side's top edge and
/// the two short edges that run down from its ends (the arc round's edges on the flat wall) at 1
/// mm asked a ball as large as the arc round's own radius to roll along the round, whose offset
/// collapses to a curve: it failed with the bare status 1001. It is refused at once, saying
/// why.
fn segment_boss_with_arc_round() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 35, "height": 5}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": [[11, 5.5], [40.004310024546356, 5.5]]}));
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({"start": [40.004310024546356, 5.5], "end": [11, 5.5], "through": [25.502155012273178, 13.007100059797995]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 1, "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[25.502155, 13.0071, 6]], "radius": 1}));
    s
}

#[test]
fn a_round_as_large_as_the_round_it_runs_along_is_refused_not_failed() {
    let flat_and_ends = json!([[25.502155, 5.5, 6], [11.419996686869673, 5.5, 5.748661225447015], [39.584311999041034, 5.5, 5.748656748207975]]);
    // The flat edge alone builds at 1 mm (its round meets the wall's foot exactly).
    let mut s = segment_boss_with_arc_round();
    assert!(s.execute("solid.fillet", &json!({"edges": [[25.502155, 5.5, 6]], "radius": 1, "tangent_chain": false})).is_ok());
    // With the two edges that run on from it, a ball of the arc round's radius cannot roll: refused,
    // with the chain off and (the chain being those edges) on.
    for chain in [false, true] {
        let mut s = segment_boss_with_arc_round();
        let picks = if chain { json!([[25.502155, 5.5, 6]]) } else { flat_and_ends.clone() };
        let e = s.execute("solid.fillet", &json!({"edges": picks, "radius": 1, "tangent_chain": chain})).unwrap_err().to_string();
        assert!(!e.contains("1001"), "chain {chain}: {e}");
        assert!(e.contains("larger than the faces beside its edges allow"), "chain {chain}: {e}");
    }
}

/// #17224: a sphere of radius 25 with a cylinder of radius 15 cut through it along Y, its axis 10.1
/// above the centre, so the cylinder comes out at the top and meets the sphere in one loop of three
/// edges (split where the cylinder's seam, at +X, crosses it). Rounding the loop, the two rounds
/// that meet at a seam vertex end on one section where their contact lines cross the seam. The
/// ball touching the cylinder on the seam (x = 15, z = 10.1) and the sphere inside has radius
/// (297.99 - y^2) / 80, at most 3.725: a larger round's contact line never reaches the seam, and
/// it failed there with "Unable to Compute Geometry". It is refused naming the largest radius
/// that fits (297.99 / 80 less the fit margin, 3.724 mm, which builds); 2 mm builds as before.
fn sphere_with_a_cylindrical_cut() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": true}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [0, 25], "end": [0, -25]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 25], [0, -25]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": {"curve": "l1"}, "angle": "360 deg"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": true}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 10.1], "radius": 15}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 60, "direction": "symmetric", "operation": "cut"}));
    s
}

#[test]
fn a_round_whose_contact_line_misses_the_seam_it_joins_across_names_the_radius_that_fits() {
    let loop_edges = json!([
        [-11.698264765965028, -22.08234508421787, 0.7117938036342516],
        [2.716453680812133, 0, 24.851978818427593],
        [-11.69826476596502, 22.08234508421787, 0.7117938036342424]
    ]);
    let mut s = sphere_with_a_cylindrical_cut();
    run(&mut s, "solid.fillet", json!({"edges": loop_edges, "radius": 2}));
    assert!(rel(volume(&mut s), 36554.03) < 1e-5, "{}", volume(&mut s));
    // The kernel's own refusal: without the search that builds candidates to confirm the size.
    let mut s = sphere_with_a_cylindrical_cut();
    s.set_validation(solidcraft_kernel::Validation::Off);
    let e = s.execute("solid.fillet", &json!({"edges": loop_edges, "radius": 6})).unwrap_err().to_string();
    assert!(!e.contains("Unable to Compute Geometry"), "{e}");
    assert!(e.contains("larger than the faces beside its edges allow"), "{e}");
    // The size named: the largest ball touching the seam, 297.99 / 80 at y = 0, less the fit
    // margin (a thousand of the edge's tolerances, about 1.2e-5 here: 0.012).
    let named: f64 = e
        .split_once("it builds at a radius of ")
        .and_then(|(_, rest)| rest.split_once(" mm"))
        .and_then(|(n, _)| n.parse().ok())
        .unwrap_or_else(|| panic!("no radius named: {e}"));
    let bound = 297.99 / 80.0;
    assert!(named < bound && bound - named < 0.02, "named {named}, bound {bound}: {e}");
    // The size named builds: its contact line crosses the seam just inside the bound.
    let mut s = sphere_with_a_cylindrical_cut();
    if let Err(e) = s.execute("solid.fillet", &json!({"edges": loop_edges, "radius": named})) {
        panic!("the named radius {named} does not build: {e}");
    }
    let v = volume(&mut s);
    assert!(v > 0.0 && v < 36554.03, "{v}");
}

fn block_with_a_square_notch() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 25, "center": [0, 0, 12.5], "operation": "new", "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "NotchSketch1", "offset": 25}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 20], "corner": [2.4, 22.4]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "NotchSketch1", "distance": 12.5, "direction": "negative", "operation": "cut", "targets": ["Base"]}),
    );
    s
}

/// #18545, #22797: the top loop of a block with a 4.8 mm square notch in an edge, chamfered `a`
/// across the top and `b` down the walls. The notch's side edges are 2.4 mm long; #18545 refused
/// a chamfer wider than them (it had failed inside the blend, status 1001), and #22797 builds it:
/// in plan each side edge's chamfer is a parallelogram between the parallel mitres from the
/// notch's mouth and inner corners. At depth `d <= b` every chamfer plane has moved in by
/// `t = a (1 - d / b)`, so the section is the top's outline offset by `t` with sharp corners,
/// `A(t) = (60 - 2t)(40 - 2t) - 2.4 (4.8 + 2t)`, and the notch (12.5 deep) is deeper than `b`:
/// `V = 59856 - b (102.4 a - 4 a^2 / 3)`, 59656.5333 at 2 by 1 and 59079 + 7/15 at 4 by 2.
#[test]
fn an_unequal_chamfer_wider_than_a_notch_s_side_edges_builds() {
    let edges =
        json!([[30, -10, 25], [-30, 10, 25], [-15, -20, 25], [16.2, 20, 25], [-16.2, 20, 25], [2.4, 18.8, 25], [-2.4, 18.8, 25], [0, 17.6, 25]]);
    for (a, b) in [(2.0_f64, 1.0_f64), (4.0, 2.0)] {
        let mut s = block_with_a_square_notch();
        if let Err(e) = s.execute("solid.chamfer", &json!({"edges": edges, "distance": a, "distance2": b, "body": "Base"})) {
            panic!("{a} x {b}: {e}");
        }
        let want = 59856.0 - b * (102.4 * a - 4.0 * a * a / 3.0);
        let v = volume(&mut s);
        assert!((v - want).abs() <= 1e-6 * want, "{a} x {b}: {v} vs {want}");
    }
}

/// #19691: a 1 mm extrusion of a closed spline with a 0.48 mm notch in its top rim 0.0001 mm
/// from the spline's seam, its top loop chamfered 0.4 by 0.2 mm, failed with a bare "status
/// 1007: the chamfer size", then was refused as too large at every scale tried: the seam cut a
/// 0.0001 mm piece off the rim between the seam and the notch, whose chamfer could not hold the
/// mitre at the notch. The side face's seam is moved off the rim into the notch's gap first, so
/// the rim is one spline edge and the notch's arc, and the chamfer builds. It removes 84.15670
/// mm^3: the kernel case `fillets/19691-chamfer-notch-beside-a-spline-s-seam-0-4-by-0-2`
/// derives it (Pappus along both edges, the two mitres integrated over the chamfers' sections).
#[test]
fn an_unequal_chamfer_beside_a_notch_at_a_spline_s_seam_builds() {
    let mut s = Session::default();
    let points = [[500.0, 0.0], [379.0, 75.7], [0.0, 90.0], [-379.0, 75.7], [-500.0, 0.0], [-329.0, -65.7], [-0.0, -110.0], [329.0, -65.7]];
    run(&mut s, "sketch.create", json!({"name": "Outline", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.spline.fit_point", json!({"periodic": true, "points": points}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 1.0, "operation": "new", "body_name": "Part"}));
    let notch = json!({"radius": 0.24, "height": 0.5, "base": [499.97443718225014, 0.23873292279060757, 0.5], "axis": "Z", "operation": "cut", "targets": ["Part"]});
    run(&mut s, "solid.cylinder", notch);
    let before = volume(&mut s);
    let edges = json!([[0.0, -110.0, 1.0], [499.7360050660453, 0.2113444952693031, 1.0]]);
    run(&mut s, "solid.chamfer", json!({"edges": edges, "distance": 0.4, "distance2": 0.2}));
    let removed = before - volume(&mut s);
    assert!((removed - 84.15670).abs() < 0.002, "{removed}");
}

/// #32866: a plate whose opening is two spline halves, a notch 5 deep cut across the opening's
/// front, and the two halves of the opening's top edge rounded 1 mm: each edge now ends on a
/// wall of the notch. The round was refused as "larger than the faces beside its edges allow"
/// once the notch was wide (180, and 135 off centre): each edge's rail runs on past the edge's
/// end across the notch and meets the top face again at the far wall, and that crossing was
/// taken for one past the edge's other end, at the back. The round is the one the same edges
/// take before the notch is cut, less what the notch removes of it: the two orders give one part.
#[test]
fn two_spline_edges_cut_short_by_a_wide_notch_are_rounded() {
    let build = |from: f64, to: f64, kink: f64, round_first: bool| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-200, -80], "p1": [200, 100]}));
        for side in [1.0, -1.0] {
            let points: Vec<[f64; 2]> = [[0.0, -45.0], [90.0, -45.0], [175.0, -45.0], [175.0, 80.0], [90.0, 80.0 + kink], [0.0, 80.0]]
                .iter()
                .map(|p| [side * p[0], p[1]])
                .collect();
            run(&mut s, "sketch.spline.control_point", json!({"points": points}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 20}));
        let notch = json!({"length": to - from, "width": 60, "height": 6, "corner": [from, -100, 15], "operation": "cut"});
        let round = json!({"edges": [[169.6875, 17.5, 20], [-169.6875, 17.5, 20]], "radius": 1});
        if round_first {
            run(&mut s, "solid.fillet", round);
            run(&mut s, "solid.box", notch);
        } else {
            run(&mut s, "solid.box", notch);
            run(&mut s, "solid.fillet", round);
        }
        volume(&mut s)
    };
    // the last two: the halves meet at the back with a kink, up or down, not tangent
    for (from, to, kink) in [(-90.0, 90.0, 0.0), (-90.0, 45.0, 0.0), (-90.0, 90.0, 10.0), (-90.0, 90.0, -10.0)] {
        let (after, before) = (build(from, to, kink, false), build(from, to, kink, true));
        assert!((after - before).abs() <= 1e-6 * before, "notch {from} to {to}, kink {kink}: {after} against {before}");
    }
}

/// #14965: a rectangular frame with a 0.75 mm wall, 4.5 mm tall (a sketch of two nested
/// rectangles extruded from z = 1), its inside vertical corner chamfered 1 mm, was refused as
/// "1 mm is too large for this chamfer". A chamfer of a concave corner adds a triangular prism of
/// legs 1 and 1 along the 4.5 mm edge, 2.25 mm^3, and one face; the four inside corners add four.
#[test]
fn a_chamfer_of_a_thin_frame_s_inside_corner_adds_its_prism() {
    let frame = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 1, "name": "Frame"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-14.7, -10.55], "p1": [26.9, 12.05]}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-13.95, -9.8], "p1": [26.15, 11.3]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Frame", "distance": 4.5, "operation": "new", "body_name": "Frame"}));
        s
    };
    // outer 41.6 x 22.6 less inner 40.1 x 21.1, 4.5 tall
    let ring = (41.6 * 22.6 - 40.1 * 21.1) * 4.5;
    let corners = [[-13.95, 11.3, 3.25], [26.15, 11.3, 3.25], [26.15, -9.8, 3.25], [-13.95, -9.8, 3.25]];
    for picked in [&corners[..1], &corners[..]] {
        let mut s = frame();
        assert!(rel(volume(&mut s), ring) < 1e-9, "{}", volume(&mut s));
        if let Err(e) = s.execute("solid.chamfer", &json!({"body": "Frame", "edges": picked, "distance": "1 mm"})) {
            panic!("{} corners: {e}", picked.len());
        }
        let m = run(&mut s, "inspect.measure", json!({}));
        let body = &m["bodies"][0];
        assert_eq!(body["closed"], json!(true), "{m}");
        assert_eq!(body["faces"].as_u64(), Some(10 + picked.len() as u64), "{m}");
        let want = ring + 2.25 * picked.len() as f64;
        assert!(rel(volume(&mut s), want) < 1e-9, "{} corners: {} vs {want}", picked.len(), volume(&mut s));
    }
}

/// #18823: a block whose front half slopes at 45 degrees, a groove down the slope (a cylinder of
/// radius 3, its axis 2.5 above the slope) with both edges rounded 1 mm, and a slot slanted 65
/// degrees in plan whose inner wall runs into the round and the groove. The wall's top edge, where
/// it meets the slope, runs on tangentially into its edges with the round and the groove, and a
/// chamfer with tangent propagation blends the three. `window` cuts a window 0.2 wide and 0.5
/// tall, 1 deep, square into that wall, centred `s` along the wall from its back corner, its top
/// edge at `top`.
fn slot_wall_beside_a_rounded_groove(window: Option<(f64, f64)>) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.line", json!({"closed": true, "points": [[-10, 0], [10, 0], [10, 15], [0, 15], [-10, 5]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "direction": "symmetric"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.line", json!({"closed": true, "points": [[-18.8388, -0.3033], [2.3744, 20.9099], [4.4957, 18.7886], [-16.7175, -2.4246]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": "l1", "operation": "cut"}));
    run(&mut s, "solid.fillet", json!({"edges": [[1.6583, -5, 10], [-1.6583, -5, 10]], "radius": 1}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 2}));
    run(&mut s, "sketch.line", json!({"closed": true, "points": [[3.2133, -11.3595], [5.0236, -11.3595], [3.1218, -7.2811], [1.3115, -7.2811]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 15, "operation": "cut"}));
    if let Some((at, top)) = window {
        // along the wall from its back corner towards the front, and the wall's normal into the slot
        let (u, n) = ((0.4226183, -0.9063078), (0.9063078, 0.4226183));
        let (x, y) = (1.3115 + u.0 * at, -7.2811 + u.1 * at);
        let origin = json!([x + 0.5 * n.0, y + 0.5 * n.1, 0]);
        run(&mut s, "sketch.create", json!({"plane": {"origin": origin, "x_dir": [u.0, u.1, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.line", json!({"closed": true, "points": [[-0.1, top - 0.5], [0.1, top - 0.5], [0.1, top], [-0.1, top]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 1.5, "operation": "cut"}));
    }
    s
}

/// The chain's pick, and the window's top edge at its middle.
fn slot_wall_chamfer(window: Option<(f64, f64)>, distance: f64) -> Value {
    let mut edges = vec![json!([2.4395, -9.7, 5.3])];
    if let Some((at, top)) = window {
        edges.push(json!([1.3115 + 0.4226183 * at, -7.2811 - 0.9063078 * at, top]));
    }
    json!({"edges": edges, "distance": distance})
}

#[test]
fn a_chamfer_along_a_tangent_chain_into_a_round_is_not_refused_as_overlapping_itself() {
    // The chain alone at 0.4 mm builds: its chamfers meet at shared sections that lie well before
    // the edges' vertices on the slanted wall, and the band check no longer takes the third one's
    // rail beside the end of the first edge for an overlap. Removed: 0.4438 (the case's interval
    // in solidcore's corpus, worked out independently).
    let mut s = slot_wall_beside_a_rounded_groove(None);
    let before = volume(&mut s);
    run(&mut s, "solid.chamfer", slot_wall_chamfer(None, 0.4));
    let removed = before - volume(&mut s);
    assert!((removed - 0.44378).abs() < 0.003, "{removed}");
    // A window whose chamfer stays clear of the chain's on the wall (0.07 apart) builds with it,
    // each removing what it does alone.
    let mut s = slot_wall_beside_a_rounded_groove(Some((1.65, 5.10)));
    let before = volume(&mut s);
    run(&mut s, "solid.chamfer", slot_wall_chamfer(Some((1.65, 5.10)), 0.4));
    let removed = before - volume(&mut s);
    assert!((removed - 0.44378 - 0.016).abs() < 0.003, "{removed}");
}

#[test]
fn a_chamfer_whose_band_overlaps_a_chain_chamfer_is_refused_naming_a_size_that_builds() {
    // Windows whose chamfer reaches past the chain's rail on the wall: by about 0.01, 3e-4 (as
    // the band check samples it: less than the ten tolerances, 4e-4, it let through before, where
    // the trim leaked), 0.016 and 0.029 mm. Each is refused as too large, not failed, naming a
    // size that builds.
    for window in [(1.75, 5.10), (1.80, 5.05), (1.90, 4.98), (1.95, 4.95)] {
        let mut s = slot_wall_beside_a_rounded_groove(Some(window));
        let e = s.execute("solid.chamfer", &slot_wall_chamfer(Some(window), 0.4)).unwrap_err().to_string();
        assert!(!e.contains("1001") && !e.contains("leak"), "{window:?}: {e}");
        assert!(e.contains("larger than the faces beside its edges allow"), "{window:?}: {e}");
        let named: f64 = e
            .split_once("the largest distance that fits is ")
            .and_then(|(_, rest)| rest.split_once(" mm"))
            .and_then(|(n, _)| n.parse().ok())
            .unwrap_or_else(|| panic!("{window:?}: no distance named: {e}"));
        assert!(named < 0.4 && named > 0.35, "{window:?}: {named}: {e}");
        let mut s = slot_wall_beside_a_rounded_groove(Some(window));
        if let Err(e) = s.execute("solid.chamfer", &slot_wall_chamfer(Some(window), named)) {
            panic!("{window:?}: the named distance {named} does not build: {e}");
        }
    }
}

#[test]
fn fillet_fit_reduce_uses_the_largest_radius_that_fits() {
    // #293: 3.5 is too large for the 6 mm end faces of a 14 x 6 x 10 box; reduce gives 3 (a full
    // round), says so, and refits when the box changes.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "6 mm"}));
    run(&mut s, "solid.box", json!({"length": 14, "width": "w", "height": 10, "corner": [14, 0, 0]}));
    let mids = json!([[14, 0, 5], [28, 0, 5], [14, 6, 5], [28, 6, 5]]);
    // The exact fit refuses it, naming the full round's 3 mm, which solidcore built.
    let e = s.execute("solid.fillet", &json!({"edges": mids, "radius": 3.5})).unwrap_err().to_string();
    assert!(e.contains("it builds at a radius of 3 mm"), "{e}");
    let out = run(&mut s, "solid.fillet", json!({"edges": mids, "radius": 3.5, "fit": "reduce", "name": "Round"}));
    assert_eq!(out["radius_applied"].as_f64(), Some(3.0), "{out}");
    let full = 840.0 - (4.0 - PI) * 9.0 * 10.0;
    assert!(rel(volume(&mut s), full) < 2e-4, "{} vs {full}", volume(&mut s));
    let id = out["feature"].as_u64().unwrap();
    let warning = s.model.result(id).and_then(|r| r.warning.clone()).unwrap_or_default();
    assert!(warning.contains("reduced to 3 mm"), "{warning}");
    // Wider: the requested 3.5 fits, nothing is reduced.
    let r = run(&mut s, "parameters.change", json!({"name": "w", "expression": "8 mm"}));
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
    assert_eq!(s.model.result(id).and_then(|r| r.state.fitted_radius(id)), None);
    assert!(s.model.result(id).and_then(|r| r.warning.clone()).is_none());
    // Saved only when set.
    let json = serde_json::to_string(&s.doc.features).unwrap();
    assert_eq!(json.matches("\"fit\":\"reduce\"").count(), 1, "{json}");
    // An unknown mode is refused, and so are reduce and taper with a radius that is not constant.
    assert!(s.execute("solid.fillet", &json!({"edges": mids, "radius": 1, "fit": "stretch"})).is_err());
    assert!(s.execute("solid.fillet", &json!({"edges": mids, "radius": 1, "fit": "reduce", "type": "chord"})).is_err());
    assert!(s.execute("solid.fillet", &json!({"edges": mids, "radius": 1, "fit": "taper", "type": "chord"})).is_err());
}

/// A plate 15 high whose top narrows from 20 to `tip` mm along 40 mm (a wedge at 0), and, with
/// `wall`, a wall standing behind its slanted side from z = -15 to 30, which the plate's top and
/// bottom end on in concave edges: a blend of its front edges can't run past them.
fn tapering_plate(tip: f64, wall: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let pts = if tip > 0.0 { json!([[0, 0], [40, 0], [40, tip], [0, 20]]) } else { json!([[0, 0], [40, 0], [0, 20]]) };
    run(&mut s, "sketch.line", json!({"points": pts, "closed": true}));
    run(&mut s, "solid.extrude", json!({"distance": 15}));
    if wall {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": [[40, tip], [0, 20], [0, 30], [40, 30]], "closed": true}));
        run(&mut s, "solid.extrude", json!({"distance": 45, "operation": "join"}));
        assert_eq!(s.model.state().bodies.len(), 1);
    }
    s
}

/// [`tapering_plate`]'s volume: the plate, and the wall's 20 (40 − tip) section along 45.
fn tapering_plate_volume(tip: f64, wall: bool) -> f64 {
    (40.0 * (20.0 + tip) / 2.0) * 15.0 + if wall { 20.0 * (40.0 - tip) * 45.0 } else { 0.0 }
}

#[test]
fn fillet_fit_taper_follows_the_room_along_the_edge() {
    // #293: the top front edge of a plate whose top narrows from 20 to `tip` mm along 40 mm,
    // against a wall. At a 2 mm tip it can't take 3 mm; taper keeps 3 where it fits and comes
    // down to 0.9 of the 2 mm there. With an 8 mm tip 3 fits and stays constant. The warning
    // says what was done.
    let (k, edge) = (1.0 - PI / 4.0, json!([[20, 0, 15]]));
    let warning = |s: &Session, out: &Value| out["feature"].as_u64().and_then(|id| s.model.result(id)).and_then(|r| r.warning.clone());

    let mut s = tapering_plate(2.0, true);
    assert!(s.execute("solid.fillet", &json!({"edges": edge, "radius": 3})).is_err());
    let out = run(&mut s, "solid.fillet", json!({"edges": edge, "radius": 3, "fit": "taper"}));
    let w = warning(&s, &out).unwrap_or_default();
    assert!(w.contains("tapers to the room on 1 of 1 edges, down to 1.8 mm"), "{w}");
    // Between the material a constant 1.8 and a constant 3 would remove.
    let (v, full) = (volume(&mut s), tapering_plate_volume(2.0, true));
    assert!(v < full - k * 1.8 * 1.8 * 40.0 && v > full - k * 9.0 * 40.0, "{v}");
    let json = serde_json::to_string(&s.doc.features).unwrap();
    assert_eq!(json.matches("\"fit\":\"taper\"").count(), 1, "{json}");

    let mut s = tapering_plate(8.0, true);
    let out = run(&mut s, "solid.fillet", json!({"edges": edge, "radius": 3, "fit": "taper"}));
    assert_eq!(warning(&s, &out), None);
    assert!(rel(volume(&mut s), tapering_plate_volume(8.0, true) - k * 9.0 * 40.0) < 2e-4);

    // Without the wall the 2 mm top's far edge is a cliff: R3 runs over it and is cut from the
    // plate as if the top went on (the blend-overflow decision, 237f0ae74), so it fits and the
    // taper leaves it constant. At x the plate's section is [0, w] × [0, 15], w = 20 − 0.45 x:
    // the round takes its whole (1 − π/4)·9 where w >= 3, and where w < 3 the part of the
    // 3 × 3 corner outside the circle about (3, 3) with s <= w, 3 w − (F(3) − F(3 − w)),
    // F(v) = (v √(9 − v²) + 9 asin(v/3)) / 2.
    let mut s = tapering_plate(2.0, false);
    let out = run(&mut s, "solid.fillet", json!({"edges": edge, "radius": 3, "fit": "taper"}));
    assert_eq!(warning(&s, &out), None);
    let f = |v: f64| 0.5 * (v * (9.0 - v * v).max(0.0).sqrt() + 9.0 * (v / 3.0).det_asin());
    let n = 20000;
    let taken: f64 = (0..n)
        .map(|i| {
            let w = 20.0 - 0.45 * 40.0 * (i as f64 + 0.5) / n as f64;
            if w >= 3.0 { 9.0 * k } else { 3.0 * w - (f(3.0) - f(3.0 - w)) }
        })
        .sum::<f64>()
        * 40.0
        / n as f64;
    let want = tapering_plate_volume(2.0, false) - taken;
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
}

#[test]
fn fillet_fit_taper_closes_to_a_point() {
    // #293: a wedge against a wall, its top closing to a point at x = 40: no constant radius
    // fits there, and taper comes down to 0 at the point.
    let mut s = tapering_plate(0.0, true);
    assert!(s.execute("solid.fillet", &json!({"edges": [[20, 0, 15]], "radius": 16})).is_err());
    let out = run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 15]], "radius": 16, "fit": "taper"}));
    let w = out["feature"].as_u64().and_then(|id| s.model.result(id)).and_then(|r| r.warning.clone()).unwrap_or_default();
    assert!(w.contains("on 1 of 1 edges, down to 0 mm"), "{w}");
}

#[test]
fn spline_fillet_follows_a_rounded_corner_chain() {
    // #6473: the top outline has a line, an R10 quarter arc, and another line.
    // Equal spline control radii describe the same R2 round as a constant fillet,
    // including the arc between the two straight edges.
    let rounded_box = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "corner": [0, 0, 0]}));
        run(&mut s, "solid.fillet", json!({"edges": [[100, 0, 15]], "radius": "10 mm"}));
        s
    };
    let mut constant = rounded_box();
    run(&mut constant, "solid.fillet", json!({"edges": [[50, 0, 30]], "radius": "2 mm", "tangent_chain": true}));
    let mut spline = rounded_box();
    run(
        &mut spline,
        "solid.fillet",
        json!({
            "edges": [[50, 0, 30]], "radius": "2 mm", "type": "spline",
            "start": [0, 0, 30], "tangent_chain": true,
            "radii": ["2 mm", "2 mm", "2 mm", "2 mm"],
            "knots": [0, 0, 0, 0, 0.5, 1, 1, 1, 1]
        }),
    );
    assert!(rel(volume(&mut spline), volume(&mut constant)) < 1e-9);
}

#[test]
fn variable_fillet_runs_its_radius_along_a_rounded_corner_chain() {
    // #6473: the same line, R10 quarter arc and line, rounded from R2 at the far end of the first
    // line to R1 at the far end of the second. With tangent_chain the law runs along the whole
    // chain, so the arc and the second line are rounded too. Where SMLib cannot build that law
    // along the chain, the round takes the picked line alone, as with tangent_chain: false, and
    // the warning says why: following the chain never fails where the picked edge alone builds.
    let round = |tangent_chain: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "corner": [0, 0, 0]}));
        run(&mut s, "solid.fillet", json!({"edges": [[100, 0, 15]], "radius": "10 mm"}));
        let before = volume(&mut s);
        let p = json!({
            "edges": [[50, 0, 30]], "radius": "2 mm", "type": "variable", "radius2": "1 mm",
            "start": [0, 0, 30], "tangent_chain": tangent_chain
        });
        let out = s.execute("solid.fillet", &p).ok()?;
        let w = out["feature"].as_u64().and_then(|id| s.model.result(id)).and_then(|r| r.warning.clone()).unwrap_or_default();
        Some((before - volume(&mut s), w))
    };
    let (alone, _) = round(false).expect("the fixed picked-edge control must build");
    let (chain, warning) = round(true).expect("the chain round fails where the picked edge alone builds");
    // the cut of an R round along a length L is (1 - pi/4) r^2 L
    let cut = |r: f64, l: f64| (1.0 - std::f64::consts::FRAC_PI_4) * r * r * l;
    assert!(alone > cut(1.0, 90.0) && alone < cut(2.0, 90.0), "{alone}");
    if warning.contains("could not run along the tangent chain") {
        assert!(rel(chain, alone) < 1e-9, "{chain} vs {alone}: {warning}");
        assert!(!warning.contains("chain closes on itself"), "{warning}");
    } else {
        // the chain is 90 + 5 pi + 50 long
        let along = 90.0 + 5.0 * std::f64::consts::PI + 50.0;
        assert!(chain > cut(1.0, along) && chain < cut(2.0, along), "{chain}");
        assert!(chain > alone * 1.2, "{chain} vs {alone}");
    }
}

#[test]
fn spline_fillet_takes_over_a_taper() {
    // A tapered fillet keeps each edge's radius spline; given back as a `spline` fillet it makes
    // the same part, and its control radii are then the user's to change.
    let mut s = tapering_plate(2.0, true);
    let edge = json!([[20, 0, 15]]);
    let out = run(&mut s, "solid.fillet", json!({"edges": edge, "radius": 3, "fit": "taper"}));
    let id = out["feature"].as_u64().unwrap();
    let tapered = s.model.result(id).and_then(|r| r.state.tapered(id).map(<[_]>::to_vec)).unwrap();
    let [(_, t)] = &tapered[..] else { panic!("{tapered:?}") };
    let tapered_volume = volume(&mut s);
    let radii: Vec<Value> = t.spline.radii.iter().skip(1).map(|r| json!(r)).collect();
    let spline = json!({"edges": edge, "radius": t.spline.radii[0], "type": "spline", "start": [t.start.x, t.start.y, t.start.z], "knots": t.spline.knots, "radii": radii});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.fillet", "params": spline}));
    assert!(rel(volume(&mut s), tapered_volume) < 1e-9, "{} vs {tapered_volume}", volume(&mut s));
    let json = serde_json::to_string(&s.doc.features).unwrap();
    assert!(json.contains("\"type\":\"spline\""), "{json}");
    // A control radius raised in the middle: more material goes.
    let mut raised = spline.clone();
    raised["radii"][2] = json!("4 mm");
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.fillet", "params": raised}));
    assert!(volume(&mut s) < tapered_volume);
    // Knots that don't match the radii are refused.
    let mut bad = spline;
    bad["knots"] = json!([0, 1]);
    assert!(s.execute("solid.fillet", &bad).is_err());
}

#[test]
fn fillet_fit_reduce_keeps_the_radius_where_it_fits() {
    // A 14 x 6 x 10 post on a block: its four vertical edges can't take 3.5 (two rounds on its
    // 6 mm ends would cross), a corner of the block far from it can. Only the post's edges are
    // reduced, to 3 (a full round); the reply gives each edge's radius.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.box", json!({"length": 14, "width": 6, "height": 10, "corner": [2, 2, 20], "operation": "join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    let post = [[2.0, 2.0, 25.0], [16.0, 2.0, 25.0], [2.0, 8.0, 25.0], [16.0, 8.0, 25.0]];
    let edges = json!([post[0], post[1], post[2], post[3], [40, 0, 10]]);
    let out = run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 3.5, "fit": "reduce"}));
    assert_eq!(out["radius_applied"].as_f64(), Some(3.0), "{out}");
    let each: Vec<(Vec<f64>, f64)> = out["radii_applied"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["edge"].as_array().unwrap().iter().filter_map(Value::as_f64).collect(), x["radius"].as_f64().unwrap()))
        .collect();
    let mut want_each: Vec<(Vec<f64>, f64)> = post.iter().map(|p| (p.to_vec(), 3.0)).collect();
    want_each.push((vec![40.0, 0.0, 10.0], 3.5));
    assert_eq!(each, want_each, "{out}");
    // The post's full round takes (4 − π)·9 of its section along its 10 mm height, the block's
    // corner (1 − π/4)·3.5² along 20.
    let removed = (4.0 - PI) * 9.0 * 10.0 + (1.0 - PI / 4.0) * 3.5 * 3.5 * 20.0;
    let want = 40.0 * 30.0 * 20.0 + 14.0 * 6.0 * 10.0 - removed;
    assert!(rel(volume(&mut s), want) < 2e-4, "{} vs {want}", volume(&mut s));
    let id = out["feature"].as_u64().unwrap();
    let warning = s.model.result(id).and_then(|r| r.warning.clone()).unwrap_or_default();
    assert!(warning.contains("on 4 of 5 edges"), "{warning}");
}

/// A 2 mm fin's top edge at R4 runs over the fin's top, past its far edge (a cliff): it is cut
/// as if the top went on (the blend-overflow decision), so with `fit: reduce` nothing is reduced.
/// The fin's section loses the 4 x 4 square at its edge less the quarter disc about (17, 26)
/// inside the fin (x >= 19), as `fillet_max_each_reduces_only_where_the_radius_does_not_fit`
/// in the kernel finds it.
#[test]
fn fillet_fit_reduce_keeps_a_round_over_a_cliff() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 30, "height": 10, "corner": [19, 0, 20], "operation": "join"}));
    let out = run(&mut s, "solid.fillet", json!({"edges": [[21, 15, 30], [40, 0, 10]], "radius": 4, "fit": "reduce"}));
    assert_eq!(out["radius_applied"].as_f64(), None, "{out}");
    let id = out["feature"].as_u64().unwrap();
    assert_eq!(s.model.result(id).and_then(|r| r.warning.clone()), None);
    let disc = |a: f64| 0.5 * (a * (16.0 - a * a).max(0.0).sqrt() + 16.0 * (a / 4.0).det_asin());
    let removed = (2.0 * 4.0 - (disc(4.0) - disc(2.0))) * 30.0 + (1.0 - PI / 4.0) * 16.0 * 20.0;
    let want = 40.0 * 30.0 * 20.0 + 2.0 * 30.0 * 10.0 - removed;
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
}

#[test]
fn a_pattern_of_a_reduced_fillet_rounds_each_copy_alike() {
    // #293: a 6 mm wide post on a plate, its four vertical edges at 3.5 reduced to 3, patterned
    // three times: every copy is a full round.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 2}));
    run(&mut s, "solid.box", json!({"length": 14, "width": 6, "height": 10, "corner": [2, 7, 2], "operation": "join", "name": "Post"}));
    let mids = json!([[2, 7, 7], [16, 7, 7], [2, 13, 7], [16, 13, 7]]);
    run(&mut s, "solid.fillet", json!({"edges": mids, "radius": 3.5, "fit": "reduce", "name": "Round"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Post", "Round"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    let expect = 60.0 * 20.0 * 2.0 + 3.0 * (840.0 - (4.0 - PI) * 9.0 * 10.0);
    assert!(rel(volume(&mut s), expect) < 2e-4, "{} vs {expect}", volume(&mut s));
}

#[test]
fn extrude_taper_help_explains_both_signs() {
    let mut s = Session::default();
    let help = run(&mut s, "engine.describe", json!({"command": "solid.extrude"}));
    for text in [help["params"].as_str().unwrap(), help["input"]["properties"]["taper"]["description"].as_str().unwrap()] {
        assert!(text.contains("positive: outward") && text.contains("negative: inward"), "{text}");
    }
}

#[test]
fn extrude_taper_sign_sets_far_face_size() {
    for angle in [5.0_f64, -5.0] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10, "taper": format!("{angle} deg"), "body_name": "Tapered"}));
        let faces = run(&mut s, "model.faces", json!({"body": "Tapered"}));
        let far = faces["faces"].as_array().unwrap().iter().find(|f| (f["centroid"][2].as_f64().unwrap() - 10.0).abs() < 1e-6).unwrap();
        let width = 10.0 + 20.0 * angle.to_radians().det_tan();
        let area = far["area"].as_f64().unwrap();
        assert!((area - width * width).abs() < 1e-6, "{angle} deg: {far}");
        assert_eq!(area > 100.0, angle > 0.0);
    }
}

/// #29562: a circle of radius 10 on a plane through the origin tilted `t` about x (its y axis
/// (0, cos t, sin t), its normal n = (0, -sin t, cos t)), extruded 30 with a taper of -3 deg, is
/// a cone's frustum about n from radius 10 to r = 10 - 30 tan 3°: one cone side, its volume
/// π h (R² + R r + r²) / 3 and its centre of mass on n at h (R² + 2 R r + 3 r²) / (4 (R² + R r +
/// r²)) from the base. Below about 11.5° of tilt the taper rose straight up, its side some other
/// surface and its centre over the sketch's.
#[test]
fn a_tapered_extrude_on_a_tilted_plane_rises_along_its_normal() {
    let (big, h) = (10.0_f64, 30.0_f64);
    let small = big - h * 3f64.to_radians().det_tan();
    let sum = big * big + big * small + small * small;
    let volume_exact = PI * h * sum / 3.0;
    let along = h * (big * big + 2.0 * big * small + 3.0 * small * small) / (4.0 * sum);
    for tilt in [8.0_f64, 3.0, 11.0, 20.0] {
        let (sin, cos) = tilt.to_radians().det_sin_cos();
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, cos, sin]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": big}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": h, "taper": "-3 deg", "body_name": "Frustum"}));
        let m = run(&mut s, "inspect.measure", json!({}));
        let body = &m["bodies"][0];
        assert_eq!(body["face_types"]["cone"], json!(1), "{tilt} deg: {body}");
        assert!(rel(body["volume_mm3"].as_f64().unwrap(), volume_exact) < 1e-6, "{tilt} deg: {body}");
        let c: Vec<f64> = body["center_of_mass"].as_array().unwrap().iter().filter_map(Value::as_f64).collect();
        let expect = [0.0, -sin * along, cos * along];
        assert!(c.iter().zip(expect).all(|(a, b)| (a - b).abs() < 1e-6), "{tilt} deg: {c:?} against {expect:?}");
    }
}

/// A taper on a profile of lines and an arc (#546). The D profile (back 9.2, sides 7.4, a
/// half-round front R 4.6 tangent to them) grows by d = z · tan 5° with mitred corners:
/// A(d) = A₀ + P·d + (2 + π/2)·d², integrated over the 10 mm height.
#[test]
fn tapered_extrude_of_a_profile_mixing_lines_and_an_arc() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "D"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 4.6], [-7.4, 4.6], [-7.4, -4.6], [0, -4.6]], "closed": false}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [0, -4.6], "end": [0, 4.6]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "D", "distance": 10, "taper": "5 deg"}));
    let (t, h) = (5f64.to_radians().det_tan(), 10.0);
    let (a0, p, k) = (7.4 * 9.2 + PI * 4.6 * 4.6 / 2.0, 2.0 * 7.4 + 9.2 + PI * 4.6, 2.0 + PI / 2.0);
    let expect = a0 * h + p * t * h * h / 2.0 + k * t * t * h.det_powi(3) / 3.0;
    assert!(rel(volume(&mut s), expect) < 1e-3, "{} vs {expect}", volume(&mut s));
}

/// #18978: a knob, a disc of radius 15 and 8 thick, with a decagon inscribed in its top's circle
/// (a corner at 90 deg) sketched on its top, and the ten slivers between the circle and the
/// decagon cut 10.2 mm into it with a taper of -1 deg, was refused ("tapered profiles where an
/// arc meets another edge at a corner"). Inward, each sliver at depth `h` is the segment of the
/// circle of radius `15 - h tan 1°` cut off by the chord moved in to `15 cos 18° + h tan 1°`
/// from the centre: the cut takes ten of them through the knob's 8 mm.
#[test]
fn a_tapered_cut_of_slivers_between_an_arc_and_a_chord_builds() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 15, "height": 8, "body_name": "Knob"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 8]}, "name": "Flats"}));
    run(&mut s, "sketch.polygon.inscribed", json!({"center": [0, 0], "radius": 15, "sides": 10, "angle": 90}));
    run(&mut s, "sketch.finish", json!({}));
    let slivers: Vec<Value> =
        (0..10).map(|k| (36.0 * k as f64).to_radians()).map(|a| json!({"point": [14.5 * a.det_cos(), 14.5 * a.det_sin()]})).collect();
    let before = volume(&mut s);
    let p = json!({"sketch": "Flats", "profiles": slivers, "distance": "-10.2 mm", "direction": "positive", "taper": "-1 deg", "exact_regions": true, "operation": "cut"});
    if let Err(e) = s.execute("solid.extrude", &p) {
        panic!("{e}");
    }
    let (t, d0) = (1f64.to_radians().det_tan(), 15.0 * 18f64.to_radians().det_cos());
    let segment = |h: f64| {
        let (r, d) = (15.0 - h * t, d0 + h * t);
        r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt()
    };
    let want = 10.0 * simpson(segment, 0.0, 8.0, 2000);
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    assert_eq!(m["bodies"][0]["closed"], json!(true), "{m}");
    let removed = before - volume(&mut s);
    assert!(rel(removed, want) < 1e-6, "{removed} vs {want}");
}

/// #15679: a circle extruded 3 mm with an inward taper of 45° narrows by 3 mm over the 3 mm.
/// Radius 2 reaches its axis 2 mm up and radius 3 at the far end: they were refused (the body
/// was not closed, or the taper failed outright). Each is now its cone, π r² · r / 3, ending at
/// its apex; radius 10 is the frustum π · 3 · (10² + 10 · 7 + 7²) / 3 and 45° outward from
/// radius 2 the frustum π · 3 · (2² + 2 · 5 + 5²) / 3. The report's case, the radius 3 circle
/// pulled down from the bottom of a 30 x 30 x 10 block and joined, adds its cone to the block.
#[test]
fn a_circle_extruded_with_a_45_degree_inward_taper_closes_to_a_cone() {
    for (r, taper, expect) in [(2.0, -45.0, PI * 8.0 / 3.0), (3.0, -45.0, PI * 9.0), (10.0, -45.0, 219.0 * PI), (2.0, 45.0, 39.0 * PI)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": "3 mm", "taper": format!("{taper} deg"), "operation": "new", "body_name": "Tapered"}));
        let got = volume(&mut s);
        assert!(rel(got, expect) < 1e-6, "r {r} taper {taper}: {got} vs {expect}");
        let state = s.model.state();
        let body = &state.body("Tapered").unwrap().body;
        assert!(body.validity().is_empty(), "r {r} taper {taper}: {:?}", body.validity());
    }
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [15, 15], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "3 mm", "direction": "negative", "taper": "-45 deg", "operation": "join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!(rel(volume(&mut s), 9000.0 + 9.0 * PI) < 1e-6, "{}", volume(&mut s));
}

/// A tapered extrude To a curved face ends on that face, as an untapered one does (#15820),
/// not on a flat cap where the profile's middle meets it. A circle r 4 on XY, with or without a
/// hole r 1.5, up to a ball R 10 at z 20. A wall r(z) = r₀ + s·z (s = tan of the taper for the
/// outside, its negative for the hole, which the taper narrows as it grows the outside) meets
/// the ball at z_c, the smaller root of r(z)² + (z − 20)² = R², so the column inside it is the
/// frustum to z_c less the ball's cap below z_c, and the post is the outside's column less the
/// hole's: the volumes below, worked out once from that (z_c 11.335 at +5°, 10.487 at −5°,
/// 10.085 at −15°; the hole's 10.019 at +5°, 10.292 at −5°). Joined to the ball (4188.790)
/// it adds just that. At −15° the outside would close at z 14.9 and at +5° the hole at z 17.1,
/// both inside the ball: the tools only run as far as they must. A circle r 12 is wider than
/// the ball where it starts and still meets it narrowing: at −10° at z_c 16.022, at −20° at
/// 13.095, at −21° at 12.904, closing at z 31.26 just above the ball (its top at z 30); such a
/// tool runs to the ball's far side. Growing at +5°, it holds the whole ball and is refused.
#[test]
fn tapered_extrude_to_a_curved_face_ends_on_it() {
    let (b, c, big_r) = (1.5, 20.0, 10.0);
    let setup = |a: f64, hole: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.sphere", json!({"radius": big_r, "center": [0, 0, c], "body_name": "Ball"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": a}));
        if hole {
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": b}));
        }
        run(&mut s, "sketch.finish", json!({}));
        s
    };
    let ball = 4188.790204786391;
    let measure = |s: &mut Session, body: &str| run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0].clone();
    let topology = |m: &Value| (m["faces"].as_u64(), m["edges"].as_u64(), m["vertices"].as_u64(), m["kernel"]["shells"].as_u64());
    for hole in [false, true] {
        // Untapered, the straight path: the post's faces are its base, its sides and the ball's cap.
        let mut s = setup(4.0, hole);
        run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, c - big_r], "operation": "new", "body_name": "Post"}));
        let straight = topology(&measure(&mut s, "Post"));
        assert_eq!(straight.0, Some(if hole { 4 } else { 3 }), "{straight:?}");
        let cones = if hole { 2 } else { 1 };
        // At −15° the hole would grow into the outside before the ball: no hole there.
        let posts: &[(f64, f64, f64)] = if hole {
            &[(4.0, 5.0, 631.703987706579), (4.0, -5.0, 285.63157703482165)]
        } else {
            &[
                (4.0, 5.0, 669.1892253335005),
                (4.0, -5.0, 408.1381918962213),
                (4.0, -15.0, 241.3566646562573),
                (12.0, -10.0, 4765.092818474139),
                (12.0, -20.0, 3612.7398353298513),
                (12.0, -21.0, 3520.22820600382),
            ]
        };
        for &(a, deg, post) in posts {
            let taper = format!("{deg} deg");
            let mut s = setup(a, hole);
            run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, c - big_r], "taper": taper, "operation": "new", "body_name": "Post"}));
            let m = measure(&mut s, "Post");
            let got = m["volume_mm3"].as_f64().unwrap();
            assert!(rel(got, post) < 1e-4, "{deg} deg, hole {hole}: {got} vs {post}");
            assert_eq!(topology(&m), straight, "{deg} deg, hole {hole}: {m}");
            assert_eq!(m["face_types"], json!({"cone": cones, "plane": 1, "sphere": 1}), "{deg} deg, hole {hole}: only the base is flat: {m}");
            let mut s = setup(a, hole);
            run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, c - big_r], "taper": taper, "operation": "join", "targets": ["Ball"]}));
            assert_eq!(s.model.state().bodies.len(), 1, "{deg} deg, hole {hole}");
            assert!(rel(volume(&mut s), ball + post) < 1e-4, "{deg} deg, hole {hole}: {} vs {}", volume(&mut s), ball + post);
            // The ball's face, less the post's foot; with a hole also the ball's face in the hole.
            let m = measure(&mut s, "Ball");
            assert_eq!(m["face_types"], json!({"cone": cones, "plane": 1, "sphere": cones}), "{deg} deg, hole {hole}: {m}");
            assert_eq!(m["kernel"]["shells"].as_u64(), Some(1), "{deg} deg, hole {hole}: {m}");
        }
    }
    let mut s = setup(12.0, false);
    let p = json!({"sketch": "P", "to": [0, 0, c - big_r], "taper": "5 deg", "operation": "new", "body_name": "Post"});
    let e = s.execute("solid.extrude", &p).unwrap_err().to_string();
    assert!(e.contains("reaches past the To face"), "{e}");
}

/// A feature that joins into a body creates none, and its reply says so; a primitive's reply
/// names the body it made (#374).
#[test]
fn feature_replies_list_only_the_bodies_they_created() {
    let mut s = Session::default();
    let r = run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
    assert_eq!(r["created_bodies"], json!(["Base"]), "{r}");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Boss"}));
    run(&mut s, "sketch.circle.center", json!({"center": [5, 5], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "solid.extrude", json!({"sketch": "Boss", "distance": "15", "operation": "join"}));
    assert_eq!(r["created_bodies"], json!([]), "{r}");
    assert_eq!(r["bodies"], json!(["Base"]), "{r}");
}

/// A feature reply also says which existing bodies it changed and which are gone, so a client
/// that skips the full body list (MCP `batch` with `verbose: false`, #530) still sees every effect.
#[test]
fn feature_replies_list_the_bodies_they_changed_and_removed() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new", "body_name": "B"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new", "body_name": "C"}));
    // A pocket in A changes A only.
    let r = run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 10, "corner": [3, 3, 5], "operation": "cut", "targets": ["A"]}));
    assert_eq!((&r["created_bodies"], &r["changed_bodies"], &r["removed_bodies"]), (&json!([]), &json!(["A"]), &json!([])), "{r}");
    // Joining C into B changes B and removes C.
    let r = run(&mut s, "solid.combine", json!({"target": "B", "tools": ["C"], "operation": "join"}));
    assert_eq!((&r["changed_bodies"], &r["removed_bodies"]), (&json!(["B"]), &json!(["C"])), "{r}");
    // A new body changes nothing else.
    let r = run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [0, 50, 0], "operation": "new", "body_name": "D"}));
    assert_eq!((&r["created_bodies"], &r["changed_bodies"], &r["removed_bodies"]), (&json!(["D"]), &json!([]), &json!([])), "{r}");
}

/// Drafting a cylinder's side face 5° from the base plane makes a cone frustum (#547): radius 10
/// at the base, 10 − 20 · tan 5° at the top.
#[test]
fn draft_on_a_cylinder_side_makes_a_frustum() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20}));
    run(&mut s, "solid.draft", json!({"faces": [[10, 0, 10]], "angle": "5 deg", "neutral": "XY"}));
    let (big, h) = (10.0, 20.0);
    let small = big - h * 5f64.to_radians().det_tan();
    let expect = PI * h / 3.0 * (big * big + big * small + small * small);
    assert!(rel(volume(&mut s), expect) < 1e-3, "{} vs {expect}", volume(&mut s));
}

/// #19686: a 2400 x 1600 x 1000 block with a Ø190 blind hole from the top, 500 deep, its four
/// sides drafted 3° about the base. 3° leans the +X side in by 1000 tan 3° = 52.4 at the top, so a
/// hole whose wall is nearer the side than that is cut through by the drafted side. The draft is
/// made as if before the hole (#32349): for a 10 wall the drafted side opens the hole near the top,
/// the same body as drafting the block first and cutting the hole after. The issue's 0.00002 wall
/// is still refused naming the hole's wall, as the hole cannot be cut again a wall that thin from
/// the side (the cut's boolean fails in its merge, #32349), and the design is left as it was. A 60
/// wall stays clear of the drafted side and builds: the drafted block less the whole hole.
#[test]
fn a_draft_that_cuts_into_a_hole_near_the_side_opens_it_or_is_refused_naming_it() {
    let hole = |s: &mut Session, x: f64| {
        run(s, "solid.cylinder", json!({"radius": 95, "height": 500, "base": [x, 0, 500], "axis": "Z", "operation": "cut", "targets": ["Part"]}));
    };
    let block = |at: Option<f64>| {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({"length": 2400, "width": 1600, "height": 1000, "corner": [-1200, -800, 0], "operation": "new", "body_name": "Part"}),
        );
        if let Some(x) = at {
            hole(&mut s, x);
        }
        s
    };
    let draft = json!({"faces": [[1200, 0, 500], [-1200, 0, 500], [0, 800, 500], [0, -800, 500]], "angle": "3 deg", "neutral": "XY"});
    let one_valid_body = |s: &Session| {
        let state = s.world_state().unwrap();
        assert_eq!(state.bodies.len(), 1);
        assert!(state.bodies[0].body.validity().is_empty(), "{:?}", state.bodies[0].body.validity());
    };

    let mut s = block(Some(1200.0 - 95.0 - 0.00002));
    let features = s.doc.features.len();
    let error = s.execute("solid.draft", &draft).unwrap_err().to_string();
    // The whole sentence, the point and depth between its words, with no run of spaces.
    let words = [
        "draft: the drafted face would cut through the face at (",
        concat!(
            " mm past it without meeting it (a hole's or pocket's wall near the side); ",
            "a draft only extends or trims the faces around the drafted face: use a smaller draft angle, ",
            "or move that face farther from the drafted one"
        ),
    ];
    let (Some(start), Some(end)) = (error.find(words[0]), error.find(words[1])) else { panic!("{error}") };
    let between = &error[start + words[0].len()..end];
    assert!(between.contains("), which reaches at least ") && !error.contains("  "), "{error}");
    assert_eq!(s.doc.features.len(), features, "the draft is not added");

    let x = 1200.0 - 95.0 - 10.0;
    let mut s = block(Some(x));
    run(&mut s, "solid.draft", draft.clone());
    one_valid_body(&s);
    let mut after = block(None);
    run(&mut after, "solid.draft", draft.clone());
    hole(&mut after, x);
    // Below the drafted block's volume less the whole hole: part of the hole is outside it.
    let mut plain = block(None);
    run(&mut plain, "solid.draft", draft.clone());
    let whole = volume(&mut plain) - PI * 95.0 * 95.0 * 500.0;
    let (cut, expect) = (volume(&mut s), volume(&mut after));
    assert!(rel(cut, expect) < 1e-9 && cut > whole + 1e5, "{cut} vs {expect} (whole hole {whole})");

    let mut s = block(Some(1200.0 - 95.0 - 60.0));
    run(&mut s, "solid.draft", draft);
    one_valid_body(&s);
    assert!(rel(volume(&mut s), whole) < 1e-9, "{} vs {whole}", volume(&mut s));
}

/// The copies added after a rename keep their numbers through undo/redo, save/reopen and a
/// further count change; lowering the count drops the last copies (#372).
#[test]
fn pattern_copies_added_after_a_rename_keep_their_numbers() {
    let mut s = Session::default();
    let names = |s: &Session| -> Vec<String> { s.model.state().bodies.iter().map(|b| b.name.clone()).collect() };
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "X"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["X"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "name": "Pat"}));
    run(&mut s, "body.rename", json!({"body": "X (2)", "name": "Second"}));
    run(&mut s, "timeline.edit", json!({"feature": "Pat", "set": {"pattern": {"count1": "5"}}}));
    assert_eq!(names(&s), ["X", "Second", "X (3)", "X (4)", "X (5)"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(names(&s), ["X", "Second", "X (3)"]);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(names(&s), ["X", "Second", "X (3)", "X (4)", "X (5)"]);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(names(&reopened), ["X", "Second", "X (3)", "X (4)", "X (5)"]);
    run(&mut s, "timeline.edit", json!({"feature": "Pat", "set": {"pattern": {"count1": "2"}}}));
    assert_eq!(names(&s), ["X", "Second"]);
}

/// What a body of the #12114 tests is and where: the box is 10 mm across, the post 6 mm; and its
/// centre in x.
fn pattern_box_or_post(s: &mut Session, body: &str) -> (&'static str, f64) {
    let m = run(s, "inspect.measure", json!({"bodies": [body]}));
    let bbox = &m["bodies"][0]["bbox"];
    let (min, max) = (bbox["min"][0].as_f64().unwrap_or(f64::NAN), bbox["max"][0].as_f64().unwrap_or(f64::NAN));
    (if max - min > 8.0 { "box" } else { "post" }, ((min + max) / 2.0).round())
}

/// A pattern of two bodies keeps each copy's name with its own source and place when the count
/// goes up or down, through undo, reopening and a change to the bodies it copies (#12114).
#[test]
fn pattern_copies_of_several_bodies_keep_their_names_when_the_count_changes() {
    let mut s = Session::default();
    let names = |s: &Session| -> Vec<String> { s.model.state().bodies.iter().map(|b| b.name.clone()).collect() };
    let shape = pattern_box_or_post;
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": ""}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new_body", "body_name": "Base"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20, "base": [0, 0, 10], "operation": "new_body", "body_name": "Post"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Base", "Post"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 30, "name": "Pat"}));
    run(&mut s, "body.rename", json!({"body": "Post (2)", "name": "Lens"}));
    assert_eq!(names(&s), ["Base", "Post", "Base (2)", "Lens"]);

    run(&mut s, "parameters.change", json!({"name": "n", "expression": "4"}));
    // The new post copies are numbered as a single body's are (#372); what matters here is that
    // every name stays with its own source and place.
    assert_eq!(names(&s), ["Base", "Post", "Base (2)", "Base (3)", "Base (4)", "Lens", "Post (2)", "Post (3)"]);
    let expect = [("Base (2)", ("box", 30.0)), ("Base (4)", ("box", 90.0)), ("Lens", ("post", 30.0)), ("Post (3)", ("post", 90.0))];
    for (body, want) in expect {
        assert_eq!(shape(&mut s, body), want, "{body}");
    }

    run(&mut s, "parameters.change", json!({"name": "n", "expression": "3"}));
    assert_eq!(names(&s), ["Base", "Post", "Base (2)", "Base (3)", "Lens", "Post (2)"]);
    assert_eq!(shape(&mut s, "Lens"), ("post", 30.0));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(names(&s), ["Base", "Post", "Base (2)", "Base (3)", "Base (4)", "Lens", "Post (2)", "Post (3)"]);
    run(&mut s, "edit.redo", json!({}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(names(&reopened), ["Base", "Post", "Base (2)", "Base (3)", "Lens", "Post (2)"]);

    // Copying only the post now: the post's copies keep their names.
    run(&mut s, "timeline.edit", json!({"feature": "Pat", "set": {"bodies": ["Post"]}}));
    assert_eq!(names(&s), ["Base", "Post", "Lens", "Post (2)"]);
    assert_eq!(shape(&mut s, "Lens"), ("post", 30.0));
    assert_eq!(shape(&mut s, "Post (2)"), ("post", 60.0));
}

/// A design saved before #12114 whose two-body Pattern went from count 4 to 3 kept all six names
/// and read them in the order its copies were made, so the post at x = 30 was `Base (4)`. It
/// opens with the names it was saved with, and from then on a count change keeps each name with
/// its copy.
#[test]
fn an_older_pattern_of_several_bodies_opens_with_the_names_it_was_saved_with() {
    let mut s = Session::default();
    let names = |s: &Session| -> Vec<String> { s.model.state().bodies.iter().map(|b| b.name.clone()).collect() };
    let shape = pattern_box_or_post;
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new_body", "body_name": "Base"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20, "base": [0, 0, 10], "operation": "new_body", "body_name": "Post"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Base", "Post"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 30, "name": "Pat"}));
    // The file as an older build saved it: without this change, and with the names it stored.
    let mut file: serde_json::Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    if let Some(pending) = file["format_pending"].as_array_mut() {
        pending.retain(|change| change != "pattern-names-by-source");
    }
    // 0.42.0 folded the change into format 56, so a build before it wrote 55.
    file["format"] = serde_json::Value::String(solidcraft_doc::format::format_string(55));
    file.as_object_mut().unwrap().remove("format_pending");
    let pattern = file["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Pat").unwrap();
    pattern["body_names"] = json!(["Base (2)", "Base (3)", "Base (4)", "Post (2)", "Post (3)", "Post (4)"]);
    let doc = solidcraft_doc::Document::from_json(&file.to_string()).unwrap();
    assert!(doc.features.iter().any(|f| f.name == "Pat" && f.pattern_names_in_order));

    let mut s = Session::opened_at(doc, None, None);
    assert_eq!(names(&s), ["Base", "Post", "Base (2)", "Base (3)", "Base (4)", "Post (2)"]);
    assert_eq!(shape(&mut s, "Base (4)"), ("post", 30.0));
    assert_eq!(shape(&mut s, "Post (2)"), ("post", 60.0));
    // Opening stored the names as the copies have them, to be read source by source.
    let pattern = s.doc.features.iter().find(|f| f.name == "Pat").unwrap();
    assert!(!pattern.pattern_names_in_order);
    assert_eq!(pattern.body_names, ["Base (2)", "Base (3)", "Base (4)", "Post (2)"]);

    run(&mut s, "parameters.change", json!({"name": "n", "expression": "4"}));
    assert_eq!(shape(&mut s, "Base (3)"), ("box", 60.0));
    assert_eq!(shape(&mut s, "Base (4)"), ("post", 30.0));
    assert_eq!(shape(&mut s, "Post (2)"), ("post", 60.0));
    assert_eq!(names(&s).len(), 8);
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "2"}));
    assert_eq!(names(&s), ["Base", "Post", "Base (2)", "Base (4)"]);
    assert_eq!(shape(&mut s, "Base (4)"), ("post", 30.0));
}

/// A design made in memory whose two-body Pattern stored only some of its copies' names: the
/// first command changes the bodies it copies, before any command stored the names. The copies
/// it still makes keep their own names, not the names of the source it no longer copies (#12114).
#[test]
fn a_pattern_edited_before_its_names_were_stored_keeps_each_name_with_its_source() {
    let mut s = Session::default();
    let names = |s: &Session| -> Vec<String> { s.model.state().bodies.iter().map(|b| b.name.clone()).collect() };
    let shape = pattern_box_or_post;
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new_body", "body_name": "Base"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20, "base": [0, 0, 10], "operation": "new_body", "body_name": "Post"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Base", "Post"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30, "name": "Pat"}));
    let mut doc = (*s.doc).clone();
    if let Some(f) = doc.features.iter_mut().find(|f| f.name == "Pat") {
        f.body_names = ["Base (2)", "Base (3)", "Lens"].map(String::from).to_vec();
    }
    let mut s = Session::new(doc);
    assert_eq!(names(&s), ["Base", "Post", "Base (2)", "Base (3)", "Lens", "Post (2)"]);

    run(&mut s, "timeline.edit", json!({"feature": "Pat", "set": {"bodies": ["Post"]}}));
    assert_eq!(names(&s), ["Base", "Post", "Lens", "Post (2)"]);
    assert_eq!(shape(&mut s, "Lens"), ("post", 30.0));
    assert_eq!(shape(&mut s, "Post (2)"), ("post", 60.0));
}

/// Names an edit gives a Pattern of two bodies name its copies in the order they are made, as
/// before #12114: a shorter list names the first copies, and the names stay through the store
/// that follows the edit and through reopening.
#[test]
fn names_an_edit_gives_a_pattern_of_two_bodies_name_its_copies_in_order() {
    let mut s = Session::default();
    let names = |s: &Session| -> Vec<String> { s.model.state().bodies.iter().map(|b| b.name.clone()).collect() };
    let shape = pattern_box_or_post;
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new_body", "body_name": "Base"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20, "base": [0, 0, 10], "operation": "new_body", "body_name": "Post"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Base", "Post"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30, "name": "Pat"}));

    run(&mut s, "timeline.edit", json!({"feature": "Pat", "set": {"body_names": ["Custom"]}}));
    assert_eq!(shape(&mut s, "Custom"), ("box", 30.0), "{:?}", names(&s));

    run(&mut s, "timeline.edit", json!({"feature": "Pat", "set": {"body_names": ["Left", "Right"]}}));
    assert_eq!(shape(&mut s, "Left"), ("box", 30.0), "{:?}", names(&s));
    assert_eq!(shape(&mut s, "Right"), ("box", 60.0), "{:?}", names(&s));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(names(&reopened), names(&s));

    // Names given with a change to the bodies are the new copies' names, in order, even when one
    // source is left: they are not moved by source as the stored names are.
    run(&mut s, "timeline.edit", json!({"feature": "Pat", "set": {"bodies": ["Post"], "body_names": ["Left", "Right"]}}));
    assert_eq!(shape(&mut s, "Left"), ("post", 30.0), "{:?}", names(&s));
    assert_eq!(shape(&mut s, "Right"), ("post", 60.0), "{:?}", names(&s));

    // Names given that are the very names stored are still given: read in order, not moved.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new_body", "body_name": "Base"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20, "base": [0, 0, 10], "operation": "new_body", "body_name": "Post"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Base", "Post"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30, "name": "Pat"}));
    run(&mut s, "timeline.edit", json!({"feature": "Pat", "set": {"body_names": ["Left", "Right"]}}));
    assert_eq!(s.doc.find_feature("Pat").map(|f| f.body_names.clone()), Some(vec!["Left".to_string(), "Right".to_string()]));
    run(&mut s, "timeline.edit", json!({"feature": "Pat", "set": {"bodies": ["Post"], "body_names": ["Left", "Right"]}}));
    assert_eq!(shape(&mut s, "Left"), ("post", 30.0), "{:?}", names(&s));
}

/// A sketch side drawn as two collinear lines extrudes into one flat face, not two with an edge
/// between them (#1788); the face is named from the first line and answers to the second.
#[test]
fn a_side_drawn_in_two_collinear_pieces_extrudes_into_one_face() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [20, 0], [20, 10], [0, 10], [0, 0]]}));
    let pieces: Vec<String> = r["created"]["curves"].as_array().into_iter().flatten().take(2).filter_map(|c| c.as_str().map(String::from)).collect();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    let faces = |s: &mut Session| run(s, "model.faces", json!({"body": "Body1"}))["faces"].as_array().cloned().unwrap_or_default();
    let f = faces(&mut s);
    assert_eq!(f.len(), 6, "a box has six faces: {f:?}");
    assert_eq!(run(&mut s, "inspect.measure", json!({}))["bodies"][0]["kernel"]["faces"], 6);
    let names: Vec<&str> = f.iter().filter_map(|x| x["name"].as_str()).collect();
    assert!(names.contains(&format!("F2:side:{}", pieces[0]).as_str()), "{names:?}");
    // The extrude made the side from both pieces: the second piece's role names that very face
    // too, so an edge named after it is that edge.
    let st = s.model.state();
    let body = st.body("Body1").unwrap();
    let edge = format!("F2:side:{}|F2:top", pieces[1]);
    let at = solidcraft_doc::naming::find_edge(body, &edge, cad_values::Vec3::new(15.0, 0.0, 5.0)).unwrap();
    assert!(at.y.abs() < 1e-9 && (at.z - 5.0).abs() < 1e-9, "{edge} at {at:?}");
    // A sketch attaches to the joined side as to any side.
    assert_eq!(run(&mut s, "sketch.create", json!({"plane": {"face": [15, 0, 2.5]}}))["attachment"], "exact_face");
    run(&mut s, "sketch.finish", json!({}));
}

/// A sketch made on the second piece's face while the side was two faces (as in a design saved
/// before #1788) stays attached once the side is straight and extrudes into one face.
#[test]
fn a_sketch_on_one_piece_stays_attached_when_the_side_joins() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, -2], [20, 0], [20, 10], [0, 10], [0, 0]]}));
    let first = r["created"]["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    let faces = |s: &mut Session| run(s, "model.faces", json!({"body": "Body1"}))["faces"].as_array().map(Vec::len).unwrap_or(0);
    assert_eq!(faces(&mut s), 7);
    assert_eq!(run(&mut s, "sketch.create", json!({"plane": {"face": [15, -1, 2.5]}}))["attachment"], "exact_face");
    run(&mut s, "sketch.circle.center", json!({"center": [5, 2.5], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.edit", json!({"sketch": "Sketch1"}));
    run(&mut s, "sketch.move_point", json!({"point": format!("{first}.end"), "to": [10, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(faces(&mut s), 6, "the side is straight now: one face");
    let sketch = run(&mut s, "timeline.inspect", json!({"feature": "Sketch2"}));
    assert!(sketch["error"].is_null() && sketch["warning"].is_null(), "{sketch}");
}

/// With a taper too, a side drawn in two collinear pieces extrudes into one face (#1788).
#[test]
fn a_tapered_side_drawn_in_two_collinear_pieces_is_one_face() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [20, 0], [20, 10], [0, 10], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "taper": "5 deg"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["kernel"]["faces"], 6, "{m}");
}

/// #3044: renaming a body of an imported assembly (a part placed twice, so the file has more
/// solids than the part has bodies) evaluates nothing, not even the file again, and leaves the
/// model evaluating the renamed design gives; undo does the same.
#[test]
fn renaming_an_imported_assembly_body_reads_nothing_again() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-rename-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut a = Session::default();
    run(&mut a, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut a, "solid.box", json!({"length": 4, "width": 4, "height": 4, "center": [30, 0, 2], "operation": "new", "body_name": "Pin"}));
    run(&mut a, "component.from_bodies", json!({"bodies": ["Cube"]}));
    run(&mut a, "occurrence.copy", json!({"component": "Cube", "translate": [0, 40, 0]}));
    let p = dir.join("Assembly.step");
    run(&mut a, "file.export", json!({"path": p.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": p.to_string_lossy()}));
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let before = names(&s);
    let body = before.first().cloned().unwrap();
    s.evaluations = 0;
    run(&mut s, "body.rename", json!({"body": body, "name": "Renamed"}));
    assert_eq!(s.evaluations, 0, "a rename evaluates nothing");
    let after = names(&s);
    assert_eq!(after.first().map(String::as_str), Some("Renamed"));
    assert_eq!(after.len(), before.len());
    let mut fresh = Session::new((*s.doc).clone());
    fresh.refresh();
    assert_eq!(names(&fresh), after, "the same names as evaluating the renamed design");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(names(&s), before);
    assert_eq!(s.evaluations, 0, "nor does its undo");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Renaming one of an imported file's solids whose siblings are numbered after it (`Bolt` beside
/// `Bolt (2)`, as the solids of a STEP file with one label are built) evaluates nothing either: the
/// rename keeps the siblings' names, so the model is the one evaluating the renamed design gives.
#[test]
fn renaming_an_imported_body_with_numbered_siblings_evaluates_nothing() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-rename-siblings-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut a = Session::default();
    run(&mut a, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Bolt"}));
    run(&mut a, "solid.box", json!({"length": 4, "width": 4, "height": 4, "center": [30, 0, 2], "operation": "new", "body_name": "Bolt (2)"}));
    let p = dir.join("Bolts.step");
    run(&mut a, "file.export", json!({"path": p.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": p.to_string_lossy()}));
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let before = names(&s);
    let first = before.iter().find(|n| !n.ends_with(" (2)")).cloned().unwrap();
    assert!(before.contains(&format!("{first} (2)")), "a sibling numbered after it: {before:?}");
    s.evaluations = 0;
    run(&mut s, "body.rename", json!({"body": first, "name": "Renamed"}));
    assert_eq!(s.evaluations, 0, "a rename evaluates nothing");
    let after = names(&s);
    assert!(after.contains(&"Renamed".to_string()) && after.contains(&format!("{first} (2)")), "{after:?}");
    let mut fresh = Session::new((*s.doc).clone());
    fresh.refresh();
    assert_eq!(names(&fresh), after, "the same names as evaluating the renamed design");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(names(&s), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(names(&s), after);
    assert_eq!(s.evaluations, 0, "nor do its undo and redo");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #2467: renaming a body that later features change (a hole patterned over it, then a chamfer)
/// evaluates nothing, and leaves the bodies, volumes and face names evaluating the renamed
/// design gives; undo and redo do the same.
#[test]
fn renaming_a_body_later_features_change_evaluates_nothing() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 12, 10], "diameter": 5, "type": "counterbore", "cb_diameter": 9, "cb_depth": 3, "name": "Hole1"}),
    );
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25, "dir2": [0, 1, 0], "count2": 2, "spacing2": 25}),
    );
    run(&mut s, "solid.chamfer", json!({"edges": [[40, 0, 10], [80, 25, 10]], "distance": 1}));
    let looks = |st: &solidcraft_doc::ModelState| {
        st.bodies.iter().map(|b| (b.name.clone(), (*solidcraft_doc::naming::face_names(b)).clone())).collect::<Vec<_>>()
    };
    let before = looks(&s.model.state());
    let v = body_volume(&s.model.state());
    let old = before.first().map(|b| b.0.clone()).unwrap();
    s.evaluations = 0;
    run(&mut s, "body.rename", json!({"body": old, "name": "Plate"}));
    assert_eq!(s.evaluations, 0, "a rename evaluates nothing");
    let after = looks(&s.model.state());
    assert_eq!(after.first().map(|b| b.0.as_str()), Some("Plate"));
    let mut fresh = Session::new((*s.doc).clone());
    fresh.refresh();
    assert_eq!(looks(&fresh.model.state()), after, "the bodies and face names evaluating the renamed design gives");
    assert!(rel(body_volume(&fresh.model.state()), v) < 1e-9);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(looks(&s.model.state()), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(looks(&s.model.state()), after);
    assert_eq!(s.evaluations, 0, "nor do its undo and redo");
}

/// A body given the name a failed feature asks for is not only renamed: the feature finds the
/// body again and builds. Undoing a rename that broke a later cut puts the cut back, and so does
/// renaming the body back by hand.
#[test]
fn a_rename_to_the_name_a_failed_feature_asks_for_builds_it_again() {
    for back in ["edit.undo", "body.rename"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name": "Base", "body_name": "Plate", "length": 10, "width": 10, "height": 10}));
        let pocket =
            run(&mut s, "solid.box", json!({"corner": [2, 2, 2], "length": 3, "width": 3, "height": 3, "operation": "cut", "targets": "Plate"}));
        let pocket = pocket["feature"].as_u64().unwrap();
        let error = |s: &Session| s.model.result(pocket).and_then(|r| r.error.clone());
        assert_eq!(error(&s), None);
        let cut = body_volume(&s.model.state());
        assert!(rel(cut, 973.0) < 1e-9, "{cut}");
        run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"body_names": ["Renamed"]}}));
        assert!(error(&s).is_some(), "the pocket no longer finds Plate");
        match back {
            "edit.undo" => run(&mut s, "edit.undo", json!({})),
            _ => run(&mut s, "body.rename", json!({"body": "Renamed", "name": "Plate"})),
        };
        assert_eq!(error(&s), None, "{back}");
        assert!(rel(body_volume(&s.model.state()), cut) < 1e-9, "{back}: {}", body_volume(&s.model.state()));
        let mut fresh = Session::new((*s.doc).clone());
        fresh.refresh();
        assert!(rel(body_volume(&fresh.model.state()), cut) < 1e-9, "{back}: the design evaluated afresh");
    }
}

/// #12657: renaming a body that a split cut in two, after many features changed it, evaluates
/// nothing: the split's other piece (`Caisson (1)`) keeps its name, which the split stores, so
/// the model is the one evaluating the renamed design gives. Undo and redo do the same.
#[test]
fn renaming_a_split_body_evaluates_nothing() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 300, "width": 200, "height": 160, "center": [0, 0, 80], "body_name": "Caisson"}));
    run(&mut s, "solid.shell", json!({"faces": [[0, 0, 160]], "thickness": 4, "body": "Caisson"}));
    for i in 0..3 {
        let base = [-140 + i * 14, -103, 20];
        run(
            &mut s,
            "solid.cylinder",
            json!({"diameter": 4.5, "height": 10, "base": base, "axis": [0, 1, 0], "operation": "cut", "targets": ["Caisson"]}),
        );
    }
    run(&mut s, "solid.split_body", json!({"body": "Caisson", "plane": {"origin": [0, 0, 80], "normal": [0, 0, 1]}}));
    let looks = |st: &solidcraft_doc::ModelState| {
        st.bodies.iter().map(|b| (b.name.clone(), (*solidcraft_doc::naming::face_names(b)).clone())).collect::<Vec<_>>()
    };
    let before = looks(&s.model.state());
    assert!(before.iter().any(|b| b.0 == "Caisson (1)"), "{:?}", before.iter().map(|b| &b.0).collect::<Vec<_>>());
    let v = body_volume(&s.model.state());
    s.evaluations = 0;
    run(&mut s, "body.rename", json!({"body": "Caisson", "name": "Haut"}));
    assert_eq!(s.evaluations, 0, "a rename evaluates nothing");
    let after = looks(&s.model.state());
    assert!(
        after.iter().any(|b| b.0 == "Haut") && after.iter().any(|b| b.0 == "Caisson (1)"),
        "{:?}",
        after.iter().map(|b| &b.0).collect::<Vec<_>>()
    );
    let mut fresh = Session::new((*s.doc).clone());
    fresh.refresh();
    assert_eq!(looks(&fresh.model.state()), after, "the bodies and face names evaluating the renamed design gives");
    assert!(rel(body_volume(&fresh.model.state()), v) < 1e-9);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(looks(&s.model.state()), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(looks(&s.model.state()), after);
    assert_eq!(s.evaluations, 0, "nor do its undo and redo");
}

/// A body whose name later bodies' names are worked out from (`X` patterned into `X (2)`) keeps
/// the same copies and face names as opening the renamed design.
#[test]
fn renaming_a_body_keeps_its_copies_consistent_with_rebuilding() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "X"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["X"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert!(names(&s).iter().any(|n| n.starts_with("X (")), "{:?}", names(&s));
    run(&mut s, "body.rename", json!({"body": "X", "name": "First"}));
    let mut fresh = Session::new((*s.doc).clone());
    fresh.refresh();
    assert_eq!(names(&fresh), names(&s));
    for (a, b) in fresh.model.state().bodies.iter().zip(&s.model.state().bodies) {
        assert_eq!(solidcraft_doc::naming::face_names(a), solidcraft_doc::naming::face_names(b));
    }
}

/// Renaming a feature that a later feature's warning names gives the warning the new name, as
/// building the renamed design does: a mirror of a suppressed feature says it is not copied.
#[test]
fn renaming_a_feature_a_warning_names_renames_it_in_the_warning() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 6, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [9, 8, 6], "direction": [0, 0, -1], "diameter": 4, "name": "Bore"}));
    run(&mut s, "solid.hole", json!({"position": [25, 8, 6], "direction": [0, 0, -1], "diameter": 4, "name": "Vent"}));
    run(&mut s, "solid.mirror", json!({"features": ["Bore", "Vent"], "plane": {"origin": [0, 15, 0], "normal": [0, 1, 0]}, "name": "Twin"}));
    run(&mut s, "timeline.suppress", json!({"features": ["Bore"], "suppressed": true}));
    let warning = |s: &Session| s.model.results.iter().find(|r| r.name == "Twin").and_then(|r| r.warning.clone());
    assert_eq!(warning(&s).as_deref(), Some("`Bore` suppressed and not copied"));
    run(&mut s, "timeline.rename", json!({"feature": "Bore", "name": "Drill"}));
    assert_eq!(warning(&s).as_deref(), Some("`Drill` suppressed and not copied"));
    let mut fresh = Session::new((*s.doc).clone());
    fresh.refresh();
    assert_eq!(warning(&fresh), warning(&s));
}

/// #3044: on a design with thousands of bodies the cheap commands stay cheap: showing, hiding,
/// selecting, colouring and renaming a body or a feature, and undoing them, recompute no feature
/// (renames don't even look over the timeline) and leave every body's display mesh as it was, so
/// nothing is meshed or uploaded again.
#[test]
fn cheap_commands_on_thousands_of_bodies_evaluate_nothing() {
    let mut s = Session::default();
    for k in 0..2 {
        run(
            &mut s,
            "solid.box",
            json!({"length": 4, "width": 4, "height": 4, "center": [0, 6 * k, 2], "operation": "new", "name": format!("Seed{k}")}),
        );
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features": [format!("Seed{k}")], "dir1": [1, 0, 0], "count1": 1000, "spacing1": 6, "name": format!("Row{k}")}),
        );
    }
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 2000);
    let meshes = |s: &Session| s.model.state().bodies.iter().map(|b| std::sync::Arc::as_ptr(&b.mesh())).collect::<Vec<_>>();
    let shown = meshes(&s);
    s.refresh();
    for (command, params) in [
        ("select.set", json!({"items": [{"type": "body", "name": "Body7"}]})),
        ("browser.visibility", json!({"visible": false, "items": ["Body7"]})),
        ("browser.visibility", json!({"visible": true, "items": ["Body7"]})),
        ("appearance.assign", json!({"bodies": ["Body7"], "appearance": "Aluminum - Satin"})),
        ("body.rename", json!({"body": "Body7", "name": "Renamed"})),
        ("timeline.rename", json!({"feature": "Row1", "name": "Second row"})),
        ("edit.undo", json!({})),
        ("edit.undo", json!({})),
        ("edit.redo", json!({})),
    ] {
        s.evaluations = 0;
        run(&mut s, command, params);
        // Renames are followed in the model; the rest may look over the timeline, which then
        // finds every result as it was.
        assert_eq!(s.model.last_recomputed, 0, "{command} recomputed a feature");
        if command.ends_with("rename") {
            assert_eq!(s.evaluations, 0, "{command} evaluated the design");
        }
    }
    assert_eq!(meshes(&s), shown, "every body keeps its mesh");
}

/// #611: renaming a parameter changes no value, so it recomputes no feature, and nor do its
/// undo and redo: the design is the one evaluating the renamed design gives, with the same
/// bodies and volume. A parameter another parameter is worked out from is renamed the same way.
/// A rename that also changes a value is evaluated.
#[test]
fn renaming_a_parameter_recomputes_nothing() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "40", "unit": "mm"}));
    run(&mut s, "parameters.add", json!({"name": "hole", "expression": "w / 10"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": "w", "width": 20, "height": 5, "body_name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": "hole", "height": 7, "base": [4, 4, -1], "operation": "cut", "targets": ["Plate"], "name": "Hole"}),
    );
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 4, "spacing1": "w / 4", "name": "Holes"}));
    let fresh = |s: &Session| {
        let mut f = Session::new((*s.doc).clone());
        (volume(&mut f), f.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>())
    };
    let bodies = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let shown = (volume(&mut s), bodies(&s));
    let length = |s: &Session| {
        let f = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap();
        serde_json::to_value(&f.kind).unwrap()["length"].clone()
    };
    for (command, params) in [
        ("parameters.rename", json!({"name": "w", "new_name": "plate_w"})),
        ("parameters.rename", json!({"name": "hole", "new_name": "hole_d"})),
        ("edit.undo", json!({})),
        ("edit.undo", json!({})),
        ("edit.redo", json!({})),
    ] {
        s.evaluations = 0;
        run(&mut s, command, params);
        assert_eq!(s.model.last_recomputed, 0, "{command} recomputed a feature");
        assert_eq!(s.evaluations, 0, "{command} evaluated the design");
        assert_eq!((volume(&mut s), bodies(&s)), shown, "{command} kept the design");
        assert_eq!(fresh(&s), shown, "{command}: evaluating the design gives the same");
    }
    assert_eq!(length(&s), json!("plate_w"));
    assert_eq!(s.doc.param("hole").map(|p| p.expr.as_str()), Some("plate_w / 10"));

    // A rename that also changes a value builds the design again.
    let before = s.doc.clone();
    let mut changed = (*before).clone();
    changed.rename_param("plate_w", "w").unwrap();
    changed.set_param("w", "60 mm", None, None).unwrap();
    s.doc = std::sync::Arc::new(changed);
    s.refresh_from(&before, false);
    assert!(s.model.last_recomputed > 0, "a changed value is evaluated");
    let moved = (volume(&mut s), bodies(&s));
    assert_eq!(fresh(&s), moved);
    assert!(rel(moved.0, shown.0) > 0.1, "{} vs {}", moved.0, shown.0);
}

/// #611: a rename that reaches a sketch (the parameter a dimension or a point reads, a
/// dimension's own parameter) keeps every result too: the solved sketches the model keeps take
/// the new name as evaluating the renamed design solves them, and the next value change builds
/// what evaluating it builds.
#[test]
fn renaming_a_parameter_a_sketch_reads_recomputes_nothing() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "40", "unit": "mm"}));
    run(&mut s, "parameters.add", json!({"name": "hole", "expression": "w / 10"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    let out = run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command": "sketch.rectangle.center", "params": {"center": [0, 0], "corner": [20, 10]}, "dimensions": {"width": "w", "height": 20}}),
    );
    let width = out["dimensions"]["width"]["param"].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 5, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    run(&mut s, "sketch.line", json!({"points": [[-2, -2], ["hole", -2], ["hole", 2], [-2, 2]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 10, "operation": "cut", "name": "Cut"}));
    let sketches = |s: &Session| {
        let drawn = s.doc.features.iter().filter_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Sketch { sketch, .. } => Some(serde_json::to_string(sketch).unwrap()),
            _ => None,
        });
        drawn.collect::<Vec<_>>()
    };
    // What each result keeps that evaluating the design again gives, to the bit: its outcome, and
    // the bodies, solved sketches and construction geometry after it.
    let model = |m: &solidcraft_doc::Model| {
        let result = |r: &solidcraft_doc::FeatureResult| {
            let st = &r.state;
            let bodies = st.bodies.iter().map(|b| (&b.name, b.feature, b.component)).collect::<Vec<_>>();
            let outcome = format!("{} {} {:?} {:?} {}", r.id, r.name, r.error, r.warning, r.skipped);
            format!("{outcome} {bodies:?} {:?} {:?} {:?}", st.sketches, st.sketch_copies, st.construct)
        };
        m.results.iter().map(result).collect::<Vec<_>>()
    };
    let fresh = |s: &Session| {
        let mut f = Session::new((*s.doc).clone());
        (volume(&mut f), model(&f.model))
    };
    // Where the model a design file keeps differs from a fresh session's, less the times and the
    // bodies' cache keys (a key digests the definition that made the body, names included).
    let saved_differences = |s: &Session| {
        fn walk(a: &Value, b: &Value, at: String, out: &mut Vec<String>) {
            match (a, b) {
                (Value::Object(x), Value::Object(y)) => {
                    let keys = x.keys().chain(y.keys()).filter(|k| !matches!(k.as_str(), "ms" | "key"));
                    for k in keys.collect::<std::collections::BTreeSet<_>>() {
                        walk(x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null), format!("{at}.{k}"), out);
                    }
                }
                (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
                    for (i, (p, q)) in x.iter().zip(y).enumerate() {
                        walk(p, q, format!("{at}[{i}]"), out);
                    }
                }
                _ if a != b => out.push(format!("{at}: {a} vs {b}")),
                _ => {}
            }
        }
        let records = |s: &Session| s.model.saved(&s.doc).map(|m| m.records).unwrap_or(Value::Null);
        let mut out = Vec::new();
        walk(&records(s), &records(&Session::new((*s.doc).clone())), String::new(), &mut out);
        out
    };
    // A design built command by command already keeps a little apart from a fresh evaluation of
    // it (which body names are reserved): a rename adds no difference.
    let apart = saved_differences(&s);
    for (command, params, sketch_renamed) in [
        ("parameters.rename", json!({"name": "w", "new_name": "plate_w"}), false),
        ("parameters.rename", json!({"name": "hole", "new_name": "hole_d"}), true),
        ("parameters.rename", json!({"name": width, "new_name": "base_w"}), true),
        ("edit.undo", json!({}), true),
        ("edit.undo", json!({}), true),
        ("edit.redo", json!({}), true),
        ("edit.redo", json!({}), true),
    ] {
        let drawn = sketches(&s);
        s.evaluations = 0;
        run(&mut s, command, params);
        assert_eq!(drawn != sketches(&s), sketch_renamed, "{command} renamed in a sketch");
        assert_eq!(s.model.last_recomputed, 0, "{command} recomputed a feature");
        assert_eq!(s.evaluations, 0, "{command} evaluated the design");
        assert_eq!((volume(&mut s), model(&s.model)), fresh(&s), "{command}: the model is the renamed design's");
        assert_eq!(saved_differences(&s), apart, "{command}: the saved model is the renamed design's");
        // Evaluating the design again reuses every result: each fingerprint is the renamed design's.
        s.refresh();
        assert_eq!(s.model.last_recomputed, 0, "{command}: a result kept an old fingerprint");
    }
    assert_eq!(s.doc.param("hole_d").map(|p| p.expr.as_str()), Some("plate_w / 10"));
    assert_eq!(s.doc.param("base_w").map(|p| p.expr.as_str()), Some("plate_w"));

    // The next value change builds what evaluating the design builds, from the renamed sketches.
    let shown = volume(&mut s);
    let r = run(&mut s, "parameters.change", json!({"name": "plate_w", "expression": "60 mm"}));
    assert!(r["recomputed"].as_u64().is_some_and(|n| n > 0), "a changed value is evaluated: {r}");
    let moved = (volume(&mut s), model(&s.model));
    assert_eq!(moved, fresh(&s));
    assert!(rel(moved.0, shown) > 0.1, "{} vs {shown}", moved.0);
}

/// #611: an equation curve's variable hides a parameter of its name, so renaming the parameter a
/// formula reads to the variable's name changes what the formula reads (`y = a * t` becomes
/// `y = t * t`): the curve is placed where evaluating the renamed design places it.
#[test]
fn renaming_a_parameter_to_an_equation_curves_variable_places_the_curve_again() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "a", "expression": "2"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "a * t", "start": 0, "end": 4}));
    let curve = r["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let solved = |s: &Session| format!("{:?}", s.model.state().sketches);
    let shown = solved(&s);
    run(&mut s, "parameters.rename", json!({"name": "a", "new_name": "t"}));
    let f = s.doc.find_feature("S").unwrap().id;
    assert_eq!(s.doc.sketch(f).unwrap().equation_of(&curve).unwrap().y, "t * t");
    assert_eq!(solved(&s), solved(&Session::new((*s.doc).clone())), "the curve is the renamed design's");
    assert_ne!(solved(&s), shown, "y = t * t is not y = 2 * t");
}

/// #3397: a new, empty component changes nothing a feature reads, so creating one recomputes
/// nothing, the first component of a design included: not a targeted cut, a Combine, a To
/// Object extrude or a sketch on a face without a construction certificate (a legacy face
/// plane, which reads every placed body), all of which read placements.
#[test]
fn creating_a_component_recomputes_nothing() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10, "operation": "new", "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 8, "height": 12, "base": [15, 15, -1], "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 30, "height": 20, "corner": [0, 0, 10], "operation": "new", "body_name": "Tab"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Tab"], "operation": "join"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Post sketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [25, 25], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Post sketch", "to": [25, 25, 10], "operation": "new", "body_name": "Post"}));
    // A sketch on a face without a construction certificate: a face extrude on a plate, saved
    // as a design from before face attachments were certified (no anchor), and reopened.
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [200, 0, 0], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.extrude", json!({"face": [240, 40, 10], "distance": 1, "operation": "join", "name": "Face layer"}));
    let mut legacy = (*s.doc).clone();
    let mut legacy_face = false;
    for f in &mut legacy.features {
        if let solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { anchor, .. }, .. } = &mut f.kind {
            *anchor = None;
            legacy_face = true;
        }
    }
    assert!(legacy_face, "the face extrude's sketch is on a face plane");
    let mut s = Session::new(solidcraft_doc::Document::from_json(&legacy.to_json()).unwrap());
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "the legacy design evaluates");
    for name in ["First", "Second"] {
        run(&mut s, "component.create", json!({"name": name}));
        assert_eq!(s.model.last_recomputed, 0, "creating {name} recomputed a feature");
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
}

#[test]
fn parallel_pipe_large_nominals_support_shallow_and_thin_cylindrical_holes() {
    for designation in ["G 1", "Rp 1"] {
        for (height, depth) in [(15.0, Some(3.0)), (5.0, None)] {
            let mut s = crate::Session::default();
            s.execute("solid.box", &format!(r#"{{"length":80,"width":80,"height":{height},"body_name":"Plate"}}"#).parse().unwrap()).unwrap();
            let depth_json = depth.map(|d| format!(r#", "depth":{d}"#)).unwrap_or_default();
            let result =
                s.execute("solid.hole", &format!(r#"{{"position":[40,40,{height}],"thread":"{designation}"{depth_json}}}"#).parse().unwrap());
            assert!(result.is_ok(), "{designation}, height={height}, depth={depth:?}: {result:?}");
            let reopened = crate::Session::new(crate::doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
            let state = reopened.world_state().unwrap();
            assert_eq!(state.threads.len(), 1);
            assert_eq!(state.threads[0].designation, designation);
            assert!((state.threads[0].end - state.threads[0].start - depth.unwrap_or(height)).abs() < 1e-6);
        }
    }
}

/// #3961: a cut made while a body is hidden leaves that body alone, and keeps doing so once it
/// is shown again (the shown bodies are stored as the cut's targets); with nothing hidden, a
/// cut still goes through every body it meets.
#[test]
fn a_cut_leaves_hidden_bodies_alone() {
    let setup = |hide: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Below"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 10], "body_name": "Above", "operation": "new"}));
        if hide {
            run(&mut s, "browser.visibility", json!({"items": ["Below"], "visible": false}));
        }
        run(&mut s, "sketch.create", json!({"plane": {"face": [10, 10, 20]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 30, "direction": "negative", "operation": "cut"}));
        s
    };
    let vol = |s: &Session, name: &str| solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().volume;
    let full = 20.0 * 20.0 * 10.0;
    let mut hidden = setup(true);
    assert!((vol(&hidden, "Below") - full).abs() < 1e-6, "the hidden body is not cut");
    assert!(vol(&hidden, "Above") < full - 1.0, "the shown one is");
    run(&mut hidden, "browser.visibility", json!({"items": ["Below"], "visible": true}));
    assert!((vol(&hidden, "Below") - full).abs() < 1e-6, "shown again, it stays as it was");
    let shown = setup(false);
    assert!(vol(&shown, "Below") < full - 1.0 && vol(&shown, "Above") < full - 1.0, "with nothing hidden, both are cut");
}

/// #2464: an extrude Join with no targets onto a plate with a hidden coincident copy changes the
/// shown plate only, and keeps the shown bodies as its participants.
#[test]
fn join_leaves_a_hidden_body_alone() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "body_name": "Plate"}));
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "copy": true}));
    run(&mut s, "browser.visibility", json!({"items": ["Plate (2)"], "visible": false}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 5, "name": "Rim"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [38, 38]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [4, 4], "p1": [36, 36]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Rim", "profiles": [{"point": [3, 3]}], "distance": 3, "operation": "join"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 2);
    let v = |n: &str| solidcraft_kernel::measure(&st.body(n).unwrap().body).unwrap().volume;
    assert!(rel(v("Plate"), 8816.0) < 1e-9 && rel(v("Plate (2)"), 8000.0) < 1e-9);
    let f = s.doc.features.last().unwrap();
    assert_eq!(f.participants, vec!["Plate".to_string()]);
    // Showing the copy again doesn't change the model.
    run(&mut s, "browser.visibility", json!({"items": ["Plate (2)"], "visible": true}));
    assert_eq!(s.model.state().bodies.len(), 2);
}

/// A pre-command check that refuses one command id.
fn refusing(id: &'static str) -> CommandCheck {
    std::sync::Arc::new(move |cmd: &str, _: &Value, _: &Session| if cmd == id { Err(format!("{cmd} is not allowed here")) } else { Ok(()) })
}

#[test]
fn without_a_command_check_every_command_runs() {
    let mut s = Session::default();
    assert!(s.command_check().is_none());
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]}));
    assert_eq!(s.doc.features.len(), 2);
}

#[test]
fn a_command_check_refuses_a_command_and_leaves_the_design() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    s.set_command_check(Some(refusing("solid.box")));
    let doc = s.doc.clone();
    let (undo, revision) = (s.undo.len(), s.revision);
    let r = s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]}));
    match r {
        Err(EngineError::Refused { cmd, reason }) => {
            assert_eq!(cmd, "solid.box");
            assert_eq!(reason, "solid.box is not allowed here");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc), "the design is unchanged");
    assert_eq!((s.undo.len(), s.revision), (undo, revision));
    // Other commands still run, and the check stays with the session across new designs,
    // scripts and previews.
    run(&mut s, "file.new", json!({"name": "Next"}));
    assert!(s.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1})).is_err(), "kept by file.new");
    assert!(s.run_script(&json!([{"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1}}])).is_err(), "scripts");
    assert!(s.preview(&[("solid.box".into(), json!({"length": 1, "width": 1, "height": 1}))]).is_err(), "previews");
    s.set_command_check(None);
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
}

#[test]
fn a_command_check_can_count_the_features() {
    const MAX: usize = 3;
    let mut s = Session::default();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
    let log = seen.clone();
    s.set_command_check(Some(std::sync::Arc::new(move |cmd: &str, params: &Value, s: &Session| {
        if let Ok(mut log) = log.lock() {
            log.push((cmd.to_string(), params.clone()));
        }
        if cmd.starts_with("solid.") && s.doc.features.len() >= MAX { Err(format!("at most {MAX} features")) } else { Ok(()) }
    })));
    for i in 0..MAX {
        run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [i * 5, 0, 0]}));
    }
    let r = s.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1, "corner": [50, 0, 0]}));
    assert!(matches!(&r, Err(EngineError::Refused { .. })), "{r:?}");
    assert_eq!(r.err().map(|e| e.to_string()).as_deref(), Some("at most 3 features"));
    assert_eq!(s.doc.features.len(), MAX);
    // The check saw each command's id and parameters.
    let seen = seen.lock().map(|l| l.clone()).unwrap_or_default();
    assert_eq!(seen.len(), MAX + 1);
    assert!(seen.iter().all(|(id, p)| id == "solid.box" && p["length"] == 1));
}

#[test]
fn a_command_check_that_panics_refuses_the_command() {
    let mut s = Session::default();
    s.set_command_check(Some(std::sync::Arc::new(|_: &str, _: &Value, _: &Session| -> std::result::Result<(), String> { panic!("host bug") })));
    let r = s.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1}));
    assert!(matches!(r, Err(EngineError::Internal(..))), "{r:?}");
    assert!(s.doc.features.is_empty());
}

/// #4153, #11901: the other ISO 261 metric sizes (M33, M39, M45, M3.5…) are known by name with
/// their ISO 262 coarse pitch, as the first-choice ones are, and a thread named so is cut with
/// it. They are sizes of the thread service's ISO metric coarse series, which holds ISO 261's coarse
/// sizes of every choice, and the size chosen automatically for a face is the series' size that
/// fits it: a 33 mm shaft is sized M33, a 7 mm one M7 and a 39 mm hole M39, where the first-choice
/// sizes alone made them M30, M6 and another size than M39.
#[test]
fn second_choice_metric_threads_are_known_by_name() {
    use solidcraft_doc::thread_forms::ThreadItem;
    use solidcraft_kernel::threads::{FitRule, ThreadSide};
    for (name, dia, pitch) in [("M3.5", 3.5, 0.6), ("M7", 7.0, 1.0), ("M33", 33.0, 3.5), ("M39", 39.0, 4.0), ("M45", 45.0, 4.5), ("M64", 64.0, 6.0)] {
        let thread = solidcraft_doc::read_thread(name).unwrap();
        assert_eq!((thread.major_diameter, thread.pitch), (dia, pitch), "{name}");
        assert_eq!((thread.series, thread.designation.as_str()), (ThreadItem::IsoMetricCoarse, name));
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"diameter": dia, "height": 4.0 * dia, "body_name": "Shaft"}));
        let named = run(&mut s, "solid.thread", json!({"face": [dia / 2.0, 0.0, 2.0 * dia], "designation": name}));
        assert!((named["thread"]["pitch"].as_f64().unwrap() - pitch).abs() < 1e-9, "{named}");
    }
    // The smallest second-choice size, by name only (no shaft that thin is cut here).
    let m1_1 = solidcraft_doc::read_thread("M1.1").unwrap();
    assert_eq!((m1_1.major_diameter, m1_1.pitch), (1.1, 0.25));
    assert_eq!(m1_1.designation, "M1.1");
    let fits = |diameter: f64, side: ThreadSide| solidcraft_kernel::threads::fit(ThreadItem::IsoMetricCoarse, diameter, side, FitRule::Nominal);
    assert_eq!(fits(33.0, ThreadSide::External).as_deref(), Some("M33"));
    assert_eq!(fits(7.0, ThreadSide::External).as_deref(), Some("M7"));
    assert_eq!(fits(39.0, ThreadSide::Internal).as_deref(), Some("M39"), "a 39 mm hole is sized M39 automatically");
    // The Thread command sizes a face from the same sizes.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 33, "height": 40, "body_name": "Shaft"}));
    let sized = run(&mut s, "solid.thread", json!({"face": [16.5, 0.0, 20.0]}));
    assert_eq!(sized["thread"]["designation"], "M33", "{sized}");
}

/// The ISO 273 table a dialog lists: every size `clearance` takes, M1.6 to M64, each with its
/// three fits, and a size with its pitch finds the same row.
#[test]
fn clearance_sizes_are_the_iso_273_table() {
    let sizes = cmd::clearance_sizes();
    assert_eq!(sizes.len(), 30);
    assert_eq!((sizes.first().map(String::as_str), sizes.last().map(String::as_str)), (Some("M1.6"), Some("M64")));
    assert!(sizes.iter().any(|s| s == "M4") && sizes.iter().any(|s| s == "M2"), "{sizes:?}");
    for size in &sizes {
        for fit in ["close", "normal", "loose"] {
            assert!(cmd::clearance_diameter(size, fit).is_some(), "{size} {fit}");
        }
    }
    assert_eq!(cmd::clearance_diameter("M4", "normal"), Some(4.5));
    assert_eq!(cmd::clearance_diameter("M4x0.7", "close"), Some(4.3));
    assert_eq!(cmd::clearance_diameter("m4", "loose"), Some(4.8));
    assert_eq!(cmd::clearance_diameter("M7", "normal"), None, "no M7 in ISO 273");
    assert_eq!(cmd::clearance_diameter("M4", "snug"), None, "no such fit");
}

/// ISO 273 lists the second-choice sizes between its first-choice ones, and a Hole's `clearance`
/// takes them: M18, M22, M27, M33, M39, M45 and M52 (the sizes the thread series also have), and
/// M3.5 and M4.5. Each row is the standard's close, normal and loose clearance hole. A hole in a
/// plate takes the table's diameter: the volume it removes is pi/4 d^2 times the plate's thickness.
#[test]
fn clearance_takes_the_iso_273_sizes_between_the_first_choice_ones() {
    for (size, close, normal, loose) in [
        ("M3.5", 3.7, 3.9, 4.2),
        ("M4.5", 4.8, 5.0, 5.3),
        ("M18", 19.0, 20.0, 21.0),
        ("M22", 23.0, 24.0, 26.0),
        ("M27", 28.0, 30.0, 32.0),
        ("M33", 34.0, 36.0, 38.0),
        ("M39", 40.0, 42.0, 45.0),
        ("M45", 46.0, 48.0, 52.0),
        ("M52", 54.0, 56.0, 62.0),
    ] {
        assert_eq!(cmd::clearance_diameter(size, "close"), Some(close), "{size} close");
        assert_eq!(cmd::clearance_diameter(size, "normal"), Some(normal), "{size} normal");
        assert_eq!(cmd::clearance_diameter(&size.to_lowercase(), "loose"), Some(loose), "{size} loose");
    }
    let sizes = cmd::clearance_sizes();
    let widths: Vec<f64> = sizes.iter().map(|s| s.trim_start_matches('M').parse().unwrap()).collect();
    assert!(widths.windows(2).all(|w| w[0] < w[1]), "the sizes run upward: {sizes:?}");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 80, "height": 10, "center": [0, 0, 5], "body_name": "Plate"}));
    let whole = 80.0 * 80.0 * 10.0;
    run(&mut s, "solid.hole", json!({"position": [0, 0, 10], "clearance": "M18"}));
    let removed = whole - run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let want = std::f64::consts::PI / 4.0 * 20.0 * 20.0 * 10.0;
    assert!((removed - want).abs() < 1e-3 * want, "an M18 clearance hole removed {removed} mm3, a 20 mm hole through 10 mm is {want}");
}

/// The counterbore `head` makes, as the Hole dialog shows it before running the command: the
/// head's diameter and height from the standard's table plus the default 0.5 mm gap each side
/// and below. A size with its pitch finds the same head; a size or standard the tables do not
/// have gives none.
#[test]
fn head_counterbore_is_the_head_plus_the_default_gap() {
    assert_eq!(cmd::head_counterbore("ISO 4762", "M4"), Some((8.0, 4.5)), "socket head dk 7, k 4");
    assert_eq!(cmd::head_counterbore("ISO 7380-1", "M4x0.7"), Some((8.6, 2.7)), "button head dk 7.6, k 2.2");
    assert_eq!(cmd::head_counterbore("socket_head_cap_screw", "M4"), Some((8.0, 4.5)), "the family name parts.insert takes");
    assert_eq!(cmd::head_counterbore("ISO 7380-1", "M14"), None, "the button head table has no M14");
    assert_eq!(cmd::head_counterbore("DIN 912", "M4"), None);
}

/// Rounding the flat face of a half torus (Ø60 centre circle, Ø16 tube, cut at Z = 0) with 0.8 mm
/// where a Ø1.9 notch is cut 4 mm into the outer rim, its side 0.00002 mm clear of the torus's
/// seam: 0.43.0 failed with status 1001, "Fillet Surface Computation Failure" (#18565). The
/// issue's two picks take the inner rim and the outer rim's arc (the notch's arc meets that at a
/// corner, so it is not in its tangent chain); a third pick on the notch's arc rounds the whole
/// outer loop. Each builds one valid solid with the corners of the picked edges rounded away and
/// the volume of the half torus less the notch and the rounds (Pappus on the corner between the
/// flat face and the tube; the notch's own round about 0.41 mm³ more).
#[test]
fn a_notched_half_torus_rounds_its_flat_face_loops() {
    let (cx, cy): (f64, f64) = (37.9881251185, 0.949921038509);
    // The notch's innermost point on the flat face, 0.95 in from the rim along its centre's ray.
    let a = cy.det_atan2(cx);
    let notch_in = cx.det_hypot(cy) - 0.95;
    let at = |s: f64, a: f64, z: f64| cad_values::Vec3::new(s * a.det_cos(), s * a.det_sin(), z);
    let rims = [[-20.6732376573, -7.52444315316, 0.0], [-35.7083195899, -12.9967654464, 0.0]];
    let notch_arc = [notch_in * a.det_cos(), notch_in * a.det_sin(), 0.0];
    for (with_notch, want) in [(false, 18885.45), (true, 18885.04)] {
        let mut s = Session::default();
        run(&mut s, "solid.torus", json!({"major": 30, "minor": 8, "operation": "new", "body_name": "Base"}));
        let cut = json!({"length": 78, "width": 78, "height": 9, "corner": [-39, -39, -9], "operation": "cut", "targets": ["Base"]});
        run(&mut s, "solid.box", cut);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "NotchSketch1"}));
        run(&mut s, "sketch.circle.center", json!({"center": [cx, cy], "diameter": 1.9}));
        run(&mut s, "sketch.finish", json!({}));
        let notch = json!({"sketch": "NotchSketch1", "distance": 4, "direction": "positive", "operation": "cut", "targets": ["Base"]});
        run(&mut s, "solid.extrude", notch);
        let mut edges = rims.to_vec();
        if with_notch {
            edges.push(notch_arc);
        }
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 0.8, "body": "Base"}));
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 1);
        let body = &bodies[0].body;
        let bad = body.validity();
        assert!(bad.is_empty() && body.shell_count() == 1, "notch {with_notch}: {bad:?}, {} shells", body.shell_count());
        let class = |p| body.classify_point(p).unwrap();
        use solidcraft_kernel::PointClass::{Inside, Outside};
        for (what, p) in [("inner rim", at(22.1, PI, 0.1)), ("outer rim", at(37.9, PI, 0.1))] {
            assert_eq!(class(p), Outside, "notch {with_notch}: the {what}'s corner is rounded away");
        }
        let notch_corner = if with_notch { Outside } else { Inside };
        assert_eq!(class(at(notch_in - 0.1, a, 0.1)), notch_corner, "notch {with_notch}: the notch's corner");
        for (what, p) in [("the tube", at(30.0, PI, 4.0)), ("beside the notch's corner", at(notch_in - 0.6, a, 0.9))] {
            assert_eq!(class(p), Inside, "notch {with_notch}: {what} is material");
        }
        let v = volume(&mut s);
        assert!((v - want).abs() < 0.2, "notch {with_notch}: volume {v}, want {want}");
    }
}

/// Regression (#27301): checkpoints clone undo/redo document snapshots without retaining
/// `KeptEvaluation` geometry, `trim_step_evaluations` and `replace_design` keep checkpoints free
/// of cached evaluations, and restoring a checkpoint restores document state and history
/// identically.
#[test]
fn checkpoint_strips_step_evaluations_and_restores_identically() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10.0, "width": 10.0, "height": 10.0, "operation": "new", "body_name": "BoxA"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 20.0, "width": 10.0, "height": 10.0, "corner": [20.0, 0.0, 0.0], "operation": "new", "body_name": "BoxB"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"length": 30.0, "width": 10.0, "height": 10.0, "corner": [50.0, 0.0, 0.0], "operation": "new", "body_name": "BoxC"}),
    );
    run(&mut s, "edit.undo", json!({}));

    assert!(s.undo.iter().any(|step| step.evaluated.is_some()), "live undo holds a cached evaluation");
    assert!(s.redo.iter().any(|step| step.evaluated.is_some()), "live redo holds a cached evaluation");

    let expected_doc = s.doc.to_json();
    let expected_vol = volume(&mut s);
    let expected_undo_len = s.undo.len();
    let expected_redo_len = s.redo.len();

    let cp = s.checkpoint();
    {
        let stored = s.checkpoints.last().unwrap();
        assert_eq!(stored.undo.len(), expected_undo_len);
        assert_eq!(stored.redo.len(), expected_redo_len);
        assert!(stored.undo.iter().all(|step| step.evaluated.is_none()), "checkpoint undo steps must not retain evaluations");
        assert!(stored.redo.iter().all(|step| step.evaluated.is_none()), "checkpoint redo steps must not retain evaluations");
    }

    // Even if a checkpoint step were manually given an evaluation, `trim_step_evaluations` clears it.
    if let Some(kept) = s.model.kept_evaluation()
        && let Some(step) = s.checkpoints.last_mut().and_then(|c| c.undo.last_mut())
    {
        step.evaluated = Some(kept);
    }
    s.trim_step_evaluations();
    assert!(s.checkpoints.iter().all(|c| c.undo.iter().chain(&c.redo).all(|step| step.evaluated.is_none())));

    // Replacing the design preserves checkpoints for batch rollback while keeping them stripped.
    run(&mut s, "solid.box", json!({"length": 5.0, "width": 5.0, "height": 5.0, "corner": [90.0, 0.0, 0.0], "body_name": "BoxD"}));
    s.replace_design(Session::default());
    assert!(s.checkpoints.iter().all(|c| c.undo.iter().chain(&c.redo).all(|step| step.evaluated.is_none())));

    // Restoring the checkpoint restores document, volume, and undo/redo history identically.
    s.restore_checkpoint(cp).unwrap();
    assert_eq!(s.doc.to_json(), expected_doc);
    assert!((volume(&mut s) - expected_vol).abs() < 1e-6);
    assert_eq!(s.undo.len(), expected_undo_len);
    assert_eq!(s.redo.len(), expected_redo_len);

    run(&mut s, "edit.redo", json!({}));
    assert!((volume(&mut s) - 6000.0).abs() < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - expected_vol).abs() < 1e-6);
}

/// Regression (#29271): kept step evaluations are bounded by unshared bytes (counting
/// per-state `ModelBody` container heap even when B-rep payloads are shared), `max_bytes == 0`
/// and `set_keep_step_evaluations(false)` drop them, and undo/redo still restore identically.
#[test]
fn step_evaluation_byte_budget_bounds_unshared_states_and_keeps_undo_exact() {
    let mut s = Session::default();
    for i in 0..8 {
        run(
            &mut s,
            "solid.box",
            json!({
                "length": 10.0,
                "width": 10.0,
                "height": 10.0,
                "corner": [i as f64 * 15.0, 0.0, 0.0],
                "name": format!("Box{i}"),
                "body_name": format!("Box{i}"),
            }),
        );
    }
    let before_doc = s.doc.to_json();
    let before_vol = volume(&mut s);

    // Renaming the first body rebuilds every downstream `Arc<ModelState>` while preserving
    // `NamingOrigin::before` links to the original states. A second rename replaces the first
    // renamed states (which nothing in the live model points to any more), so all 8 of them
    // (36 body slots) are charged as unshared containers.
    run(&mut s, "body.rename", json!({"body": "Box0", "name": "Box0Renamed"}));
    run(&mut s, "body.rename", json!({"body": "Box1", "name": "Box1Renamed"}));
    assert_eq!(s.undo.iter().filter(|step| step.evaluated.is_some()).count(), 2);

    let newest = s.undo.last().and_then(|step| step.evaluated.as_ref()).expect("second rename kept evaluation");
    let newest_bytes = s.model.step_evaluation_ledger().try_charge(newest, usize::MAX).expect("unbounded charge succeeds");
    assert!(
        newest_bytes >= 36 * std::mem::size_of::<solidcraft_doc::ModelBody>(),
        "expected unshared container bytes for 8 rebuilt states (36 body slots), got {newest_bytes}"
    );

    // A budget sized for only the newest step keeps it and drops the older one, and a zero
    // budget drops both.
    s.trim_step_evaluations_with(STEP_EVALUATIONS, newest_bytes);
    assert_eq!(
        s.undo.iter().filter(|step| step.evaluated.is_some()).count(),
        1,
        "budget matching one superseded model keeps only the newest step evaluation"
    );
    assert!(s.undo.last().is_some_and(|step| step.evaluated.is_some()));

    // Against an empty live model (e.g. after deleting every feature), a captured evaluation
    // retains both the renamed result states (36 body slots) and the original
    // `NamingOrigin::before` ancestor states (28 body slots) — the ledger must charge both sets.
    let empty = Session::default();
    let kept_live = s.model.kept_evaluation().expect("settled model after renames");
    let full_retained = empty.model.step_evaluation_ledger().try_charge(&kept_live, usize::MAX).expect("unbounded charge succeeds");
    assert!(
        full_retained >= (36 + 28) * std::mem::size_of::<solidcraft_doc::ModelBody>(),
        "expected ledger to charge both renamed states and NamingOrigin::before ancestors (64 body slots), got {full_retained}"
    );

    s.trim_step_evaluations_with(STEP_EVALUATIONS, 0);
    assert!(s.undo.iter().all(|step| step.evaluated.is_none()), "zero budget drops all step evaluations");

    // Undoing both renames without kept step evaluations still restores the exact model.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before_doc);
    assert!((volume(&mut s) - before_vol).abs() < 1e-6);

    // Disabling `keep_step_evaluations` drops existing evaluations and skips capturing new ones.
    assert!(s.redo.iter().any(|step| step.evaluated.is_some()));
    s.set_keep_step_evaluations(false);
    assert!(s.undo.iter().chain(&s.redo).all(|step| step.evaluated.is_none()));
    run(&mut s, "body.rename", json!({"body": "Box0", "name": "Box0Again"}));
    assert!(s.undo.iter().all(|step| step.evaluated.is_none()), "disabled session must not capture step evaluations");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before_doc);
    assert!((volume(&mut s) - before_vol).abs() < 1e-6);
}

/// Regression (#27301): `ForeignCopy` never retains the source session's `EvalCache` or unrelated
/// bodies/feature results, while body, component, and sketch pastes continue to work identically.
#[test]
fn foreign_copy_does_not_retain_source_eval_cache_or_unrelated_bodies() {
    let mut source = Session::default();
    source.doc_mut().name = "SourceDesign".into();

    let comp_a = run(&mut source, "component.create", json!({"name": "CompA"}));
    let occ_a = comp_a["occurrence"].as_u64().unwrap();
    let feat_a =
        run(&mut source, "solid.box", json!({"length": 4.0, "width": 5.0, "height": 6.0, "body_name": "Alpha"}))["feature"].as_u64().unwrap();

    run(&mut source, "component.activate", json!({"component": 0}));
    run(&mut source, "component.create", json!({"name": "CompB"}));
    let feat_b = run(
        &mut source,
        "solid.box",
        json!({"length": 10.0, "width": 10.0, "height": 10.0, "corner": [50.0, 0.0, 0.0], "body_name": "Beta"}),
    )["feature"]
        .as_u64()
        .unwrap();

    run(&mut source, "component.activate", json!({"component": 0}));
    run(&mut source, "sketch.create", json!({"plane": "XY", "name": "SketchA"}));
    run(&mut source, "sketch.rectangle.two_point", json!({"p0": [0.0, 0.0], "p1": [10.0, 5.0]}));
    run(&mut source, "sketch.finish", json!({}));
    run(&mut source, "timeline.copy", json!({"features": ["SketchA"]}));

    let cache_weak = Arc::downgrade(&source.model.cache);
    let body_copy = ForeignCopy::of(&source, vec!["Alpha".into()], Vec::new()).unwrap();
    let comp_copy = ForeignCopy::of(&source, Vec::new(), vec![vec![occ_a]]).unwrap();
    let feat_copy = source.foreign_copy.clone().unwrap();

    // Body copy keeps only the copied body, no model results, and no source features.
    assert_eq!(body_copy.world.bodies.len(), 1);
    assert!(body_copy.world.body("Alpha").is_some());
    assert!(body_copy.world.body("Beta").is_none());
    assert!(body_copy.model.is_empty());
    assert!(body_copy.doc.features.is_empty());

    // Component copy keeps no world bodies and only CompA's bodies/results (not CompB's).
    assert!(comp_copy.world.bodies.is_empty());
    assert!(comp_copy.model.state().body("Alpha").is_some());
    assert!(comp_copy.model.state().body("Beta").is_none());
    assert!(comp_copy.model.results.contains_key(&feat_a));
    assert!(!comp_copy.model.results.contains_key(&feat_b));

    // Timeline feature copy keeps no world bodies and no model results.
    assert!(feat_copy.world.bodies.is_empty());
    assert!(feat_copy.model.is_empty());

    // Dropping the source session must release its `EvalCache` even while all three copies live.
    drop(source);
    assert!(cache_weak.upgrade().is_none(), "ForeignCopy must not pin the source tab's EvalCache");

    // 1. Body paste works identically.
    let mut target_body = Session { foreign_copy: Some(Arc::new(body_copy)), ..Default::default() };
    let pasted_body = run(&mut target_body, "component.paste_from_design", json!({}));
    assert_eq!(pasted_body["bodies"], json!(["Alpha"]));
    assert!((volume(&mut target_body) - 120.0).abs() < 1e-6);

    // 2. Component paste works identically.
    let mut target_comp = Session { foreign_copy: Some(Arc::new(comp_copy)), ..Default::default() };
    run(&mut target_comp, "component.paste_from_design", json!({}));
    assert!(target_comp.doc.components.iter().any(|c| c.name == "CompA"));
    assert!((volume(&mut target_comp) - 120.0).abs() < 1e-6);

    // 3. Timeline sketch paste works identically.
    let mut target_feat = Session { foreign_copy: Some(feat_copy), ..Default::default() };
    let pasted_feat = run(&mut target_feat, "timeline.paste", json!({"from_design": true}));
    assert_eq!(pasted_feat["pasted"].as_array().unwrap().len(), 1);
    assert!(target_feat.doc.features.iter().any(|f| f.name == "SketchA"));
}

/// Regression (#27301): superseded `FeatureKind::Import` payloads (`Arc<str>` STEP text and
/// `SharedRecords`) retained in `Session::undo` are counted once per distinct `Arc`, excluded when
/// still shared with `self.doc`, and evicted oldest-first when exceeding the byte budget while
/// preserving at least `MIN_UNDO_STEPS`.
#[test]
fn undo_superseded_payload_budget_evicts_oldest_and_respects_sharing_and_min_steps() {
    let make_step_doc = |label: &str, step: Arc<str>| -> Arc<Document> {
        let mut doc = Document::new(label);
        doc.add_feature(
            solidcraft_doc::FeatureKind::Import {
                file: format!("{label}.step"),
                step,
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            },
            Some(label),
        )
        .unwrap();
        Arc::new(doc)
    };
    let make_records_doc = |label: &str, records: solidcraft_kernel::SharedRecords| -> Arc<Document> {
        let mut doc = Document::new(label);
        doc.add_feature(
            solidcraft_doc::FeatureKind::Import {
                file: format!("{label}.rec"),
                step: Arc::from(""),
                components: Vec::new(),
                skip: Vec::new(),
                records: Some(records),
                body_index: None,
            },
            Some(label),
        )
        .unwrap();
        Arc::new(doc)
    };

    // 1. Payloads shared with `self.doc` (`Arc::ptr_eq`) count as 0 bytes and are never evicted.
    let shared_step: Arc<str> = Arc::from("S".repeat(1024));
    let mut s = Session { doc: make_step_doc("live", shared_step.clone()), ..Default::default() };
    for i in 0..10 {
        let mut snap = Snapshot::with_doc(make_step_doc(&format!("shared-{i}"), shared_step.clone()));
        snap.label = format!("shared-{i}");
        s.undo.push(snap);
    }
    assert_eq!(s.undo_superseded_payload_bytes(), 0);
    assert_eq!(s.trim_undo_history_with(MAX_UNDO, 512, MIN_UNDO_STEPS), 0);
    assert_eq!(s.undo.len(), 10);

    // 2. Once superseded (no longer in `self.doc`), the same `Arc<str>` across 10 steps is
    //    counted only once by pointer identity.
    s.doc = Arc::new(Document::new("empty"));
    assert_eq!(s.undo_superseded_payload_bytes(), 1024);
    assert_eq!(s.trim_undo_history_with(MAX_UNDO, 1024, MIN_UNDO_STEPS), 0);
    assert_eq!(s.undo.len(), 10);

    // 3. Distinct superseded STEP payloads above the budget evict the oldest steps first.
    s.undo.clear();
    for i in 0..8 {
        let payload: Arc<str> = Arc::from(format!("P{i:03}{}", "A".repeat(1020)));
        assert_eq!(payload.len(), 1024);
        let mut snap = Snapshot::with_doc(make_step_doc(&format!("step-{i}"), payload));
        snap.label = format!("step-{i}");
        s.undo.push(snap);
    }
    assert_eq!(s.undo_superseded_payload_bytes(), 8 * 1024);
    let evicted = s.trim_undo_history_with(MAX_UNDO, 5 * 1024, 4);
    assert_eq!(evicted, 3);
    assert_eq!(s.undo.len(), 5);
    assert_eq!(s.undo.first().unwrap().label, "step-3");
    assert_eq!(s.undo.last().unwrap().label, "step-7");
    assert_eq!(s.undo_superseded_payload_bytes(), 5 * 1024);

    // 4. Even when the cap is smaller than a single payload, `min_steps` newest steps stay.
    let evicted_more = s.trim_undo_history_with(MAX_UNDO, 512, 4);
    assert_eq!(evicted_more, 1);
    assert_eq!(s.undo.len(), 4);
    assert_eq!(s.undo.first().unwrap().label, "step-4");
    assert_eq!(s.undo.last().unwrap().label, "step-7");

    // 5. Distinct superseded `SharedRecords` payloads are also counted and evicted oldest-first.
    s.undo.clear();
    for i in 0..6 {
        let rec = solidcraft_kernel::SharedRecords::new(solidcraft_kernel::ImportRecords::new(
            Vec::new(),
            Vec::new(),
            vec![format!("R{i:03}{}", "B".repeat(1024))],
            "synthetic".into(),
        ));
        let mut snap = Snapshot::with_doc(make_records_doc(&format!("rec-{i}"), rec));
        snap.label = format!("rec-{i}");
        s.undo.push(snap);
    }
    assert!(s.undo_superseded_payload_bytes() >= 6 * 1024);
    let evicted_rec = s.trim_undo_history_with(MAX_UNDO, 512, 4);
    assert_eq!(evicted_rec, 2);
    assert_eq!(s.undo.len(), 4);
    assert_eq!(s.undo.first().unwrap().label, "rec-2");
    assert_eq!(s.undo.last().unwrap().label, "rec-5");
}

/// Refs #7946: closing a rounded gasket path must keep every segment of the pipe.
#[test]
fn pipe_closes_a_rounded_gasket_path() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.rounded", json!({"p0": [2, 2], "p1": [48, 48], "radius": 3}));
    run(&mut s, "solid.pipe", json!({"path_sketch": 1, "path": ["l1", "a1", "l2", "a2", "l3", "a3", "l4", "a4"], "diameter": 1}));
    // Four 40 mm straights and four quarter circles of radius 3,
    // swept with a circular cross section of radius 0.5.
    let expected = (160.0 + 6.0 * PI) * PI / 4.0;
    assert!(rel(volume(&mut s), expected) < 1e-6);
    assert_eq!(s.model.state().bodies.len(), 1);
}

/// Refs #7945: the joined extrusion follows its supporting face after a parameter edit.
#[test]
fn joined_extrusion_follows_parameter_driven_top_face() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "50", "unit": "mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [50, 50]}));
    run(&mut s, "solid.extrude", json!({"distance": "w"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [25, 25, 50]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [20, 20]}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "operation": "join"}));
    for height in [100, 20] {
        run(&mut s, "parameters.change", json!({"name": "w", "expression": height.to_string()}));
        // A 50 x 50 base and a 10 x 10 x 10 boss, still joined at its top.
        assert!(rel(volume(&mut s), 2500.0 * f64::from(height) + 1000.0) < 1e-6);
        assert_eq!(s.model.state().bodies.len(), 1);
    }
}

/// A saved projection may divide a cap's circle into quarters while today's kernel
/// chooses a different seam. The profile still names the saved quarter arcs.
#[test]
fn reopen_projected_circle_with_saved_quarter_arc_profile() {
    use cad_values::Vec2;

    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 3, "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0,0,3], "x_dir": [1,0,0], "y_dir": [0,1,0]}, "name": "Top"}));
    run(&mut s, "sketch.project", json!({"refs": [{"face": [0,0,3]}]}));
    run(&mut s, "sketch.finish", json!({}));
    // Emulate the old saved partition, using only this command-built cap.
    let feature = s.doc_mut().features.iter_mut().find(|f| f.name == "Top").unwrap();
    let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut feature.kind else { panic!("sketch") };
    let saved_link = sketch.links[0].clone();
    let points = [Vec2::new(2., 0.), Vec2::new(0., 2.), Vec2::new(-2., 0.), Vec2::new(0., -2.)];
    let arcs: Vec<_> = (0..4).map(|i| solidcraft_sketch::LinkGeom::Arc { c: Vec2::ZERO, a: points[i], b: points[(i + 1) % 4] }).collect();
    *sketch = solidcraft_sketch::Sketch::new();
    sketch.add_link(solidcraft_sketch::LinkKind::Project, saved_link.source.clone(), &arcs).unwrap();
    sketch.links[0] = saved_link;
    // Cold evaluation must preserve the four curve names before the feature captures them.
    let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut s, "solid.extrude", json!({"sketch":"Top", "profiles":[0], "distance":5, "operation":"new", "body_name":"Cap"}));
    let faces = run(&mut s, "model.faces", json!({"body":"Cap"}));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(run(&mut reopened, "model.faces", json!({"body":"Cap"})), faces);
    let inspected = run(&mut reopened, "sketch.inspect", json!({"sketch":"Top"}));
    assert_eq!(inspected["curves"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect::<Vec<_>>(), ["a1", "a2", "a3", "a4"]);
    // Two disjoint bodies: π·2²·3 + π·2²·5 = 32π mm³.
    assert!(rel(volume(&mut reopened), 32. * PI) < 1e-9);
}

pub(crate) fn sheet_of(s: &Session) -> String {
    solidcraft_doc::ids::encode(s.drawing("test").unwrap().sheets[0].id)
}

pub(crate) fn id_of(reply: &Value) -> u64 {
    solidcraft_doc::ids::decode(reply["table"].as_str().unwrap()).unwrap()
}

/// Use the same first-level parts list layout as the on-sheet AS-03 recipe.
pub(crate) fn w23_add_parts_list(s: &mut Session, sheet: Value) -> Value {
    let contract: Value = serde_json::from_str(include_str!("../../../tests/fixtures/w23-assembly-sheet/cases.json")).unwrap();
    let recipe = contract["cases"].as_array().unwrap().iter().find(|c| c["id"] == "W23-AS-03").unwrap();
    let step = recipe["steps"].as_array().unwrap().iter().find(|c| c["do"] == "drawing.table.add").unwrap();
    let mut params = step["params"].clone();
    params["sheet"] = sheet;
    {
        let reply = s.execute("drawing.table.add", &params).unwrap();
        let schema = crate::schema::output_schema_for::<crate::schema::drawing_table::TableResult>();
        assert!(crate::schema::tests::conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
        reply
    }
}

/// Check the fixture's hand-counted fields and the actual words placed in their cells.
/// The W23 parts list explicitly prints its part-number column.
pub(crate) fn w23_assert_table_on_paper(s: &Session, table: u64, columns: &[&str], expected: &[Vec<String>]) {
    use crate::drawing_table_paper::{drawing_space, place};
    use solidcraft_geom::cell::HAlign;
    use solidcraft_geom::paper::Item;
    use solidcraft_sketch::PaperFonts;

    let d = s.drawing("test").unwrap().clone();
    let built = crate::drawing_scene::build(s, &d, d.sheets[0].id).unwrap();
    let state = built.tables.iter().find(|t| t.table == table).unwrap();
    assert!(state.drawn && !state.failed && state.why.is_none(), "{state:?}");
    let record = d.tables.by_id(table).unwrap();
    let lettering = PaperFonts::new(&d.font, &d.language, true);
    let placed = place(s, &d, record, drawing_space(&d.sheets[0]), &lettering).ok().unwrap();
    let printed: Vec<_> = record.table.columns.iter().filter(|c| c.printed).collect();
    let default_columns: &[&str] = if columns.contains(&"part_number") {
        &["item", "quantity", "part_number", "name", "description", "material", "mass"]
    } else {
        &["revision", "description", "designer", "checker", "date"]
    };
    assert_eq!(printed.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), default_columns);
    assert_eq!(placed.rows.len(), expected.len());
    assert_eq!(placed.layout.rows.len(), expected.len());
    for (layout, want) in placed.layout.rows.iter().zip(expected) {
        let row = placed.rows.iter().find(|r| layout.key.as_deref() == Some(r.key.as_str())).unwrap();
        assert_eq!(want.len(), columns.len());
        for (column, value) in columns.iter().zip(want) {
            assert_eq!(row.fields.get(*column), Some(value), "{column}: {row:?}");
            if let Some(i) = printed.iter().position(|c| c.name == *column) {
                let text = layout.cells[i].lines.iter().map(|line| line.text.as_str()).collect::<Vec<_>>().join(" ");
                assert_eq!(&text, value, "{column}: {layout:?}");
            }
        }
    }
    let group = built.scene.groups.iter().find(|g| g.object == table).unwrap();
    let mut runs: Vec<_> = group.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run) } else { None }).collect();
    for cell in std::iter::once(&placed.layout.heading).chain(&placed.layout.rows).flat_map(|row| &row.cells) {
        let along = match cell.align {
            HAlign::Left => 0.0,
            HAlign::Centre => 0.5,
            HAlign::Right => 1.0,
        };
        for line in &cell.lines {
            let at = runs
                .iter()
                .position(|run| {
                    run.text == line.text && (run.origin.y - line.at.y).abs() < 1e-9 && (run.origin.x + run.reach() * along - line.at.x).abs() < 1e-9
                })
                .unwrap_or_else(|| panic!("missing word {:?} in table {table}", line.text));
            assert_eq!(runs.swap_remove(at).angle, 0.0);
        }
    }
    assert!(runs.is_empty(), "unexpected words on table {table}");
    assert!(!built.scene.fonts.is_empty());
}

/// The constraint a drag lets go on takes its `params` as an object too.
#[test]
fn a_drag_end_constraint_whose_params_are_not_an_object_is_refused() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 1]], "ids": ["l1"]}));
    let before = s.doc.clone();
    let constraint = json!({"command": "sketch.constraint.horizontal_vertical", "params": "{\"entities\": [\"l1\"]}"});
    let e = s.execute("sketch.drag_end", &json!({ "constraint": constraint })).unwrap_err().to_string();
    assert!(e.contains("`params` must be an object"), "{e}");
    assert_eq!(*s.doc, *before);
}

/// Refs #10965: equal-radius cylinders meet a half torus at its cut ends.
#[test]
fn tangent_cylinder_legs_join_a_half_torus() {
    let mut s = Session::default();
    run(&mut s, "solid.torus", json!({"major":35.5,"minor":5}));
    run(&mut s, "solid.box", json!({"length":100,"width":50,"height":20,"corner":[-50,-50,-10],"operation":"cut"}));
    for x in [35.5, -35.5] {
        run(&mut s, "solid.cylinder", json!({"diameter":10,"height":30,"base":[x,0,0],"axis":[0,-1,0],"operation":"join"}));
        let joined = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(joined["body_count"], 1, "leg at x={x} must join the torus");
        assert_eq!(joined["bodies"][0]["closed"], true, "leg at x={x} must leave a closed body");
    }
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["body_count"], 1);
    assert_eq!(measured["bodies"][0]["closed"], true);
    // Half of 2 pi² R r² plus two disjoint legs of pi r² h.
    let want = PI * PI * 35.5 * 25.0 + 2.0 * PI * 25.0 * 30.0;
    let got = measured["total"]["volume_mm3"].as_f64().unwrap();
    assert!((got - want).abs() < 1e-4, "{got} vs {want}");
}

/// A command that sets what is already there is no edit: no undo step, and what was undone can
/// still be redone.
#[test]
fn setting_a_value_it_already_has_adds_no_undo_step_and_keeps_redo() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let values = [
        ("parameters.change", json!({"name": "w", "expression": "10 mm"})),
        ("appearance.assign", json!({"bodies": ["Block"], "color": "#20a080"})),
        ("material.assign", json!({"bodies": ["Block"], "material": "Steel"})),
        ("occurrence.ground", json!({"occurrence": "Part:1", "grounded": true})),
        ("body.collision", json!({"body": "Block", "shape": "box"})),
        ("body.mass", json!({"body": "Block", "include": false})),
        ("component.physical_override", json!({"component": "Part", "mass": 3.0})),
    ];
    // Once to give each its value; the second time changes nothing.
    for (command, params) in &values {
        run(&mut s, command, params.clone());
    }
    // A face look keeps its place when a later one follows it in the list.
    let face = ("appearance.assign", json!({"faces": [[5, 5, 10]], "color": "#ff0000"}));
    run(&mut s, face.0, face.1.clone());
    run(&mut s, "appearance.assign", json!({"faces": [[5, 0, 5]], "color": "#0000ff"}));
    let values = values.into_iter().chain([face]);
    run(&mut s, "parameters.add", json!({"name": "later", "expression": "1 mm"}));
    run(&mut s, "edit.undo", json!({}));
    let (undo, redo, doc) = (s.undo.len(), s.redo.len(), s.doc.clone());
    for (command, params) in values {
        run(&mut s, command, params);
        assert_eq!((s.undo.len(), s.redo.len()), (undo, redo), "{command}");
        assert!(std::sync::Arc::ptr_eq(&s.doc, &doc), "{command}");
    }
    run(&mut s, "edit.redo", json!({}));
    assert!(s.doc.params.iter().any(|p| p.name == "later"));
}

/// The settings and table commands too: given what is already set, they add no undo step.
#[test]
fn repeating_a_setting_command_with_the_same_values_adds_no_undo_step() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "body_name": "Tab"}));
    let tab = s.doc.features.last().unwrap().name.clone();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "config.configure", json!({"params": ["w"]}));
    let rule = json!({"id": "span", "name": "Width range", "condition": {"type": "always"},
        "effect": {"type": "parameter_range", "parameter": "w", "minimum": "5 mm", "maximum": "100 mm"}});
    let settings = [
        ("timeline.suppress", json!({"feature": tab, "suppressed": true})),
        ("timeline.roll_to", json!({"position": "end"})),
        ("config.row", json!({"name": "Wide", "values": {"param:w": "20 mm"}})),
        ("config.rule", json!({"rules": [rule]})),
        ("config.activate", json!({"row": "Wide"})),
        ("sheet.manage_rules", json!({"name": "Test", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": "0.44", "active": true})),
        ("parameters.import", json!({"text": "name,unit,expression,value,comment,favorite\nlen,mm,3,3,,false\n"})),
        ("body.print_face", json!({"body": "Block", "point": [5, 5, 10]})),
        ("contact.enable_sets", json!({"enabled": false})),
        ("component.rename", json!({"component": "Part", "name": "Part"})),
    ];
    // Once to give each its value; the second time changes nothing.
    for (command, params) in &settings {
        run(&mut s, command, params.clone());
    }
    run(&mut s, "parameters.add", json!({"name": "later", "expression": "1 mm"}));
    run(&mut s, "edit.undo", json!({}));
    let (undo, redo, doc) = (s.undo.len(), s.redo.len(), s.doc.clone());
    let mut steps = Vec::new();
    for (command, params) in settings {
        run(&mut s, command, params);
        if (s.undo.len(), s.redo.len()) != (undo, redo) || !std::sync::Arc::ptr_eq(&s.doc, &doc) {
            steps.push(command);
        }
    }
    assert!(steps.is_empty(), "these made an undo step with nothing to change: {steps:?}");
    run(&mut s, "edit.redo", json!({}));
    assert!(s.doc.params.iter().any(|p| p.name == "later"));
}

/// Of two assignments at different points of one face, the later one still wins.
#[test]
fn a_face_look_given_again_wins_over_a_later_one_on_the_same_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    for (x, color) in [(5, "#ff0000"), (6, "#0000ff"), (5, "#ff0000")] {
        run(&mut s, "appearance.assign", json!({"faces": [[x, 5, 10]], "color": color}));
    }
    let shown = |s: &Session| {
        let state = s.model.state();
        s.doc.face_colors(&state.bodies[0]).into_iter().map(|(_, look)| look.color).collect::<Vec<_>>()
    };
    let mut red = Session::default();
    run(&mut red, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut red, "appearance.assign", json!({"faces": [[5, 5, 10]], "color": "#ff0000"}));
    assert_eq!(shown(&s), shown(&red));
    // A different colour at the first point wins as well, with a step of its own.
    let mut green = Session::default();
    run(&mut green, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut green, "appearance.assign", json!({"faces": [[5, 5, 10]], "color": "#00ff00"}));
    run(&mut s, "appearance.assign", json!({"faces": [[5, 5, 10]], "color": "#00ff00"}));
    assert_eq!(shown(&s), shown(&green));
}

/// `tetrahedron-pocket-0.67.1.sc`, saved by SolidCraft 0.67.1: a 20 mm block about the origin
/// and the regular tetrahedron with corners (3, 3, 3), (3, -3, -3), (-3, 3, -3), (-3, -3, 3)
/// (edge e = 6 sqrt 2; a 6 mm cube split by four planes), cut from the block by Pocket, a
/// combine whose clearance is the parameter `gap`, its edges round. Saved at 0 mm (a plain cut,
/// 8000 - 72). At 1 mm the pocket is the tetrahedron grown by 1, every point within 1 of it,
/// whose corner balls 0.67.1 built with four edges 1.1 mm off their faces, so the cut was
/// refused ("an edge tolerance over 1 mm"). Opened here and changed to 1 mm, the block is 8000
/// less Steiner's V = 72 + 72 sqrt 3 + 3 e th + 4 pi / 3 (th = pi - acos(1/3), the turn across
/// an edge), its area 2400 plus the pocket's A = 72 sqrt 3 + 6 e th + 4 pi.
#[test]
fn a_tetrahedron_pocket_saved_by_0_67_1_grows_its_clearance_to_steiners_body() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tetrahedron-pocket-0.67.1.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), 8000.0 - 72.0) < 1e-12, "the plain cut as saved");
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "1 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let e = 6.0 * 2f64.sqrt();
    let th = std::f64::consts::PI - (1.0f64 / 3.0).det_acos();
    let sq3 = 3f64.sqrt();
    let want_v = 8000.0 - (72.0 + 72.0 * sq3 + 3.0 * e * th + 4.0 * std::f64::consts::PI / 3.0);
    let want_a = 2400.0 + 72.0 * sq3 + 6.0 * e * th + 4.0 * std::f64::consts::PI;
    let m = run(&mut s, "inspect.measure", json!({}));
    let (v, a) = (m["total"]["volume_mm3"].as_f64().unwrap(), m["total"]["area_mm2"].as_f64().unwrap());
    assert!(rel(v, want_v) < 1e-9, "V {v} vs {want_v}");
    assert!(rel(a, want_a) < 1e-8, "A {a} vs {want_a}");
}

/// `tetrahedron-pocket-gap-0.03-0.67.1.sc`, saved by SolidCraft 0.67.1: the design of
/// `tetrahedron-pocket-0.67.1.sc` (a 20 mm block, the regular tetrahedron of edge e = 6 sqrt 2
/// cut from it by Pocket, a combine whose round clearance is the parameter `gap`) saved at
/// gap 0.03 mm, which 0.67.1 built (its corner balls missed their far sides by 0.03 x 0.27,
/// inside the tolerance that hid them). The block is 8000 less the tetrahedron grown by
/// d = 0.03, Steiner's V = 72 + 72 sqrt 3 d + 3 e th d^2 + 4 pi d^3 / 3 (th = pi - acos(1/3)):
/// shown as saved when opened, and the same after the recheck rebuilds it with the corner
/// balls that hold their far sides, whatever the recheck says of it.
#[test]
fn a_tetrahedron_pocket_saved_by_0_67_1_at_a_small_gap_reopens_at_steiners_volume() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tetrahedron-pocket-gap-0.03-0.67.1.sc");
    let d = 0.03;
    let e = 6.0 * 2f64.sqrt();
    let th = std::f64::consts::PI - (1.0f64 / 3.0).det_acos();
    let want = 8000.0 - (72.0 + 72.0 * 3f64.sqrt() * d + 3.0 * e * th * d * d + 4.0 * std::f64::consts::PI * d * d * d / 3.0);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let saved = volume(&mut s);
    assert!(rel(saved, want) < 1e-9, "as saved: {saved} vs {want}");
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{said}: {:?}", s.model.results);
    let rechecked = volume(&mut s);
    assert!(rel(rechecked, want) < 1e-9, "after the recheck ({said}): {rechecked} vs {want}");
    if said.contains("came out differently") {
        run(&mut s, "edit.undo", json!({}));
        let rebuilt = volume(&mut s);
        assert!(rel(rebuilt, want) < 1e-9, "rebuilt here: {rebuilt} vs {want}");
    }
}
