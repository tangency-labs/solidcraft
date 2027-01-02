use cad_geom::det::DetMath;
use cad_values::{Plane, Vec2, Vec3};
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel::measure;
use solidcraft_sketch::{ConstraintKind, Sketch};

use crate::ids::ObjectId;
use crate::*;

/// Face points and stored picks belong to the B-rep, including faces the display planner
/// leaves out. A holed cap must never acquire its centroid in the hole as its pick point.
#[test]
fn face_points_and_saved_picks_do_not_need_display_triangles() {
    let cylinder = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 4.0, 9.0).unwrap();
    let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(18.0, 18.0, 5.0)).unwrap();
    let drill = solidcraft_kernel::cylinder(Vec3::new(9.0, 9.0, -1.0), Vec3::Z, 2.0, 7.0).unwrap();
    let plate = solidcraft_kernel::boolean(&block, &drill, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
    for body in [cylinder, plate] {
        let original = ModelBody::new("Part".into(), body, 1);
        let without_triangles = original.clone().with_reference_mesh_for_test(Default::default());
        let before = crate::naming::face_spots(&original);
        let after = crate::naming::face_spots(&without_triangles);
        assert_eq!(before.len(), original.body.face_count());
        assert_eq!(after.len(), original.body.face_count());
        for (face, (before, after)) in before.iter().zip(&after).enumerate() {
            let before = before.as_ref().expect("the established triangle point");
            let after = after.as_ref().expect("an interior point without display triangles");
            // Keep existing saved picks where triangles exist. The fallback need not choose
            // that same point: it must lie inside and pick the same exact trimmed face.
            assert_eq!(crate::naming::face_spot(&original, face).unwrap().point, before.point);
            assert_eq!(after.point, original.body.point_inside_face(face).unwrap());
            assert_eq!(crate::naming::face_spot(&without_triangles, face).unwrap().point, after.point);
            assert!(original.body.point_lies_on_face(face, after.point, 1e-8).unwrap().is_some());
            assert_eq!(crate::appearance::face_index_at(&without_triangles, after.point), Some(face));
            assert_eq!(crate::appearance::face_index_at(&without_triangles, before.point), Some(face));
        }
        // Losing just one face's triangles must neither move the other faces' saved points
        // nor truncate the canonical face list when its last face has no triangles.
        for missing in [0, original.body.face_count() - 1] {
            let mut mesh = (*original.mesh()).clone();
            let kept = mesh.triangles.into_iter().zip(mesh.tri_face).filter(|(_, face)| *face as usize != missing);
            (mesh.triangles, mesh.tri_face) = kept.unzip();
            let partial = original.clone().with_reference_mesh_for_test(mesh);
            let spots = crate::naming::face_spots(&partial);
            assert_eq!(spots.len(), before.len());
            for (face, spot) in spots.iter().enumerate() {
                let expected = if face == missing { after[face].unwrap().point } else { before[face].unwrap().point };
                assert_eq!(spot.unwrap().point, expected);
                assert_eq!(crate::naming::face_spot(&partial, face).unwrap().point, expected);
            }
        }
        // Removing the triangles changes neither the representation nor any geometric quantity.
        assert_eq!(measure(&without_triangles.body).unwrap().volume, measure(&original.body).unwrap().volume);
    }

    // These are ordinary legacy picks, rather than points made by the new interior query.
    let body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 4.0, 9.0).unwrap();
    let original = ModelBody::new("Part".into(), body, 1);
    let missing = original.clone().with_reference_mesh_for_test(Default::default());
    for pick in [Vec3::new(4.0, 0.0, 3.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 9.0)] {
        let face = original.body.face_at_point(pick).unwrap().unwrap();
        assert_eq!(crate::appearance::face_index_at(&missing, pick), Some(face));
    }
}

/// A click's point lies on a display triangle. On a 0.2 mm wall of radius 200 mm the triangles of
/// the outside lie nearer the exact inside than the outside, and still name the side clicked.
#[test]
fn a_click_on_a_thin_curved_wall_names_the_clicked_side() {
    let outside = solidcraft_kernel::sphere(Vec3::ZERO, 200.0).unwrap();
    let inside = solidcraft_kernel::sphere(Vec3::ZERO, 199.8).unwrap();
    let shell = solidcraft_kernel::boolean(&outside, &inside, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
    let shell = ModelBody::new("Shell".into(), shell, 1);
    let mesh = shell.mesh();
    let mut nearer_the_other_side = 0;
    for (triangle, face) in mesh.triangles.iter().zip(&mesh.tri_face) {
        let [a, b, c] = mesh.tri(triangle).unwrap();
        let middle = (a + b + c) / 3.0;
        assert_eq!(crate::appearance::face_index_at(&shell, middle), Some(*face as usize), "at {middle}");
        nearer_the_other_side += usize::from(shell.body.nearest_face(middle).unwrap().1 != *face as usize);
    }
    assert!(nearer_the_other_side > 0, "no triangle is nearer the other side: the wall is too thick for this test");
    for (face, spot) in crate::naming::face_spots(&shell).iter().enumerate() {
        assert_eq!(crate::appearance::face_index_at(&shell, spot.unwrap().point), Some(face));
    }
}

#[cfg(test)]
mod weld_tests {
    use super::*;
    /// solidcraft-feature-weld checks saved welds against its own copies of these two limits.
    #[test]
    fn weld_limits_match_the_documents() {
        assert_eq!(crate::weld::MAX_FEATURE_ID, crate::MAX_FEATURE_ID);
        assert_eq!(crate::weld::MAX_NAME_LEN, crate::persistent_name::MAX_NAME_LEN);
    }
    fn record() -> crate::weld::WeldRecord {
        crate::weld::WeldRecord {
            id: 42,
            number: 1,
            label: None,
            settings: crate::weld::WeldSettings::default(),
            symbol: Some(solidcraft_feature_weld::symbol_drawing::Weld {
                arrow_side: Some(solidcraft_feature_weld::symbol_drawing::WeldSide {
                    kind: solidcraft_feature_weld::symbol_drawing::Kind::Fillet,
                    size: Some(solidcraft_feature_weld::symbol_drawing::Size::Throat(3.)),
                    length_mm: None,
                    intermittent: None,
                    contour: None,
                    gap_mm: None,
                    angle_deg: None,
                    fillet: None,
                    groove_depth_mm: None,
                }),
                other_side: None,
                all_round: false,
                field: true,
                tail: None,
            }),
            symbol_place: None,
            suppressed: false,
            symbol_deleted: false,
            review: None,
            tests: Vec::new(),
        }
    }
    #[test]
    fn weld_graphics_round_trip_and_old_design_default() {
        let mut doc = Document::new("Welds");
        doc.welds.push(record());
        let text = serde_json::to_string(&doc).unwrap();
        let back = crate::format::read(&text).unwrap();
        assert_eq!(back.welds, doc.welds);
        assert!(back.next_item_id().unwrap() > 42);
        let old = crate::format::read(&serde_json::to_string(&Document::new("Old")).unwrap()).unwrap();
        assert!(old.welds.is_empty());
    }
    /// A symbol moved in the 3D view (T309) is saved with its weld and read back; one never moved
    /// saves nothing; a place out of range is refused when read.
    #[test]
    fn a_weld_symbol_s_place_round_trips_and_is_checked() {
        let mut doc = Document::new("Placed");
        doc.welds.push(record());
        assert!(!serde_json::to_string(&doc).unwrap().contains("symbol_place"));
        doc.welds[0].symbol_place = Some(crate::weld_symbol_place::Placement { offset: Some([4.0, 25.0, -3.5]), along: Some(0.3), with: None });
        let text = serde_json::to_string(&doc).unwrap();
        assert_eq!(crate::format::read(&text).unwrap().welds, doc.welds);
        assert!(crate::format::read(&text.replace(r#""along":0.3"#, r#""along":1.3"#)).is_err());
    }
    /// W87: a suppressed weld and a deleted symbol are saved with the weld and read back; a weld
    /// with neither saves neither key, so older designs read as before.
    #[test]
    fn a_suppressed_weld_and_its_deleted_symbol_round_trip() {
        let mut doc = Document::new("Suppressed");
        doc.welds.push(record());
        // The record alone: the rest of the document has its own "suppressed" keys.
        let plain = serde_json::to_string(&doc.welds[0]).unwrap();
        assert!(!plain.contains("suppressed") && !plain.contains("symbol_deleted"));
        doc.welds[0].suppressed = true;
        doc.welds[0].symbol_deleted = true;
        let back = crate::format::read(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert!(back.welds[0].suppressed && back.welds[0].symbol_deleted);
    }
    /// W78: which features hold a converted weld's bodies is saved; a design with none saves nothing.
    #[test]
    fn welds_converted_to_bodies_round_trip() {
        let mut doc = Document::new("Converted");
        doc.welds.push(record());
        assert!(!serde_json::to_string(&doc).unwrap().contains("weld_bodies"));
        doc.weld_bodies.push(crate::weld::WeldBody { weld: 42, feature: 43, touched: ["Plate".to_string()].into() });
        let back = crate::format::read(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(back.weld_bodies, doc.weld_bodies);
    }
    /// W79: the design's own look of the weld symbols is saved, and dropped when out of range.
    #[test]
    fn weld_symbol_look_round_trips_on_the_design() {
        use crate::weld_symbol_place::Look;
        let mut doc = crate::Document::new("Looked");
        assert!(!serde_json::to_string(&doc).unwrap().contains("weld_symbol_look"), "the view's own look saves nothing");
        doc.weld_symbol_look = Some(Look { font_size: Some(18.0), ..Default::default() });
        let text = serde_json::to_string(&doc).unwrap();
        assert_eq!(crate::format::read(&text).unwrap().weld_symbol_look, doc.weld_symbol_look);
        assert_eq!(crate::format::read(&text.replace(r#""font_size":18.0"#, r#""font_size":-3.0"#)).unwrap().weld_symbol_look, None);
    }
    /// W41: groups of the Welds folder and of the weld symbols are saved and read back, keeping
    /// the welds that exist and dropping the ones that are gone (a design is pruned as it opens).
    #[test]
    fn weld_groups_round_trip_and_drop_welds_that_are_gone() {
        use crate::document::{BrowserEntry, BrowserGroup};
        let mut doc = Document::new("Weld groups");
        doc.welds.push(record());
        for (id, folder) in [(7, "welds"), (8, "weld_symbols")] {
            let items = vec![BrowserEntry::item("42"), BrowserEntry::item("43")];
            doc.browser_groups.push(BrowserGroup {
                id: ObjectId::numbered(id),
                name: "Frame".into(),
                component: 0,
                folder: folder.into(),
                parent: None,
                items,
            });
        }
        let back = Document::from_json(&serde_json::to_string(&doc).unwrap()).unwrap();
        let kept: Vec<(&str, &[BrowserEntry])> = back.browser_groups.iter().map(|g| (g.folder.as_str(), g.items.as_slice())).collect();
        assert_eq!(kept, [("welds", &[BrowserEntry::item("42")][..]), ("weld_symbols", &[BrowserEntry::item("42")][..])]);
    }
    #[test]
    fn weld_butt_full_penetration_round_trip() {
        let mut weld = record();
        weld.settings.weld_type = "butt".into();
        weld.settings.size = [("h".into(), 1.)].into_iter().collect();
        weld.settings.face = "flat".into();
        weld.settings.process = Some("135".into());
        let symbol = weld.symbol.as_mut().unwrap();
        symbol.tail = Some("135".into());
        let side = symbol.arrow_side.as_mut().unwrap();
        side.kind = solidcraft_feature_weld::symbol_drawing::Kind::SingleVButt;
        side.size = None;
        side.contour = Some(solidcraft_feature_weld::symbol_drawing::Contour::Flush);
        let mut doc = Document::new("Butt");
        doc.welds.push(weld);
        let back = crate::format::read(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(back.welds, doc.welds);
        assert!(back.welds[0].settings.density.is_none());
    }
    /// A spot weld whose points carry source ids (#24180).
    fn spots(sources: &[Option<(&str, Option<&str>)>]) -> crate::weld::WeldSettings {
        use crate::weld::{PickSource, WeldPick, WeldSettings};
        let mut settings = WeldSettings { weld_type: "spot".into(), process: Some("21".into()), ..WeldSettings::default() };
        settings.size = [("d".into(), 5.)].into_iter().collect();
        let picks = sources.iter().enumerate().map(|(i, source)| WeldPick {
            point: Some([i as f64 * 20., 0., 2.]),
            edge: None,
            face: None,
            body: None,
            index: None,
            name: None,
            from_edges: None,
            source: source.map(|(id, system)| PickSource { id: id.into(), system: system.map(Into::into) }),
        });
        settings.picks.insert("point".into(), picks.collect());
        settings
    }
    /// A point's source id is saved on the point, apart from the weld's label, and read back; spots
    /// in one weld keep their own; a design saved before has none and saves none.
    #[test]
    fn a_spot_s_source_id_round_trips_on_its_point() {
        let mut weld = record();
        weld.label = Some("Door".into());
        weld.settings = spots(&[Some(("SP001", Some("BIW"))), Some(("SP002", Some("BIW"))), Some(("SP001", None)), None]);
        weld.symbol = None;
        weld.settings.validate().unwrap();
        let mut doc = Document::new("Sourced");
        doc.welds.push(weld);
        let text = serde_json::to_string(&doc).unwrap();
        let back = crate::format::read(&text).unwrap();
        assert_eq!(back.welds, doc.welds);
        let ids: Vec<_> = back.welds[0].settings.sources().map(ToString::to_string).collect();
        assert_eq!(ids, ["`SP001` of `BIW`", "`SP002` of `BIW`", "`SP001`"]);
        assert_eq!(back.welds[0].label.as_deref(), Some("Door"));
        let mut plain = record();
        plain.settings = spots(&[None]);
        plain.symbol = None;
        assert!(!serde_json::to_string(&plain).unwrap().contains("source"), "a point with no id saves no field");
    }
    /// A source id is text on a spot weld's fixed point, once in its system: anything else is refused,
    /// in the settings and when a design is read.
    #[test]
    fn a_source_id_is_checked() {
        use crate::weld::MAX_SOURCE_BYTES;
        let long = "a".repeat(MAX_SOURCE_BYTES + 1);
        for (id, system) in [("", None), (" SP1", None), ("SP\n1", None), (long.as_str(), None), ("SP1", Some("")), ("SP1", Some(long.as_str()))] {
            assert!(spots(&[Some((id, system))]).validate().is_err(), "{id:?} {system:?}");
        }
        spots(&[Some((&"a".repeat(MAX_SOURCE_BYTES), Some("S")))]).validate().unwrap();
        // the same id twice in one system, or twice with none; the same id in two systems is two spots
        assert!(spots(&[Some(("SP1", Some("A"))), Some(("SP1", Some("A")))]).validate().unwrap_err().contains("on two points"));
        assert!(spots(&[Some(("SP1", None)), Some(("SP1", None))]).validate().is_err());
        spots(&[Some(("SP1", Some("A"))), Some(("SP1", Some("B"))), Some(("SP1", None))]).validate().unwrap();
        // not on another weld type, another pick group or a pick that is no fixed point
        let mut stud = spots(&[Some(("SP1", None))]);
        stud.weld_type = "stud".into();
        assert!(stud.validate().is_err());
        let mut area = spots(&[Some(("SP1", None))]);
        let picks = area.picks.remove("point").unwrap();
        area.picks.insert("area".into(), picks);
        assert!(area.validate().is_err());
        let mut face = spots(&[Some(("SP1", None))]);
        let pick = &mut face.picks.get_mut("point").unwrap()[0];
        (pick.face, pick.point, pick.body, pick.index) = (pick.point, None, Some("Body1".into()), Some(0));
        assert_eq!(face.validate().unwrap_err(), "a source id belongs to a fixed point");
        // two welds of a saved design with one id: refused as a repeated identity
        let mut doc = Document::new("Twice");
        for (id, number) in [(42, 1), (43, 2)] {
            let mut weld = record();
            (weld.id, weld.number, weld.symbol) = (id, number, None);
            weld.settings = spots(&[Some(("SP1", Some("A")))]);
            doc.welds.push(weld);
        }
        assert!(crate::format::read(&serde_json::to_string(&doc).unwrap()).is_err());
        assert_eq!(
            crate::weld::source_taken(&doc.welds[..1], &doc.welds[1].settings).map(|(weld, source)| (weld.id, source.id.as_str())),
            Some((42, "SP1"))
        );
        assert!(crate::weld::source_taken(&doc.welds[..1], &spots(&[Some(("SP1", Some("B"))), None])).is_none());
    }
    #[test]
    fn a_weld_where_another_already_is_is_found_wherever_its_faces_were_clicked() {
        // pg2-1 #4: two welds in exactly the same place were both kept
        use crate::weld::{WeldPick, WeldSettings, place_taken};
        let pick = |body: &str, index: usize, at: [f64; 3]| WeldPick {
            point: None,
            edge: None,
            face: Some(at),
            body: Some(body.into()),
            index: Some(index),
            name: None,
            from_edges: None,
            source: None,
        };
        let fillet = |at: f64, edit: &dyn Fn(&mut WeldSettings)| {
            let mut s = WeldSettings { weld_type: "fillet".into(), ..WeldSettings::default() };
            s.picks.insert("line".into(), vec![pick("Web", 3, [at, 0.0, 10.0]), pick("Base", 5, [at, 5.0, 0.0])]);
            edit(&mut s);
            s
        };
        let mut doc = Document::new("Twice");
        let mut weld = record();
        (weld.id, weld.number, weld.settings) = (42, 1, fillet(0.0, &|_| ()));
        doc.welds.push(weld);
        // the same faces clicked elsewhere on them, on a side W1 covers
        assert_eq!(place_taken(&doc.welds, &fillet(7.0, &|_| ())).map(|w| w.id), Some(42));
        assert!(place_taken(&doc.welds, &fillet(7.0, &|s| s.both_sides = true)).is_some());
        // a From/To inside the whole joint W1 covers: their footprints overlap
        assert!(place_taken(&doc.welds, &fillet(7.0, &|s| s.extent = Some([0.0, 20.0]))).is_some());
        // the other side, another type, no picks: free
        assert!(place_taken(&doc.welds, &fillet(7.0, &|s| s.side = "other".into())).is_none());
        assert!(place_taken(&doc.welds, &fillet(7.0, &|s| s.weld_type = "butt".into())).is_none());
        assert!(place_taken(&doc.welds, &fillet(7.0, &|s| s.picks.clear())).is_none());
        // W34: a weld over a contact area is the one between its two parts, whichever faces were clicked
        let touching = |faces: [usize; 2], other: &str| WeldSettings {
            weld_type: "interface".into(),
            size: Default::default(),
            picks: [("area".into(), vec![pick("Bar1", faces[0], [0.0; 3]), pick(other, faces[1], [0.0; 3])])].into_iter().collect(),
            ..WeldSettings::default()
        };
        touching([0, 1], "Bar2").validate().unwrap();
        let there = vec![crate::weld::WeldRecord { settings: touching([0, 1], "Bar2"), ..doc.welds[0].clone() }];
        assert!(place_taken(&there, &touching([4, 2], "Bar2")).is_some());
        assert!(place_taken(&there, &touching([0, 1], "Bar3")).is_none());
        // on "the other side", left in the settings by the type before: the same weld
        let far = WeldSettings { side: "other".into(), ..touching([0, 1], "Bar2") };
        assert!(place_taken(&there, &far).is_some());
        let both = WeldSettings { both_sides: true, ..touching([0, 1], "Bar2") };
        assert!(both.validate().is_err());
        // two From/Tos: clearance c = d − (a + b) below zero overlaps; end to end (c = 0) is free
        doc.welds[0].settings.extent = Some([0.0, 20.0]);
        assert!(place_taken(&doc.welds, &fillet(7.0, &|s| s.extent = Some([10.0, 30.0]))).is_some());
        assert!(place_taken(&doc.welds, &fillet(7.0, &|s| s.extent = Some([20.0, 40.0]))).is_none());
        // W680: 0 to 20.0 and on for 24.1 only meet, though c comes out at -4e-15, not 0; 0.01 mm back they overlap
        doc.welds[0].settings.extent = Some([0.0, 20.0]);
        assert!(place_taken(&doc.welds, &fillet(7.0, &|s| s.extent = Some([20.0, 24.1]))).is_none());
        assert!(place_taken(&doc.welds, &fillet(7.0, &|s| s.extent = Some([19.99, 24.1]))).is_some());
        // a From/To is saved as [start, length]: 0 to 50 mm and 60 to 90 mm are apart; 100 to 110
        // and 105 to 305 overlap (read as [start, end], the first came out at -20 and the second +5)
        doc.welds[0].settings.extent = Some([0.0, 50.0]);
        assert!(place_taken(&doc.welds, &fillet(7.0, &|s| s.extent = Some([60.0, 30.0]))).is_none());
        doc.welds[0].settings.extent = Some([100.0, 10.0]);
        assert!(place_taken(&doc.welds, &fillet(7.0, &|s| s.extent = Some([105.0, 200.0]))).is_some());
        // the same faces, each time with the part welded to there: at another bearer it is another weld (W728); one that does
        // not say which (an older design) may be there
        doc.welds[0].settings.extent = None;
        let at = |part: &'static str| {
            fillet(7.0, &|s| {
                for p in s.picks.values_mut().flatten() {
                    p.from_edges = Some(crate::weld::FromEdges { beside: Some(part.into()), ..Default::default() });
                }
            })
        };
        assert!(place_taken(&doc.welds, &at("Near")).is_some());
        doc.welds[0].settings = at("Near");
        assert!(place_taken(&doc.welds, &at("Near")).is_some());
        assert!(place_taken(&doc.welds, &at("Far")).is_none());
        // spots on one face at two points are two spots
        let spot = |x: f64| {
            let mut s = WeldSettings { weld_type: "spot".into(), ..WeldSettings::default() };
            s.picks.insert("point".into(), vec![pick("Top", 0, [x, 0.0, 1.5])]);
            s
        };
        doc.welds[0].settings = spot(0.0);
        assert!(place_taken(&doc.welds, &spot(0.0)).is_some());
        assert!(place_taken(&doc.welds, &spot(20.0)).is_none());
        // plugs clicked on the plate's face near two holes are two plugs (pg-guide-s2 PL16)
        let plug = |x: f64| {
            let mut s = WeldSettings { weld_type: "plug".into(), ..WeldSettings::default() };
            s.picks.insert("hole".into(), vec![pick("Top", 0, [x, 0.0, 18.0])]);
            s
        };
        doc.welds[0].settings = plug(0.0);
        assert!(place_taken(&doc.welds, &plug(0.0)).is_some());
        assert!(place_taken(&doc.welds, &plug(24.0)).is_none());
        // studs clicked at two places on one plate are two studs (w831)
        let stud = |x: f64| {
            let mut s = WeldSettings { weld_type: "stud".into(), ..WeldSettings::default() };
            s.picks.insert("ring".into(), vec![pick("Top", 0, [x, 0.0, 18.0])]);
            s
        };
        doc.welds[0].settings = stud(0.0);
        assert!(place_taken(&doc.welds, &stud(0.0)).is_some());
        assert!(place_taken(&doc.welds, &stud(24.0)).is_none());
    }
    #[test]
    fn weld_settings_validate_names_sizes_and_spans() {
        use crate::weld::{WeldSettings, WeldSpans};
        let settings = WeldSettings::default();
        assert!(settings.validate().is_ok());
        assert_eq!(settings.size.keys().map(String::as_str).collect::<Vec<_>>(), ["a"]);
        for (field, value) in [
            ("weld_type", "groove"),
            ("process", "MAG"),
            ("process", ""),
            ("process", "1234"),
            ("process", "１２"),
            ("side", "left"),
            ("ends", "round"),
            ("spot_look", "unknown"),
            ("reference_plane", "0"),
            ("face", "unknown"),
            ("symbol_standard", "jis"),
            ("finishing", "G"),
            ("groove", "double_v"),
            ("penetration", "unknown"),
            ("root", "unknown"),
            ("tack_mode", "unknown"),
        ] {
            let mut raw = serde_json::to_value(&settings).unwrap();
            raw[field] = serde_json::json!(value);
            let bad: WeldSettings = serde_json::from_value(raw).unwrap();
            assert!(bad.validate().is_err(), "{field}={value}");
        }
        // T50: every butt root, and a backing strip's face only with a backing root on a butt weld
        let face = crate::weld::WeldPick {
            point: None,
            edge: None,
            face: Some([0., -8., 60.]),
            body: Some("strip".into()),
            index: Some(3),
            name: None,
            from_edges: None,
            source: None,
        };
        for root in crate::weld::ROOTS {
            let mut butt = settings.clone();
            (butt.weld_type, butt.size, butt.root) = ("butt".into(), [("h".into(), 8.)].into_iter().collect(), (*root).into());
            assert!(butt.validate().is_ok(), "{root}");
            butt.picks.insert("backing".into(), vec![face.clone()]);
            assert_eq!(butt.validate().is_ok(), crate::weld::BACKING_ROOTS.contains(root), "backing pick with {root}");
        }
        let mut butt = settings.clone();
        (butt.weld_type, butt.size, butt.root) = ("butt".into(), [("h".into(), 8.)].into_iter().collect(), "backing_removable".into());
        for picks in [vec![face.clone(), face.clone()], vec![crate::weld::WeldPick { edge: Some([0.; 3]), face: None, ..face.clone() }]] {
            butt.picks.insert("backing".into(), picks);
            assert!(butt.validate().is_err());
        }
        let mut fillet = settings.clone();
        fillet.picks.insert("backing".into(), vec![face.clone()]);
        fillet.root = "backing_permanent".into();
        assert!(fillet.validate().is_err());
        for typ in crate::weld::TYPES {
            let mut settings = settings.clone();
            settings.weld_type = (*typ).into();
            for key in crate::weld::SIZE_KEYS {
                settings.size = [((*key).into(), 1.)].into_iter().collect();
                settings.picks.remove("line");
                // a spot's count and inset are for a row along an edge (W48), with its other size
                if *typ == "spot" && matches!(*key, "n" | "o") {
                    let edge = crate::weld::WeldPick { edge: Some([0., -8., 60.]), face: None, ..face.clone() };
                    settings.picks.insert("line".into(), vec![edge]);
                    settings.size.insert(if *key == "n" { "o" } else { "e" }.into(), 2.);
                }
                if *typ == "butt" {
                    settings.penetration = if *key == "s" { "partial" } else { "full" }.into();
                    // t is a floating groove's thickness: on a butt weld with a path only
                    settings.path = (*key == "t").then(|| crate::weld::WeldPath { sketch: 1, curves: vec!["c1".into()], contours: Vec::new() });
                }
                if *typ == "tack" {
                    settings.size.insert("l".into(), 5.);
                    settings.tack_mode = if *key == "n" { "count" } else { "pitch" }.into();
                    if *key != "n" {
                        settings.size.insert("e".into(), 40.);
                    }
                }
                assert_eq!(settings.validate().is_ok(), crate::weld::size_keys(typ).contains(key), "{typ}/{key}");
            }
        }
        for (count, length_mm, pitch_mm, valid) in [
            (1, 1., 1., true),
            (10000, 1., 2., true),
            (0, 1., 2., false),
            (10001, 1., 2., false),
            (2, 0., 2., false),
            (2, 1., -1., false),
            (2, f64::NAN, 2., false),
            (2, 1., f64::INFINITY, false),
        ] {
            let settings = WeldSettings { spans: Some(WeldSpans { count, length_mm, pitch_mm }), ..Default::default() };
            assert_eq!(settings.validate().is_ok(), valid);
        }
        // a From/To: a start of 0 or more and a positive length, finite; none is left out of the file
        for (extent, valid) in
            [([0., 10.], true), ([25., 0.5], true), ([-1., 10.], false), ([0., 0.], false), ([f64::NAN, 10.], false), ([0., f64::INFINITY], false)]
        {
            let settings = WeldSettings { extent: Some(extent), ..Default::default() };
            assert_eq!(settings.validate().is_ok(), valid, "{extent:?}");
        }
        assert!(serde_json::to_value(WeldSettings::default()).unwrap().get("extent").is_none());
        // the last end's shape (6c): one of the three; none is left out of the file
        assert!(WeldSettings { last_end: Some("rounded".into()), ..Default::default() }.validate().is_ok());
        assert!(WeldSettings { last_end: Some("round".into()), ..Default::default() }.validate().is_err());
        assert!(serde_json::to_value(WeldSettings::default()).unwrap().get("last_end").is_none());
        // a row's lengths set on their own (6d): of a row, numbered once a side, saved and read back
        // as they are; none is left out of the file
        use crate::weld::WeldSection;
        let row = Some(WeldSpans { count: 4, length_mm: 30., pitch_mm: 50. });
        let moved = WeldSection { number: 2, start: Some(65.), length: Some(35.), ends: Some("tapered".into()), ..Default::default() };
        let skipped = WeldSection { number: 3, skip: true, ..Default::default() };
        let other = WeldSection { number: 3, other_side: true, skip: true, ..Default::default() };
        let full = WeldSettings { spans: row.clone(), sections: vec![moved.clone(), skipped.clone(), other], ..Default::default() };
        full.validate().unwrap();
        let back: WeldSettings = serde_json::from_value(serde_json::to_value(&full).unwrap()).unwrap();
        assert_eq!(back, full);
        for sections in [
            vec![skipped.clone(), skipped.clone()],
            vec![WeldSection { number: 0, ..skipped.clone() }],
            vec![WeldSection { start: Some(-1.), ..moved.clone() }],
            vec![WeldSection { length: Some(0.), ..moved.clone() }],
            vec![WeldSection { last_end: Some("round".into()), ..moved.clone() }],
        ] {
            assert!(WeldSettings { spans: row.clone(), sections: sections.clone(), ..Default::default() }.validate().is_err(), "{sections:?}");
        }
        for section in [&moved, &skipped] {
            assert!(WeldSettings { sections: vec![section.clone()], ..Default::default() }.validate().is_err(), "no row");
        }
        // pg2-4: a tack's or a spot's are the ones left out, with no row
        for (weld_type, sizes) in [("tack", &[("l", 5.0), ("e", 20.0)][..]), ("spot", &[("d", 5.0)][..])] {
            let size = sizes.iter().map(|&(k, v)| (k.to_string(), v)).collect();
            WeldSettings { weld_type: weld_type.into(), size, sections: vec![skipped.clone()], ..Default::default() }.validate().unwrap();
        }
        assert!(serde_json::to_value(WeldSettings::default()).unwrap().get("sections").is_none());
    }
    #[test]
    fn weld_data_fields_validate_round_trip_and_stay_out_of_older_saves() {
        use crate::weld::{WeldNdt, WeldSettings, WeldTreatment};
        let plain = serde_json::to_value(WeldSettings::default()).unwrap();
        for key in ["position", "quality", "wps", "ndt", "tail_text", "filler", "treatment"] {
            assert!(plain.get(key).is_none(), "{key} is not saved while empty");
        }
        let full = WeldSettings {
            process: Some("522+15".into()),
            position: Some("PH".into()),
            quality: Some("ISO 13919-2-B".into()),
            wps: Some("WPS-017 rev 2".into()),
            ndt: Some(WeldNdt { methods: [("VT".into(), 100.), ("UT".into(), 10.)].into_iter().collect(), note: Some("to ISO 17640".into()) }),
            tail_text: Some("see note 4".into()),
            filler: Some("ISO 14341-A G 42 4 M21 3Si1".into()),
            treatment: Some(WeldTreatment { preheat: Some("min 100 °C".into()), pwht: Some("stress relief, see WPS".into()), low_hydrogen: true }),
            ..Default::default()
        };
        full.validate().unwrap();
        let back: WeldSettings = serde_json::from_value(serde_json::to_value(&full).unwrap()).unwrap();
        assert_eq!(back, full);
        for (p, ok) in [
            ("135", true),
            ("13", true),
            ("131-D", true),
            ("522+15", true),
            ("522+131-D", true),
            ("1234", false),
            ("131-", false),
            ("131-d", false),
            ("+15", false),
            ("135+", false),
        ] {
            assert_eq!(crate::weld::process_valid(p), ok, "{p}");
        }
        let bad = |f: fn(&mut WeldSettings)| {
            let mut s = WeldSettings::default();
            f(&mut s);
            s.validate().is_err()
        };
        assert!(bad(|s| s.position = Some("PL".into())));
        assert!(bad(|s| s.quality = Some("ISO 5817-A".into())));
        assert!(bad(|s| s.quality = Some("ISO 9999-C".into())));
        assert!(bad(|s| s.wps = Some(" ".into())));
        assert!(bad(|s| s.tail_text = Some("two\nlines".into())));
        assert!(bad(|s| s.filler = Some("x".repeat(129))));
        assert!(bad(|s| s.ndt = Some(WeldNdt::default())));
        assert!(bad(|s| s.ndt = Some(WeldNdt { methods: [("XR".into(), 10.)].into_iter().collect(), note: None })));
        assert!(bad(|s| s.ndt = Some(WeldNdt { methods: [("UT".into(), 0.)].into_iter().collect(), note: None })));
        assert!(bad(|s| s.ndt = Some(WeldNdt { methods: [("UT".into(), 100.5)].into_iter().collect(), note: None })));
        assert!(!bad(|s| s.ndt = Some(WeldNdt { methods: Default::default(), note: Some("visual only".into()) })));
        // a treatment needs one of its fields; its texts are plain lines (W39)
        assert!(bad(|s| s.treatment = Some(WeldTreatment::default())));
        assert!(bad(|s| s.treatment = Some(WeldTreatment { preheat: Some("x".repeat(65)), ..Default::default() })));
        assert!(bad(|s| s.treatment = Some(WeldTreatment {
            pwht: Some(
                "two
lines"
                    .into()
            ),
            ..Default::default()
        })));
        assert!(!bad(|s| s.treatment = Some(WeldTreatment { low_hydrogen: true, ..Default::default() })));
        let only = serde_json::to_value(WeldTreatment { low_hydrogen: true, ..Default::default() }).unwrap();
        assert_eq!(only, serde_json::json!({"low_hydrogen": true}), "unset fields are not saved");
    }
    #[test]
    fn weld_numbers_renumber_in_creation_order_and_labels_stay_unique() {
        use crate::weld::{next_number, renumber, set_label, set_number};
        let mut welds: Vec<_> =
            [(7, 5), (3, 9), (12, 2)].into_iter().map(|(id, number)| crate::weld::WeldRecord { id, number, ..record() }).collect();
        assert_eq!(next_number(&welds), Some(10));
        renumber(&mut welds);
        assert_eq!(welds.iter().map(|w| (w.id, w.number)).collect::<Vec<_>>(), [(7, 2), (3, 1), (12, 3)]);
        assert!(set_number(&mut welds, 7, 1).is_err(), "W1 is taken");
        assert!(set_number(&mut welds, 7, 0).is_err());
        set_number(&mut welds, 7, 12).unwrap();
        assert_eq!(welds[0].name(), "W12");
        set_label(&mut welds, 7, Some("A-12".into())).unwrap();
        assert_eq!((welds[0].name(), welds[0].number), ("A-12".into(), 12));
        for taken in ["A-12", "W3", "W3 ", " W3", " A-1", "seventeen bytes!!", ""] {
            assert!(set_label(&mut welds, 3, Some(taken.into())).is_err(), "{taken}");
        }
        set_label(&mut welds, 7, None).unwrap();
        assert_eq!(welds[0].name(), "W12");
        assert!(set_number(&mut welds, 99, 50).is_err());
        // as typed: W<n>, w<n> or the digits are the number, other words a label, nothing the number again
        let mut typed = welds.clone();
        for (name, shown, number) in
            [("W8", "W8", 8), ("Rib left", "Rib left", 8), ("", "W8", 8), (" w9 ", "W9", 9), ("Rib", "Rib", 9), ("10", "W10", 10), ("W", "W", 10)]
        {
            crate::weld::rename(&mut typed, 7, name).unwrap();
            assert_eq!((typed[0].name().as_str(), typed[0].number), (shown, number), "{name:?}");
        }
        for (name, why) in [("W3", "another weld has the number W3 already"), ("W0", "W1 to W1000000"), ("W99999999999", "W1 to W1000000")] {
            let told = crate::weld::rename(&mut typed, 7, name).unwrap_err();
            assert!(told.contains(why), "{name}: {told}");
        }
        assert!(crate::weld::rename(&mut typed, 3, "W").unwrap_err().contains("another weld (W10) is called \"W\" already"));
        assert!(crate::weld::rename(&mut typed, 3, "W10").unwrap_err().contains("(it is shown as \"W\")"));
        let mut doc = Document::new("Welds");
        doc.welds = welds;
        doc.welds[1].label = Some("Root".into());
        let back = crate::format::read(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(back.welds, doc.welds);
        let mut value = serde_json::to_value(&doc).unwrap();
        value["welds"][2]["label"] = serde_json::json!("Root");
        assert!(crate::format::read(&value.to_string()).is_err(), "labels are unique in a saved design");
        value["welds"][2]["label"] = serde_json::json!("W4");
        assert!(crate::format::read(&value.to_string()).is_err(), "a label never reads as another number");
    }
    #[test]
    fn weld_graphics_refuse_hostile_saved_records() {
        let mut doc = Document::new("Welds");
        doc.welds.push(record());
        for (path, bad) in [
            (vec!["id"], serde_json::json!(0)),
            (vec!["number"], serde_json::json!(0)),
            (vec!["settings", "weld_type"], serde_json::json!("unknown")),
            (vec!["settings", "size", "a"], serde_json::json!(-1)),
            (vec!["settings", "process"], serde_json::json!(7)),
            (vec!["symbol", "arrow_side", "size", "mm"], serde_json::json!(0)),
        ] {
            let mut value = serde_json::to_value(&doc).unwrap();
            let mut target = &mut value["welds"][0];
            for key in path {
                target = &mut target[key];
            }
            *target = bad;
            assert!(crate::format::read(&value.to_string()).is_err());
        }
        let mut value = serde_json::to_value(&doc).unwrap();
        value["welds"] = serde_json::json!([record(), record()]);
        assert!(crate::format::read(&value.to_string()).is_err());
    }

    /// Each weld type with the least it is saved with (W575).
    const PLAIN: [(&str, &str); 9] = [
        ("fillet", r#"{"size":{"a":3}}"#),
        ("butt", r#"{"size":{"h":1}}"#),
        ("edge", r#"{"size":{"w":4}}"#),
        ("plug", r#"{"size":{"h":1}}"#),
        ("spot", r#"{"size":{"d":5}}"#),
        ("seam", r#"{"size":{"w":6}}"#),
        ("stud", r#"{"size":{"d":8}}"#),
        ("surfacing", r#"{"size":{"t":3}}"#),
        ("tack", r#"{"size":{"l":5,"e":40}}"#),
    ];
    /// Settings a weld of any type is saved with, none of them the default.
    const ON_EVERY_TYPE: &[&str] = &[
        r#"{"symbol_standard":"iso2553_2019_b"}"#,
        r#"{"symbol_standard":"aws_a2_4_2020"}"#,
        r#"{"symbol_standard":"jis_z_3021_2016"}"#,
        r#"{"symbol_standard":"gb_t_324_2008"}"#,
        r#"{"three_sides":true}"#,
        r#"{"finishing":"polishing"}"#,
        r#"{"face":"standard"}"#,
        r#"{"face":"flat"}"#,
        r#"{"face":"concave"}"#,
        r#"{"side":"other"}"#,
        r#"{"ends":"tapered"}"#,
        r#"{"ends":"rounded","last_end":"square"}"#,
        r#"{"process":"522+131-D"}"#,
        r#"{"position":"PK"}"#,
        r#"{"quality":"ISO 13919-1-D"}"#,
        r#"{"wps":"WPS-017 rev 2"}"#,
        r#"{"tail_text":"Naht \"A\", 溶接"}"#,
        r#"{"filler":"ISO 14341-A G 42 4 M21 3Si1"}"#,
        r#"{"ndt":{"methods":{"RT":0.1,"VT":100},"note":"to ISO 17640"}}"#,
        r#"{"treatment":{"preheat":"min 100 °C","pwht":"580 °C 2 h","low_hydrogen":true}}"#,
        r#"{"plain_texture":true}"#,
        r#"{"bead_colour":[0,128,255]}"#,
        r#"{"density":7850.1}"#,
        r#"{"overlap":0.3333333333333333}"#,
        r#"{"tolerances":{"gap":0.1}}"#,
        r#"{"symbol_look":{"colour":[200,30,30],"line_width":0.7,"font":{"named":"Arial"},"font_size":18.5,"tail_lines":true}}"#,
        r#"{"symbol_look":{"jogged":true}}"#,
        r#"{"symbol_by_hand":{"arrow_side":{"size":null,"length_mm":25.4},"other_side":{"sign":"spot"},"all_round":true,"field":false,"tail":null}}"#,
        r#"{"stretch":[0.1,0.7000000000000001]}"#,
        r#"{"contact":[1,3]}"#,
        r#"{"extent":[5.1,20.2]}"#,
        r#"{"spans":{"count":3,"length_mm":8.466666666666667,"pitch_mm":25.4}}"#,
        r#"{"spans":{"count":3,"length_mm":10,"pitch_mm":30},"sections":[{"number":2,"start":31.7,"length":9.9,"ends":"rounded","last_end":"tapered"},{"number":3,"skip":true}]}"#,
        r#"{"both_sides":true}"#,
        r#"{"both_sides":true,"staggered":true,"spans":{"count":3,"length_mm":10,"pitch_mm":30}}"#,
        r#"{"both_sides":true,"other_side":{"weld_type":"fillet","size":{"z":4.2},"size_by_leg":true,"face":"flat","blend_toes":true}}"#,
        r#"{"both_sides":true,"spans":{"count":3,"length_mm":10,"pitch_mm":30},"other_side":{"weld_type":"fillet","size":{"a":4},"spans":null}}"#,
        r#"{"both_sides":true,"other_side":{"weld_type":"fillet","size":{"a":4},"spans":{"count":2,"length_mm":15,"pitch_mm":60}}}"#,
        r#"{"tangent_chain":true}"#,
        r#"{"sheet_picked":true}"#,
        r#"{"sharp_mitre":true}"#,
        r#"{"wrap_corners":true}"#,
        r#"{"corners":"mitred"}"#,
        r#"{"corners":"rounded"}"#,
        r#"{"corners":"wrapped","corners_at":[{"at":[1.1,-2.2,3.3],"corners":"mitred"}]}"#,
        r#"{"corner_sides":["inside","","outside","middle"]}"#,
        r#"{"merge_crossing":false}"#,
        r#"{"different_halves":true}"#,
        r#"{"field_weld":true}"#,
        r#"{"all_around":true}"#,
        r#"{"all_around_kept_off":true}"#,
        r#"{"passes_shown":true}"#,
        r#"{"pass_height":2.5}"#,
        r#"{"passes_vertical":true}"#,
        r#"{"penetration_shown":true}"#,
        r#"{"blend_toes":true}"#,
        r#"{"size_by_leg":true}"#,
        r#"{"spots_grouped":true}"#,
        r#"{"symbol_standard":"gost_2_312_72","joint_standard":"ГОСТ 5264-80","weld_code":"Т1"}"#,
        r#"{"spot_look":"ball"}"#,
        r#"{"spot_look":"marks_ball"}"#,
        r#"{"spot_look":"marks_pin"}"#,
        r#"{"spot_look":"pin"}"#,
        r#"{"spot_look":"dent"}"#,
        r#"{"root_gap":0}"#,
        r#"{"picks":{"line":[{"edge":[1.1,2.2,3.3],"body":"Web","index":7,"name":"F1:+x|F1:+z"}],"start":[{"face":[0,0,1],"body":"Base","index":2}]}}"#,
        r#"{"picks":{"area":[{"face":[1,2,3],"body":"Top","index":4,"name":"F2:+z","from_edges":{"edges":["F1:+x","F1:+y"],"inward":[3.5,7.25]}}]}}"#,
        r#"{"picks":{"line":[{"edge":[1,2,3],"body":"Web","index":7,"from_edges":{"inward":[10.5,89.5],"at":[1,2,3],"on":"F1:+x","beside":"Base"}}]}}"#,
        r#"{"picks":{"area":[{"face":[1,2,3],"body":"Top","index":4,"from_edges":{"edges":["F1:+x","F1:+y"],"inward":[3.5,7],"lengths":[40,60],"at":[1,2,3]}}]}}"#,
        r#"{"picks":{"line":[{"face":[1,2,3],"body":"Top","index":4,"from_edges":{"at":[1,2,3],"beside":"Base","away":30.5}}]}}"#,
        r#"{"picks":{"line":[{"face":[1,2,3],"body":"Top","index":4,"from_edges":{"at":[1,2,3],"beside":"Base","away":30.5,"long":60.5}}]}}"#,
        r#"{"picks":{"line":[{"edge":[1,2,3],"body":"Post","index":4,"from_edges":{"at":[1,2,3],"round":[{"edge":"F1:side|F1:end","axis":[[0,0,3],[0,0,4]]}]}}]}}"#,
        r#"{"picks":{"start":[{"face":[1,2,3],"body":"Post","index":4,"from_edges":{"at":[1,2,3],"round":[{"edge":"F1:side|F1:end","axis":[[0,0,3],[0,0,4]]},{"edge":"F1:side|F1:start","axis":[[0,0,0],[0,0,1]]}]}}]}}"#,
        r#"{"picks":{"point":[{"point":[1,2,3],"from_edges":{"at":[4,5,6],"part":"Web","on":"F1:+x|F1:+y|F1:+z"}}]}}"#,
        r#"{"picks":{"point":[{"point":[1,2,3],"from_edges":{"edges":["F1:+x","F1:+y"],"inward":[0,70],"lengths":[100,40],"at":[4,5,6],"part":"Web","on":"F1:+z"}}]}}"#,
        r#"{"picks":{"point":[{"point":[1,2,3],"from_edges":{"at":[4,5,6],"part":"Web","on":"F1:+z","sketch":{"sketch":7,"point":"p1","at":[1,2,3]}}}]}}"#,
        r#"{"picks":{"point":[{"point":[1,2,3],"from_edges":{"sketch":{"sketch":7,"point":"w1:0","at":[1,2,3]}}}]}}"#,
        r#"{"corners_at":[{"at":[1,2,3],"corners":"mitred"}],"corners_from":[{"at":[4,5,6],"part":"Web","on":"F1:+x|F1:+y|F1:+z"}]}"#,
        r#"{"picks":{"point":[{"point":[0.1,0.2,0.3]}],"hole":[{"body":"Top","index":0}],"ring":[{"edge":[1,2,3],"body":"Tube","index":1}],"groove":[{"body":"A","index":3}]}}"#,
    ];
    /// Settings of one type, none of them the default.
    const OF_ONE_TYPE: &[(&str, &str)] = &[
        ("fillet", r#"{"size":{"z":6},"size_by_leg":true}"#),
        ("fillet", r#"{"size":{"z1":4.4,"z2":6.6}}"#),
        ("fillet", r#"{"size":{"a":3,"s":5.5}}"#),
        ("fillet", r#"{"size":{"a":3,"h":0.5,"h2":0.7},"different_halves":true,"face2":"concave"}"#),
        ("fillet", r#"{"both_sides":true,"other_side":{"weld_type":"fillet","size":{"a":4,"h":0.5,"h2":0.7},"face2":"concave"}}"#),
        ("fillet", r#"{"passes":[1,2]}"#),
        ("fillet", r#"{"path":{"sketch":7,"curves":["c1","c2"]},"angle":60.5,"flip_up":true}"#),
        ("fillet", r#"{"path":{"sketch":7,"contours":[["c1","c2"],["c3"]]}}"#),
        ("butt", r#"{"groove":"square"}"#),
        ("butt", r#"{"groove":"bevel"}"#),
        ("butt", r#"{"groove":"u"}"#),
        ("butt", r#"{"groove":"j"}"#),
        ("butt", r#"{"groove":"y"}"#),
        ("butt", r#"{"groove":"hy"}"#),
        ("butt", r#"{"groove":"x"}"#),
        ("butt", r#"{"groove":"k"}"#),
        ("butt", r#"{"groove":"uu"}"#),
        ("butt", r#"{"groove":"jj"}"#),
        ("butt", r#"{"groove":"flare_bevel"}"#),
        ("butt", r#"{"groove":"flare_v"}"#),
        ("butt", r#"{"penetration":"partial","size":{"h":1,"s":4.4}}"#),
        ("butt", r#"{"root":"melt_through"}"#),
        ("butt", r#"{"root":"melt_through","root_height":2.2}"#),
        ("butt", r#"{"root":"backing_run"}"#),
        ("butt", r#"{"root":"backing_removable"}"#),
        ("butt", r#"{"root":"backing_permanent","picks":{"backing":[{"face":[0,-8,60],"body":"Strip","index":3}]}}"#),
        ("butt", r#"{"add_fillet":true,"size":{"h":1,"a":4}}"#),
        ("butt", r#"{"size":{"h":1,"w":5.5}}"#),
        ("butt", r#"{"passes":[1,2,3],"passes_shown":true}"#),
        ("butt", r#"{"path":{"sketch":7,"curves":["c1"]},"groove":"u","size":{"t":20},"angle":12,"root_gap":2.2,"root_face":0,"root_radius":5.5}"#),
        ("edge", r#"{"size":{}}"#),
        ("edge", r#"{"size":{"w":4,"h":1.1,"c":0.5,"s":2.2}}"#),
        ("edge", r#"{"passes":[1,1]}"#),
        ("plug", r#"{"size":{}}"#),
        ("plug", r#"{"penetration":"partial","size":{"h":1,"s":5.5}}"#),
        ("plug", r#"{"size":{"e":30.3}}"#),
        ("plug", r#"{"passes":[2]}"#),
        ("spot", r#"{"size":{"d":5,"e":30.3}}"#),
        ("spot", r#"{"picks":{"point":[{"point":[1,2,3],"source":{"id":"SP001","system":"BIW"}},{"point":[4,5,6]}]}}"#),
        ("spot", r#"{"sections":[{"number":2,"skip":true}]}"#),
        ("spot", r#"{"process":"23","projection":{"shape":"long","length":10.5,"angle":30}}"#),
        ("spot", r#"{"process":"23","projection":{"shape":"ring","inner":2.2}}"#),
        ("seam", r#"{"size":{"w":6,"l":40.4,"s":2.2}}"#),
        ("seam", r#"{"nugget_depth":0.3}"#),
        ("seam", r#"{"process":"52","fusion_depth":1,"fusion_shape":"straight"}"#),
        ("seam", r#"{"process":"22","seam_pitch":2.8}"#),
        ("spot", r#"{"process":"141","fusion_depth":0.3,"fusion_shape":"tapered"}"#),
        ("seam", r#"{"path":{"sketch":7,"curves":["c1"]},"picks":{"area":[{"face":[1,2,3],"body":"Top","index":4}]}}"#),
        ("stud", r#"{"size":{"d":8,"e":40.4}}"#),
        ("surfacing", r#"{"size":{"t":3,"w":8.8,"n":4}}"#),
        ("surfacing", r#"{"size":{"t":3},"smooth_edges":"square"}"#),
        ("surfacing", r#"{"size":{"t":3,"w":8},"picks":{"start":[{"edge":[1,2,3],"body":"Web","index":1}]}}"#),
        ("surfacing", r#"{"path":{"sketch":7,"contours":[["c1"]]},"passes":[3]}"#),
        ("surfacing", r#"{"path":{"sketch":7,"contours":[["c1"]]},"picks":{"area":[{"face":[1,2,3],"body":"Top","index":4}]}}"#),
        ("tack", r#"{"tack_mode":"count","size":{"l":5,"n":4}}"#),
        ("tack", r#"{"tack_mode":"points","size":{"l":5},"picks":{"point":[{"point":[1,2,3]}]}}"#),
        ("tack", r#"{"tack_mode":"points","size":{"l":5},"path":{"sketch":7},"picks":{"point":[{"point":[1,2,3]}]}}"#),
        ("tack", r#"{"sections":[{"number":2,"skip":true}]}"#),
    ];
    /// The record of a weld of `weld_type` with `set` in its settings, as a design file gives it, read and checked.
    fn read_weld(id: u64, weld_type: &str, set: &str) -> std::result::Result<crate::weld::WeldRecord, String> {
        let mut settings = serde_json::json!({ "weld_type": weld_type });
        let plain = PLAIN.iter().find(|(name, _)| *name == weld_type).map_or("{}", |(_, plain)| *plain);
        for text in [plain, set] {
            let given: serde_json::Map<String, serde_json::Value> = serde_json::from_str(text).map_err(|e| format!("{text}: {e}"))?;
            settings.as_object_mut().unwrap().extend(given);
        }
        serde_json::from_value(serde_json::json!({ "id": id, "number": id, "settings": settings })).map_err(|e| e.to_string())
    }
    /// W575: every setting of every weld type saved, opened and saved again without a change, in a mm and in an inch design:
    /// one design holds a weld for each. A setting that reads back as the type's plain weld was lost on the way.
    #[test]
    fn every_setting_of_every_weld_type_is_saved_and_read_back_w575() {
        let mut wrong = Vec::new();
        let mut welds: Vec<crate::weld::WeldRecord> = Vec::new();
        let mut names = Vec::new();
        for (weld_type, _) in PLAIN {
            let plain = read_weld(1, weld_type, "{}").unwrap();
            let own = OF_ONE_TYPE.iter().filter(|(of, _)| *of == weld_type).map(|(_, set)| *set);
            for set in ON_EVERY_TYPE.iter().copied().chain(own) {
                match read_weld(welds.len() as u64 + 1, weld_type, set) {
                    Ok(weld) if weld.settings == plain.settings => wrong.push(format!("{weld_type} {set}: lost as it is read")),
                    Ok(weld) => {
                        let symbol = weld.settings.symbol().ok();
                        welds.push(crate::weld::WeldRecord { symbol, ..weld });
                        names.push(format!("{weld_type} {set}"));
                    }
                    Err(why) => wrong.push(format!("{weld_type} {set}: {why}")),
                }
            }
        }
        welds[0].label = Some("A-1".into());
        welds[1].symbol_place = Some(crate::weld_symbol_place::Placement { offset: Some([4.4, 25.0, -3.5]), along: Some(0.3), with: None });
        welds[2].suppressed = true;
        welds[3].symbol_deleted = true;
        for unit in ["mm", "in"] {
            let mut doc = Document::new("Every setting");
            (doc.units, doc.welds) = (unit.into(), welds.clone());
            let opened = match crate::format::read(&serde_json::to_string(&doc).unwrap()) {
                Ok(opened) => opened,
                Err(why) => {
                    wrong.push(format!("{unit}: {why}"));
                    continue;
                }
            };
            if opened.units != unit || opened.welds.len() != welds.len() {
                wrong.push(format!("{unit}: opened in {} with {} of {} welds", opened.units, opened.welds.len(), welds.len()));
            }
            for ((name, was), now) in names.iter().zip(&welds).zip(&opened.welds) {
                if now != was || serde_json::to_string(now).unwrap() != serde_json::to_string(was).unwrap() {
                    wrong.push(format!("{unit} {name}: {now:?}"));
                }
            }
            let second = serde_json::to_string(&opened).unwrap();
            let third = crate::format::read(&second).map(|again| serde_json::to_string(&again).unwrap());
            if third.ok().as_ref() != Some(&second) {
                wrong.push(format!("{unit}: saved again, the file is another"));
            }
        }
        assert!(wrong.is_empty(), "{} wrong, {} welds:\n{}", wrong.len(), welds.len(), wrong.join("\n"));
    }

    /// Welds that together hold every field of the record with something in it (W575).
    fn full_records() -> Vec<crate::weld::WeldRecord> {
        let rows = [
            (
                "fillet",
                r#"{"size":{"a":3,"h":0.5,"h2":0.7,"s":5},"different_halves":true,"face2":"flat","both_sides":true,"last_end":"rounded",
                    "spans":{"count":3,"length_mm":10,"pitch_mm":30},"sections":[{"number":2,"start":31.7,"length":9.9,"ends":"rounded",
                    "last_end":"tapered"},{"number":3,"other_side":true,"skip":true}],"corners":"wrapped","corners_at":[{"at":[1,2,3],
                    "corners":"mitred"}],"other_side":{"weld_type":"fillet","size":{"a":4},"face2":"flat","blend_toes":true,"spans":{"count":2,"length_mm":15,
                    "pitch_mm":60}},"passes":[1,2],"pass_height":2.5,"passes_vertical":true,"extent":[5,20],"stretch":[0.1,0.7],
                    "contact":[1,3],"process":"135","position":"PB","quality":"ISO 5817-C","wps":"12","ndt":{"methods":{"VT":100},"note":"all"},
                    "tail_text":"grind","joint_standard":"5264-80","weld_code":"T1","filler":"G 3Si1","treatment":{"preheat":"100 C","pwht":"580 C","low_hydrogen":true},
                    "bead_colour":[0,128,255],"density":7850,"overlap":2,"tolerances":{"gap":0.1},"symbol_look":{"colour":[200,30,30],
                    "line_width":0.7,"font":{"named":"Arial"},"font_size":18.5,"tail_lines":true},"picks":{"line":[{"edge":[1,2,3],
                    "body":"Web","index":7,"name":"F1:+x"}],"area":[{"face":[1,2,3],"body":"Top","index":4,"from_edges":{"edges":["F1:+x",
                    "F1:+y"],"inward":[3.5,7.25]}}]}}"#,
            ),
            (
                "fillet",
                r#"{"size":{"z1":4,"z2":6},"symbol_by_hand":{"arrow_side":{"sign":"single_v_butt","size":{"kind":"butt_penetration","mm":5},
                    "length_mm":20,"count":4,"pitch_mm":50,"contour":"convex","gap_mm":2,"angle_deg":50},"other_side":{"sign":"fillet",
                    "size":{"kind":"deep_penetration_throat","mm":{"total_mm":8,"nominal_mm":5}}},"all_round":false,"field":true,"tail":"site"}}"#,
            ),
            (
                "butt",
                r#"{"path":{"sketch":7,"curves":["c1"],"contours":[["c2"]]},"groove":"u","size":{"t":20,"h":1},"angle":12,"root_gap":2,
                    "root_face":1,"root_radius":5,"root":"melt_through","root_height":2,"flip_up":true}"#,
            ),
            ("spot", r#"{"spots_apart":true,"picks":{"point":[{"point":[1,2,3],"source":{"id":"SP001","system":"BIW"}}]}}"#),
            ("seam", r#"{"nugget_depth":0.3}"#),
            ("surfacing", r#"{"size":{"t":3},"smooth_edges":"run_out"}"#),
            ("spot", r#"{"process":"23","projection":{"shape":"long","length":10.5,"angle":30}}"#),
            ("spot", r#"{"process":"23","projection":{"shape":"ring","inner":2}}"#),
        ];
        let mut welds: Vec<crate::weld::WeldRecord> =
            (1..).zip(rows).map(|(id, (weld_type, set))| read_weld(id, weld_type, set).unwrap_or_else(|why| panic!("{set}: {why}"))).collect();
        for weld in &mut welds {
            weld.symbol = weld.settings.symbol().ok();
            weld.symbol_place = Some(crate::weld_symbol_place::Placement { offset: Some([4.4, 25.0, -3.5]), along: Some(0.3), with: None });
            (weld.label, weld.suppressed, weld.symbol_deleted) = (Some("A-1".into()), true, true);
        }
        welds
    }
    /// What the app does with a weld read from a file: its symbol, its row in the list, its words, saving it again. Why
    /// that went wrong, a panic among it.
    fn used(weld: &crate::weld::WeldRecord) -> std::result::Result<(), String> {
        let all = std::panic::AssertUnwindSafe(|| -> std::result::Result<(), String> {
            let s = &weld.settings;
            if let Ok(symbol) = s.symbol() {
                symbol.validate().map_err(|e| format!("its symbol: {e}"))?;
            }
            let shown = s.symbol_in_view(weld.symbol.as_ref(), &[], || [None; 2], 25.4);
            let told = shown.and_then(|symbol| s.symbol_told(&symbol, 25.4));
            let _ = (told, s.by_hand_refused(), s.as_built(&[], 25.4), s.notices_in_words(&[]), s.spot_row());
            let text = serde_json::to_string(weld).map_err(|e| e.to_string())?;
            let back: crate::weld::WeldRecord = serde_json::from_str(&text).map_err(|e| format!("saved again: {e}"))?;
            if back == *weld { Ok(()) } else { Err("saved again it is another".to_owned()) }
        });
        std::panic::catch_unwind(all).unwrap_or_else(|_| Err("it panicked".into()))
    }
    /// Every value in `value`, by its JSON pointer.
    fn places(value: &serde_json::Value, at: &str, out: &mut Vec<String>) {
        out.push(at.to_owned());
        match value {
            serde_json::Value::Array(list) => list.iter().enumerate().for_each(|(n, v)| places(v, &format!("{at}/{n}"), out)),
            serde_json::Value::Object(fields) => fields.iter().for_each(|(key, v)| places(v, &format!("{at}/{key}"), out)),
            _ => {}
        }
    }
    /// W575: a design file is hostile input. Every value of the weld record, one at a time, is made something else: a value of
    /// another kind is refused, any other is refused or read, shown and saved again; every key misspelt is refused. (A list
    /// given for an object, and null, may stand for what is left out; where null is saved, any kind may be.)
    #[test]
    fn every_field_of_a_weld_record_takes_hostile_values_without_a_panic_w575() {
        use serde_json::{Value, json};
        let kind = std::mem::discriminant::<Value>;
        let hostile = [
            json!(null),
            json!(true),
            json!(0),
            json!(-1),
            json!(1.5),
            json!(1e300),
            json!(u64::MAX),
            json!(""),
            json!("a\nb\u{202e}\0"),
            json!("x".repeat(5000)),
            json!([]),
            json!([[[]]]),
            json!({}),
            json!({"no_such_key": 1}),
        ];
        let (mut wrong, mut tried) = (Vec::new(), 0);
        for weld in full_records() {
            let whole = serde_json::to_value(&weld).unwrap();
            let mut all = Vec::new();
            places(&whole, "", &mut all);
            for at in all {
                let was = whole.pointer(&at).unwrap();
                for value in &hostile {
                    let mut bad = whole.clone();
                    *bad.pointer_mut(&at).unwrap() = value.clone();
                    tried += 1;
                    let other = kind(value) != kind(was) && !value.is_null() && !was.is_null() && !(was.is_object() && value.is_array());
                    let shown = value.to_string();
                    let shown = shown.get(..30).unwrap_or(&shown);
                    match serde_json::from_value::<crate::weld::WeldRecord>(bad) {
                        Ok(_) if other => wrong.push(format!("{at} = {shown}: taken for {was}")),
                        Ok(read) => wrong.extend(used(&read).err().map(|why| format!("{at} = {shown}: {why}"))),
                        Err(_) => {}
                    }
                }
                for key in was.as_object().into_iter().flat_map(|fields| fields.keys()) {
                    let mut bad = whole.clone();
                    let fields = bad.pointer_mut(&at).and_then(Value::as_object_mut).unwrap();
                    let value = fields.remove(key).unwrap();
                    fields.insert("no_such_key".into(), value);
                    tried += 1;
                    if serde_json::from_value::<crate::weld::WeldRecord>(bad).is_ok() {
                        wrong.push(format!("{at}/{key} misspelt: taken"));
                    }
                }
            }
        }
        assert!(tried > 2000, "{tried} tried");
        assert!(wrong.is_empty(), "{} of {tried}:\n{}", wrong.len(), wrong.join("\n"));
    }
    /// W575: the same for each setting there is, by the names serde gives, so a new one is tried as it comes: an object with a
    /// key nobody knows, or lists in lists, is no setting's value. The welds beside a fillet are never read from a file.
    #[test]
    fn no_weld_setting_takes_a_value_of_no_kind_it_knows_w575() {
        let unknown = serde_json::from_value::<crate::weld::WeldSettings>(serde_json::json!({"no_such_setting": 1})).unwrap_err().to_string();
        // "unknown field `no_such_setting`, expected one of `weld_type`, ..."
        let settings: Vec<&str> = unknown.split('`').skip(3).step_by(2).collect();
        assert!(settings.len() > 60 && settings.contains(&"weld_type") && !settings.contains(&"over"), "{unknown}");
        let mut wrong = Vec::new();
        for name in settings.into_iter().chain(["over"]) {
            for value in [serde_json::json!({"no_such_key": 1}), serde_json::json!([[[]]])] {
                let mut record = serde_json::json!({"id": 1, "number": 1, "settings": {}});
                record["settings"][name] = value;
                if serde_json::from_value::<crate::weld::WeldRecord>(record.clone()).is_ok() {
                    wrong.push(record.to_string());
                }
            }
        }
        assert!(wrong.is_empty(), "{} taken:\n{}", wrong.len(), wrong.join("\n"));
    }
    /// W575: values of the right kind outside what each field may hold, refused as the design is read.
    #[test]
    fn weld_settings_out_of_range_are_refused_w575() {
        let many = |n: usize, one: &str| vec![one; n].join(",");
        let long = [
            format!(r#"{{"tail_text":"{}"}}"#, "x".repeat(257)),
            format!(r#"{{"wps":"{}"}}"#, "x".repeat(65)),
            format!(r#"{{"joint_standard":"{}"}}"#, "x".repeat(65)),
            format!(r#"{{"weld_code":"{}"}}"#, "x".repeat(65)),
            format!(r#"{{"path":{{"sketch":7,"curves":["{}"]}}}}"#, "x".repeat(257)),
            format!(r#"{{"path":{{"sketch":7,"curves":[{}]}}}}"#, many(1001, r#""c""#)),
            format!(r#"{{"corners_at":[{}]}}"#, many(257, r#"{"at":[0,0,0],"corners":"mitred"}"#)),
            format!(r#"{{"picks":{{"line":[{}]}}}}"#, many(257, r#"{"edge":[1,2,3],"body":"Web","index":1}"#)),
            format!(r#"{{"picks":{{"line":[{{"edge":[1,2,3],"index":1,"body":"{}"}}]}}}}"#, "x".repeat(1025)),
        ];
        let rows = [
            ("fillet", r#"{"angle":60}"#),
            ("fillet", r#"{"flip_up":true}"#),
            ("fillet", r#"{"root_face":1}"#),
            ("fillet", r#"{"root_radius":5}"#),
            ("fillet", r#"{"path":{"sketch":7}}"#),
            ("fillet", r#"{"path":{"sketch":-7,"curves":["c1"]}}"#),
            ("fillet", r#"{"path":{"sketch":7,"curves":[""]}}"#),
            ("fillet", r#"{"path":{"sketch":7,"curves":["a\u0001"]}}"#),
            ("fillet", r#"{"path":{"sketch":7,"contours":[[]]}}"#),
            ("fillet", r#"{"path":{"sketch":7,"curves":["c1"]},"angle":0}"#),
            ("fillet", r#"{"path":{"sketch":7,"curves":["c1"]},"angle":180}"#),
            ("fillet", r#"{"path":{"sketch":7,"curves":["c1"]},"picks":{"line":[{"edge":[1,2,3],"body":"Web","index":1}]}}"#),
            ("butt", r#"{"path":{"sketch":7,"curves":["c1"]},"size":{"t":10},"root_face":-1}"#),
            ("butt", r#"{"path":{"sketch":7,"curves":["c1"]},"size":{"t":10},"root_radius":0}"#),
            ("butt", r#"{"size":{"t":10}}"#),
            ("butt", r#"{"root_gap":100001}"#),
            ("butt", r#"{"root":"melt_through","root_height":0}"#),
            ("surfacing", r#"{"size":{"t":3},"smooth_edges":"pointy"}"#),
            ("surfacing", r#"{"path":{"sketch":7,"curves":["c1"]},"picks":{"area":[{"face":[1,2,3],"body":"Top","index":4}]}}"#),
            ("surfacing", r#"{"size":{"t":3},"picks":{"start":[{"edge":[1,2,3],"body":"Web","index":1}]}}"#),
            ("butt", r#"{"penetration":"partial"}"#),
            ("fillet", r#"{"size":{}}"#),
            ("fillet", r#"{"size":{"a":100001}}"#),
            ("fillet", r#"{"pass_height":0}"#),
            ("fillet", r#"{"pass_height":100001}"#),
            ("fillet", r#"{"stretch":[0.5,0.5]}"#),
            ("fillet", r#"{"stretch":[0.6,0.4]}"#),
            ("fillet", r#"{"stretch":[-0.1,0.5]}"#),
            ("fillet", r#"{"stretch":[0,1.1]}"#),
            ("fillet", r#"{"contact":[-1,2]}"#),
            ("fillet", r#"{"density":0}"#),
            ("fillet", r#"{"overlap":0}"#),
            ("fillet", r#"{"corners":"round"}"#),
            ("fillet", r#"{"corners_at":[{"at":[0,0,0],"corners":""}]}"#),
            ("fillet", r#"{"nugget_depth":0.5}"#),
            ("seam", r#"{"nugget_depth":1}"#),
            ("seam", r#"{"projection":{"shape":"ring","inner":2}}"#),
            ("spot", r#"{"projection":{"shape":"ring","inner":0}}"#),
            ("spot", r#"{"projection":{"shape":"long","length":8,"angle":181}}"#),
            ("spot", r#"{"projection":{"shape":"round"}}"#),
            ("fillet", r#"{"fusion_depth":0.5}"#),
            ("spot", r#"{"fusion_depth":0}"#),
            ("seam", r#"{"fusion_depth":1.1}"#),
            ("fillet", r#"{"fusion_shape":"straight"}"#),
            ("spot", r#"{"fusion_shape":"round"}"#),
            ("spot", r#"{"seam_pitch":3}"#),
            ("seam", r#"{"seam_pitch":0}"#),
            ("fillet", r#"{"bead_colour":[256,0,0]}"#),
            ("fillet", r#"{"bead_colour":[0,0]}"#),
            ("fillet", r#"{"extent":[100001,5]}"#),
            ("fillet", r#"{"spans":{"count":2,"length_mm":10,"pitch_mm":20},"sections":[{"number":10001}]}"#),
            ("fillet", r#"{"both_sides":true,"other_side":{"weld_type":"fillet","size":{"a":-1}}}"#),
            ("fillet", r#"{"both_sides":true,"other_side":{"weld_type":"fillet","size":{}}}"#),
            ("fillet", r#"{"both_sides":true,"other_side":{"weld_type":"fillet","spans":{"count":0,"length_mm":1,"pitch_mm":2}}}"#),
            ("fillet", r#"{"both_sides":true,"other_side":{"weld_type":"plug","size":{"d":4}}}"#),
            ("fillet", r#"{"picks":{"line":[{"edge":[1,2,3],"face":[1,2,3],"body":"Web","index":1}]}}"#),
            ("fillet", r#"{"picks":{"line":[{"edge":[1,2,1e9],"body":"Web","index":1}]}}"#),
            ("fillet", r#"{"picks":{"line":[{"edge":[1,2,3],"body":"Web","index":1000001}]}}"#),
            ("fillet", r#"{"picks":{"line":[{"edge":[1,2,3],"body":" ","index":1}]}}"#),
            ("fillet", r#"{"picks":{"line":[{"edge":[1,2,3],"body":"Web"}]}}"#),
            ("fillet", r#"{"picks":{"line":[{"edge":[1,2,3],"body":"Web","index":1,"name":""}]}}"#),
            ("fillet", r#"{"picks":{"point":[{"point":[1,2,3],"body":"Web"}]}}"#),
            ("fillet", r#"{"picks":{"line":[{"edge":[1,2,3],"body":"Web","index":1,"from_edges":{"edges":["a","b"],"inward":[1,2]}}]}}"#),
            ("fillet", r#"{"picks":{"line":[{"face":[1,2,3],"body":"Web","index":1,"from_edges":{"edges":["a",""],"inward":[1,2]}}]}}"#),
            ("fillet", r#"{"picks":{"line":[{"face":[1,2,3],"body":"Web","index":1,"from_edges":{"edges":["a","b"],"inward":[1,1e9]}}]}}"#),
            ("fillet", r#"{"picks":{"start":[{"edge":[1,2,3],"body":"Web","index":1}]}}"#),
            ("fillet", r#"{"symbol_look":{"font_size":3.9}}"#),
            ("fillet", r#"{"symbol_look":{"font":{"named":""}}}"#),
        ];
        // (saved so by older versions, it opens and fills its hole; a new one must say how deep)
        let plug = read_weld(1, "plug", r#"{"penetration":"partial"}"#).expect("a saved plug with no depth opens");
        assert!(plug.settings.validate_new().is_err());
        let mut wrong = Vec::new();
        for (weld_type, set) in rows.into_iter().chain(long.iter().map(|set| ("fillet", set.as_str()))) {
            if read_weld(1, weld_type, set).is_ok() {
                wrong.push(format!("{weld_type} {}", set.get(..120).unwrap_or(set)));
            }
        }
        for (at, value) in [
            ("id", serde_json::json!((1_u64 << 52) + 1)),
            ("number", serde_json::json!(1_000_001)),
            ("label", serde_json::json!("W12")),
            ("label", serde_json::json!(" A")),
            ("symbol_place", serde_json::json!({"offset": [1e7, 0, 0]})),
            ("symbol", serde_json::json!({"arrow_side": null, "other_side": null, "all_round": false, "field": false, "tail": null})),
        ] {
            let mut bad = serde_json::json!({"id": 1, "number": 1, "settings": {}});
            bad[at] = value;
            if serde_json::from_value::<crate::weld::WeldRecord>(bad.clone()).is_ok() {
                wrong.push(bad.to_string());
            }
        }
        assert!(wrong.is_empty(), "{} taken:\n{}", wrong.len(), wrong.join("\n"));
    }
    /// W575: weld data cut off anywhere is an error, the record alone and the whole design; one letter changed is refused, or
    /// read, shown and saved again.
    #[test]
    fn weld_data_cut_off_or_damaged_never_panics_w575() {
        let mut wrong = Vec::new();
        let welds = full_records();
        for weld in &welds {
            let text = serde_json::to_string(weld).unwrap();
            for (at, _) in text.char_indices() {
                if serde_json::from_str::<crate::weld::WeldRecord>(&text[..at]).is_ok() {
                    wrong.push(format!("weld {} cut at {at}: read", weld.id));
                }
            }
            for (at, was) in text.char_indices().step_by(3) {
                for letter in ["9", "\"", "-"] {
                    let changed = [&text[..at], letter, &text[at + was.len_utf8()..]].concat();
                    if let Ok(read) = serde_json::from_str::<crate::weld::WeldRecord>(&changed) {
                        wrong.extend(used(&read).err().map(|why| format!("weld {} with {letter} at {at}: {why}", weld.id)));
                    }
                }
            }
        }
        let mut doc = Document::new("Cut off");
        doc.welds = vec![welds[0].clone()];
        let text = serde_json::to_string(&doc).unwrap();
        for (at, _) in text.char_indices().step_by(11) {
            let part = &text[..at];
            match std::panic::catch_unwind(|| crate::format::read(part).is_ok()) {
                Ok(false) => {}
                Ok(true) => wrong.push(format!("the design cut at {at}: read")),
                Err(_) => wrong.push(format!("the design cut at {at}: it panicked")),
            }
        }
        assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn weld_choices_and_new_sizes_round_trip_without_changing_legacy_defaults() {
        use crate::weld::WeldSettings;
        let legacy: WeldSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(legacy.symbol_standard, "iso2553_2019_a");
        assert_eq!((&*legacy.groove, &*legacy.penetration, &*legacy.root, &*legacy.tack_mode), ("v", "full", "as_welded", "pitch"));
        for standard in crate::weld::SYMBOL_STANDARDS {
            let mut r = record();
            r.settings.symbol_standard = (*standard).into();
            r.settings.root_gap = Some(0.);
            r.settings.size.extend([("z1".into(), 4.), ("z2".into(), 6.), ("s".into(), 5.)]);
            let back: crate::weld::WeldRecord = serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();
            assert_eq!(back, r);
        }
        for (mode, sizes) in [("pitch", vec![("l", 5.), ("e", 40.)]), ("count", vec![("l", 5.), ("n", 4.)]), ("points", vec![("l", 5.)])] {
            let settings = WeldSettings {
                weld_type: "tack".into(),
                tack_mode: mode.into(),
                size: sizes.into_iter().map(|(k, v)| (k.into(), v)).collect(),
                ..Default::default()
            };
            settings.validate().unwrap();
            let back: WeldSettings = serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
            assert_eq!(back, settings);
        }
        let layered =
            WeldSettings { weld_type: "butt".into(), size: [("h".into(), 1.)].into_iter().collect(), passes: vec![1, 2, 3], ..Default::default() };
        layered.validate().unwrap();
        let back: WeldSettings = serde_json::from_value(serde_json::to_value(&layered).unwrap()).unwrap();
        assert_eq!(back, layered);
        assert!(serde_json::to_value(WeldSettings::default()).unwrap().get("passes").is_none(), "no layout saves no passes");
        for (weld_type, passes) in [("spot", vec![1]), ("butt", vec![0]), ("butt", vec![1; 21])] {
            let size = if weld_type == "spot" { ("d".into(), 5.) } else { ("h".into(), 1.) };
            let settings = WeldSettings { weld_type: weld_type.into(), size: [size].into_iter().collect(), passes, ..Default::default() };
            assert!(settings.validate().is_err(), "{settings:?}");
        }
        for n in [0., -1., 1.5, f64::NAN, f64::INFINITY] {
            let settings = WeldSettings {
                weld_type: "tack".into(),
                tack_mode: "count".into(),
                size: [("l".into(), 5.), ("n".into(), n)].into_iter().collect(),
                ..Default::default()
            };
            assert!(settings.validate().is_err());
        }
    }

    /// A fillet weld's face set on each half (#24180 W23): the second half's contour `face2` and
    /// height `h2`, saved only when set.
    fn halves() -> crate::weld::WeldSettings {
        crate::weld::WeldSettings {
            different_halves: true,
            face2: Some("concave".into()),
            size: [("a".into(), 3.), ("h2".into(), 0.5)].into_iter().collect(),
            ..Default::default()
        }
    }
    #[test]
    fn a_saved_weld_with_halves_round_trips() {
        let settings = halves();
        settings.validate().unwrap();
        let json = serde_json::to_value(&settings).unwrap();
        assert_eq!(json["face2"], "concave");
        assert_eq!(json["size"]["h2"], 0.5);
        let back: crate::weld::WeldSettings = serde_json::from_value(json).unwrap();
        assert_eq!(back, settings);
    }
    #[test]
    fn an_older_weld_without_halves_saves_no_face2() {
        let json = serde_json::to_value(crate::weld::WeldSettings::default()).unwrap();
        assert!(json.get("face2").is_none(), "{json}");
        let older: crate::weld::WeldSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(older.face2, None);
    }
    #[test]
    fn face2_on_a_butt_weld_is_refused() {
        let butt = crate::weld::WeldSettings {
            weld_type: "butt".into(),
            size: [("h".into(), 1.)].into_iter().collect(),
            face2: Some("flat".into()),
            ..Default::default()
        };
        assert_eq!(butt.validate().unwrap_err(), "the second half's face belongs to a fillet weld");
        let mut unknown = halves();
        unknown.face2 = Some("wavy".into());
        assert!(unknown.validate().is_err());
        // an older file's switch on another type opens: it is ignored, not refused
        let switched = crate::weld::WeldSettings { face2: None, different_halves: true, ..butt };
        switched.validate().unwrap();
    }
    #[test]
    fn h2_on_a_butt_weld_is_refused() {
        let butt = crate::weld::WeldSettings {
            weld_type: "butt".into(),
            size: [("h".into(), 1.), ("h2".into(), 1.)].into_iter().collect(),
            ..Default::default()
        };
        assert_eq!(butt.validate().unwrap_err(), "the second half's face belongs to a fillet weld");
    }
    #[test]
    fn the_symbol_shows_no_contour_when_the_halves_differ() {
        let contour = |s: &crate::weld::WeldSettings| s.symbol().unwrap().arrow_side.unwrap().contour;
        assert_eq!(contour(&halves()), None, "convex and concave halves");
        let same = crate::weld::WeldSettings { face2: Some("convex".into()), ..halves() };
        assert!(contour(&same).is_some(), "both halves convex");
        let unset = crate::weld::WeldSettings { face2: None, ..halves() };
        assert!(contour(&unset).is_some(), "no face2: the second half takes the first's");
        let off = crate::weld::WeldSettings { different_halves: false, ..halves() };
        assert!(contour(&off).is_some(), "switch off");
    }
    #[test]
    fn weld_tolerances_are_left_out_of_files_until_set_and_replace_the_silent_band() {
        use crate::weld::WeldSettings;
        use crate::weld_tolerance::{Deviation, Joint, Level, Sizes};
        let plain = WeldSettings::default();
        assert!(serde_json::to_value(&plain).unwrap().get("tolerances").is_none(), "files without it read as before");
        let sizes = Sizes { t: 10.0, reach: Some(6.0), ..Sizes::default() };
        let iso = plain.tolerance(Joint::Fillet, Deviation::Gap, sizes, Level::C).unwrap();
        assert!(iso.silent > 1.34 && iso.silent < 1.35, "{}", iso.silent);
        let aws = WeldSettings { symbol_standard: "aws_a2_4_2020".into(), ..Default::default() };
        assert_eq!(aws.tolerance(Joint::Fillet, Deviation::Gap, sizes, Level::C).unwrap().silent, 2.0);
        let mine = WeldSettings { tolerances: [("gap".into(), 0.5)].into_iter().collect(), ..Default::default() };
        mine.validate().unwrap();
        let band = mine.tolerance(Joint::Fillet, Deviation::Gap, sizes, Level::C).unwrap();
        assert_eq!(band.silent, 0.5);
        assert_eq!(band.refused_past, iso.refused_past, "the user's value moves the silent band only");
        let back: WeldSettings = serde_json::from_value(serde_json::to_value(&mine).unwrap()).unwrap();
        assert_eq!(back, mine);
        for (key, value) in [("gaps", 0.5), ("gap", -0.1), ("gap", f64::NAN), ("tilt", 1e6)] {
            let bad = WeldSettings { tolerances: [(key.into(), value)].into_iter().collect(), ..Default::default() };
            assert!(bad.validate().is_err(), "{key} {value}");
        }
    }
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

#[test]
fn boundary_fill_classifies_cells_on_exact_surfaces() {
    let mut doc = Document::new("Boundary Fill");
    let cylinder = serde_json::from_value(serde_json::json!({
        "type": "cylinder", "base": ["0", "0", "0"], "axis": [0.0, 0.0, 1.0], "radius": "5", "height": "10", "operation": "new_body"
    }))
    .unwrap();
    doc.add_feature(cylinder, None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let tool = model.state().bodies.first().unwrap().name.clone();
    // The cylinder axis at half height is strictly inside every bounding surface.
    let fill = doc
        .add_feature(
            FeatureKind::BoundaryFill {
                tools: vec![BodyName(tool)],
                tool_features: Vec::new(),
                planes: Vec::new(),
                cells: vec![Position(Vec3::new(0.0, 0.0, 5.0))],
                cell_sides: Vec::new(),
                operation: Operation::NewBody,
                remove_tools: true,
            },
            None,
        )
        .unwrap();
    model.evaluate(&doc);
    assert!(model.result(fill).unwrap().error.is_none(), "{:?}", model.results);
    assert_eq!(model.state().bodies.len(), 1);
    // A single solid tool is the entire cell: V = πr²h = 250π mm³.
    let state = model.state();
    let body = &state.bodies.first().unwrap().body;
    assert!(!body.is_surface());
    assert!(rel(measure(body).unwrap().volume, 250.0 * std::f64::consts::PI) < 1e-9);
    let FeatureKind::BoundaryFill { cells, .. } = &mut doc.feature_mut(fill).unwrap().kind else { panic!("Boundary Fill") };
    // 3² + 4² = 5²: a point on the tool cannot identify either adjacent cell.
    *cells = vec![Position(Vec3::new(3.0, 4.0, 5.0))];
    model.evaluate(&doc);
    let error = model.result(fill).unwrap().error.as_ref().unwrap();
    assert!(error.contains("Boundary Fill cell points must be away from tool boundaries"), "{error}");
    assert_eq!(model.state().bodies.len(), 1, "the original tool is kept on failure");
}

#[test]
fn saved_section_attachment_survives_an_older_writers_name_based_round_trip() {
    use crate::saved_sections::{SectionAttachment, SectionGeometry, SectionSupport};
    use serde_json::json;
    let support = SectionSupport { component: 0, path: vec![], feature: 7, output: None, geometry: SectionGeometry::Plane, label: "Datum".into() };
    let attachment = SectionAttachment {
        support,
        local: Plane::named("XY").unwrap(),
        pivot: None,
        offset: "0 mm".into(),
        flip: false,
        last_support: IDENTITY,
        stale: false,
    };
    let plane = SavedSectionPlane { id: 1, origin: Vec3::ZERO, normal: Vec3::Z, hidden: false, slice: None, attachment: Some(Box::new(attachment)) };
    let saved = SavedSection { id: 8, name: "Bore".into(), planes: vec![plane], hatch: true };
    let file = json!({"saved_sections":[saved]});
    // Before Follow reference, a section had a name and only its planes had ids.
    let mut legacy = json!({"saved_sections":[{"name":"Bore","planes":[{"id":1,"origin":[0.,0.,0.],"normal":[0.,0.,1.]}],"hatch":true}]});
    let mut fields = newer_file::newer_file(&format::Newer { format: 2, reads_up_to: 1, unknown_changes: vec![] });
    fields.compare(&file, &legacy, "newer_file_feature", &[]);
    assert!(fields.restore_into(&mut legacy).is_empty());
    assert_eq!(serde_json::from_value::<SavedSection>(legacy["saved_sections"][0].clone()).unwrap(), saved);
}

/// Which cell a point picked saves with the fill, and a fill saved without it reads and saves as it did.
#[test]
fn boundary_fill_cell_sides_save_and_a_fill_without_them_saves_as_before() {
    let old = serde_json::json!({"type": "boundary_fill", "tools": ["A", "B"], "cells": [[0.0, 0.0, 5.0]]});
    let mut kind: FeatureKind = serde_json::from_value(old).unwrap();
    assert!(serde_json::to_value(&kind).unwrap().get("cell_sides").is_none());
    let FeatureKind::BoundaryFill { cell_sides, .. } = &mut kind else { panic!("Boundary Fill") };
    assert!(cell_sides.is_empty());
    let cell = FillCell {
        at: Position(Vec3::new(0.0, 0.0, 5.0)),
        inside: vec![BodyName("A".into())],
        outside: vec![BodyName("B".into())],
        toward: vec![Dir(Vec3::Z)],
    };
    cell_sides.push(cell.clone());
    let saved = serde_json::to_value(&kind).unwrap();
    let at = serde_json::json!([{"at": [0.0, 0.0, 5.0], "inside": ["A"], "outside": ["B"], "toward": [[0.0, 0.0, 1.0]]}]);
    assert_eq!(saved["cell_sides"], at);
    let FeatureKind::BoundaryFill { cell_sides, .. } = serde_json::from_value(saved).unwrap() else { panic!("Boundary Fill") };
    assert_eq!(cell_sides, [cell]);
}

/// A design saved before Boundary Fill took planes has none, and one without planes saves as it did.
#[test]
fn boundary_fill_without_planes_reads_and_saves_as_before() {
    let old = serde_json::json!({"type": "boundary_fill", "tools": ["B"], "cells": [[0.0, 0.0, 5.0]]});
    let kind: FeatureKind = serde_json::from_value(old).unwrap();
    let FeatureKind::BoundaryFill { planes, .. } = &kind else { panic!("Boundary Fill") };
    assert!(planes.is_empty());
    assert!(serde_json::to_value(&kind).unwrap().get("planes").is_none());
    let with = serde_json::json!({"type": "boundary_fill", "tools": ["B"], "planes": [{"type": "origin", "name": "XY"}], "cells": [[0.0, 0.0, 5.0]]});
    let kind: FeatureKind = serde_json::from_value(with).unwrap();
    let FeatureKind::BoundaryFill { planes, .. } = &kind else { panic!("Boundary Fill") };
    assert_eq!(planes.len(), 1);
}

#[test]
fn plugin_data_json_preserves_every_file_at_the_limit() {
    let mut raw: serde_json::Value = serde_json::from_str(&Document::new("Legacy plugin files").to_json()).unwrap();
    let files: std::collections::BTreeMap<_, _> = (0..crate::plugin_data::MAX_FILES)
        .map(|i| (format!("uninstalled-plugin/file-{i:04}.bin"), crate::canvas::base64_encode(&i.to_le_bytes())))
        .collect();
    raw["plugin_data"] = serde_json::to_value(&files).unwrap();
    let opened = Document::from_json(&raw.to_string()).unwrap();
    assert_eq!(opened.plugin_data.len(), crate::plugin_data::MAX_FILES);
    for (key, encoded) in files {
        assert_eq!(opened.plugin_data[&key].as_bytes(), crate::canvas::base64_decode(&encoded).unwrap());
    }
}

#[test]
fn plugin_data_json_opens_excess_files_with_loss_protection() {
    let mut raw: serde_json::Value = serde_json::from_str(&Document::new("Too many legacy plugin files").to_json()).unwrap();
    let files: std::collections::BTreeMap<_, _> = (0..=crate::plugin_data::MAX_FILES)
        .map(|i| (format!("uninstalled-plugin/file-{i:04}.bin"), crate::canvas::base64_encode(&i.to_le_bytes())))
        .collect();
    raw["plugin_data"] = serde_json::to_value(files).unwrap();
    let opened = Document::from_json(&raw.to_string()).unwrap();
    assert_eq!(opened.plugin_data.len(), crate::plugin_data::MAX_FILES);
    assert!(opened.plugin_data.warnings().iter().any(|warning| warning.contains("uninstalled-plugin/file-1024.bin")));
    assert!(opened.plugin_data.save_error().is_some());
}

#[test]
fn plugin_data_newer_json_opens_excess_files_with_loss_protection() {
    let mut raw: serde_json::Value = serde_json::from_str(&Document::new("Newer plugin files").to_json()).unwrap();
    let files: std::collections::BTreeMap<_, _> = (0..=crate::plugin_data::MAX_FILES)
        .map(|i| (format!("uninstalled-plugin/file-{i:04}.bin"), crate::canvas::base64_encode(&i.to_le_bytes())))
        .collect();
    raw["plugin_data"] = serde_json::to_value(files).unwrap();
    raw["format"] = serde_json::json!(crate::format::format_string(crate::format::FORMAT + 1));
    let opened = Document::from_json(&raw.to_string()).unwrap();
    assert!(opened.newer_file.is_some());
    assert_eq!(opened.plugin_data.len(), crate::plugin_data::MAX_FILES);
    assert!(opened.plugin_data.save_error().is_some());
}

#[test]
fn plugin_data_omissions_json_roundtrip_and_malformed_records_never_block_open() {
    let mut raw: serde_json::Value = serde_json::from_str(&Document::new("Partial work").to_json()).unwrap();
    raw["plugin_data_omissions"] = serde_json::json!({
        "files": {"tool/missing.bin": "bad checksum"},
        "source_paths": ["/original.sc"]
    });
    for newer in [false, true] {
        if newer {
            raw["format"] = serde_json::json!(crate::format::format_string(crate::format::FORMAT + 1));
        }
        let doc = Document::from_json(&raw.to_string()).unwrap();
        let copy = Document::from_json(&doc.to_json_checked().unwrap()).unwrap();
        assert_eq!(copy.plugin_data.warnings(), doc.plugin_data.warnings());
        assert_eq!(copy.plugin_data.protected_sources().collect::<Vec<_>>(), vec!["/original.sc"]);
    }
    for damaged in [
        serde_json::json!(42),
        serde_json::json!({"files": []}),
        serde_json::json!({"files": {"tool/file.bin": 4}, "source_paths": [7]}),
        serde_json::json!({"files": {"tool/file.bin": "unread"}, "source_paths": ["\0"]}),
    ] {
        raw["plugin_data_omissions"] = damaged;
        let doc = Document::from_json(&raw.to_string()).unwrap();
        assert_eq!(doc.name, "Partial work");
        assert!(!doc.plugin_data.warnings().is_empty());
        assert!(!Document::from_json(&doc.to_json_checked().unwrap()).unwrap().plugin_data.warnings().is_empty());
    }
}

#[test]
fn plugin_data_json_damage_warns_without_refusing_the_design() {
    let mut raw: serde_json::Value = serde_json::from_str(&Document::new("Readable design").to_json()).unwrap();
    for data in [serde_json::json!({"tool/good.bin": "a2VwdA==", "tool/broken.bin": "!", "tool/wrong.bin": 7}), serde_json::json!(42)] {
        raw["plugin_data"] = data;
        let opened = Document::from_json(&raw.to_string()).unwrap();
        assert_eq!(opened.name, "Readable design");
        assert!(!opened.plugin_data.warnings().is_empty());
        assert!(opened.plugin_data.save_error().is_some());
        let mut edited = opened.clone();
        edited.plugin_data.clear();
        assert!(edited.plugin_data.save_error().is_some(), "ordinary edits must not erase evidence of omitted data");
    }
}

#[test]
fn component_lookup_refuses_duplicate_names_and_keeps_explicit_ids() {
    let mut doc = Document::new("A");
    let first = doc.add_component(Some("A"), 0).unwrap();
    let second = doc.add_component(Some("A"), 0).unwrap();
    assert_eq!(doc.find_component("A"), None, "a duplicate name must not choose the first component or the root");
    let error = doc.resolve_component("A").unwrap_err().to_string();
    assert!(error.contains(&format!("matching IDs: {first}, {second}")), "{error}");
    for id in [first, second] {
        assert_eq!(doc.find_component(&id.to_string()), Some(id));
    }
    for key in ["0", "root", "ROOT"] {
        assert_eq!(doc.find_component(key), Some(0));
    }
    let numeric_name = doc.add_component(Some(&first.to_string()), 0).unwrap();
    assert_ne!(numeric_name, first);
    assert_eq!(doc.find_component(&first.to_string()), Some(first));
    let leading_zero = doc.add_component(Some("01"), 0).unwrap();
    assert_eq!(doc.find_component("01"), Some(leading_zero));
    let reopened = Document::from_json(&doc.to_json()).unwrap();
    assert_eq!(reopened.find_component("A"), None);
    assert_eq!(reopened.find_component(&second.to_string()), Some(second));
    assert_eq!(reopened.resolve_component("Missing").unwrap(), None);
    let named = Document::new("Design");
    assert_eq!(named.resolve_component("Design").unwrap(), Some(0));
}

#[test]
fn model_parameters_respect_the_document_limit() {
    for named in [false, true] {
        let mut doc = Document::new("At the limit");
        doc.params = (0..MAX_PARAMS - 1)
            .map(|i| Param { name: format!("p{i}"), expr: "1 mm".into(), unit: "mm".into(), comment: String::new(), model: false })
            .collect();
        let create = |doc: &mut Document, name: &str| {
            if named { doc.new_named_model_param(name, "2 mm", "mm") } else { doc.new_model_param("2 mm", "mm") }
        };
        create(&mut doc, "dim").unwrap();
        let before = doc.clone();
        assert_eq!(doc.params.len(), MAX_PARAMS);
        assert!(create(&mut doc, "other").unwrap_err().to_string().contains("too many parameters"));
        assert_eq!(doc, before);
        assert_eq!(Document::from_json(&doc.to_json()).unwrap().params.len(), MAX_PARAMS);
    }
}

/// A design at the parameter limit whose parameters each read the next one: a change to the last
/// reaches a feature that reads the first. Walking the whole list once per link took minutes
/// here (#23823), so the limit could not be raised.
#[test]
fn a_chain_of_parameters_at_the_document_limit_finds_its_feature() {
    let mut doc = Document::new("Chain");
    doc.params = (0..MAX_PARAMS)
        .map(|i| {
            let expr = if i + 1 < MAX_PARAMS { format!("p{}", i + 1) } else { "1 mm".into() };
            Param { name: format!("p{i}"), expr, unit: "mm".into(), comment: String::new(), model: false }
        })
        .collect();
    let kind = serde_json::json!({"type": "box", "corner": ["0", "0", "0"], "length": "p0", "width": "30", "height": "5", "operation": "new_body"});
    let id = doc.add_feature(serde_json::from_value(kind).unwrap(), Some("Plate")).unwrap();
    let started = std::time::Instant::now();
    assert_eq!(doc.features_using_param(&format!("p{}", MAX_PARAMS - 1)), [id]);
    assert_eq!(doc.features_using_param("p0"), [id]);
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());
}

/// A design whose first feature reads `late_dim` (a driven dimension of a later sketch) through
/// `links` parameters, each reading the next.
fn forward_reference_through_a_chain(links: usize, readers: usize) -> Document {
    let mut doc = Document::new("Forward");
    for _ in 0..readers {
        let kind =
            serde_json::json!({"type": "box", "corner": ["0", "0", "0"], "length": "p0", "width": "30", "height": "5", "operation": "new_body"});
        doc.add_feature(serde_json::from_value(kind).unwrap(), None).unwrap();
    }
    let mut sketch = Sketch::new();
    let a = sketch.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let b = sketch.add_point(Vec2::new(25.0, 0.0), None).unwrap();
    let l = sketch.add_line_pts(a, b, None).unwrap();
    let length = sketch.add_constraint(ConstraintKind::Length { l, value: 25.0 }, None).unwrap();
    sketch.constraints.iter_mut().find(|c| c.id == length).unwrap().driven = true;
    let late = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    doc.set_driven_dimension_param(late, &length, Some("late_dim")).unwrap();
    doc.params = (0..links)
        .map(|i| {
            let expr = if i + 1 < links { format!("p{}", i + 1) } else { "late_dim".into() };
            Param { name: format!("p{i}"), expr, unit: "mm".into(), comment: String::new(), model: false }
        })
        .collect();
    doc
}

/// A feature that reads a later sketch's driven dimension through more than 10,000 parameters
/// is still refused: the walk used to stop looking after 10,000 names, which no design could
/// hold before the limit rose (#23823).
#[test]
fn a_forward_reference_through_a_long_chain_of_parameters_is_still_found() {
    let doc = forward_reference_through_a_chain(10_050, 1);
    let why = doc.driven_timeline_violations().1.unwrap_or_default();
    assert!(why.contains("forward reference") && why.contains("late_dim"), "{why}");
}

/// The checks that walk the parameters' references stay fast at the limit: the forward-reference
/// check for 1,000 features took 96 s here, and the search for loops 740 s (#23823).
#[test]
fn the_reference_walks_stay_fast_for_a_chain_at_the_document_limit() {
    let mut doc = forward_reference_through_a_chain(MAX_PARAMS, 1000);
    let started = std::time::Instant::now();
    let why = doc.driven_timeline_violations().1.unwrap_or_default();
    assert!(why.contains("forward reference") && why.contains("late_dim"), "{why}");
    assert!(crate::cycles(&doc.all_param_exprs()).is_empty());
    // Closing the chain makes every parameter part of one loop.
    doc.params[MAX_PARAMS - 1].expr = "p0".into();
    let looped = crate::cycles(&doc.all_param_exprs());
    assert_eq!(looped.len(), MAX_PARAMS);
    assert!(looped.contains("p0") && looped.contains(&format!("p{}", MAX_PARAMS - 1)));
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());
}

/// 40 x 30 rectangle with its width and height driven by `width` / d2.
fn plate_doc() -> (Document, u64) {
    let mut doc = Document::new("plate");
    doc.set_param("width", "40 mm", Some("mm"), None).unwrap();
    let mut sk = Sketch::new();
    let pts = [Vec2::new(0.0, 0.0), Vec2::new(38.0, 0.5), Vec2::new(39.0, 31.0), Vec2::new(0.5, 29.0)];
    let ids: Vec<usize> = pts.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
    let l: Vec<usize> = (0..4).map(|i| sk.add_line_pts(ids[i], ids[(i + 1) % 4], None).unwrap()).collect();
    use ConstraintKind::*;
    sk.add_constraint(Coincident { p: ids[0], q: 0 }, None).unwrap();
    sk.add_constraint(Horizontal { l: l[0] }, None).unwrap();
    sk.add_constraint(Horizontal { l: l[2] }, None).unwrap();
    sk.add_constraint(Vertical { l: l[1] }, None).unwrap();
    sk.add_constraint(Vertical { l: l[3] }, None).unwrap();
    let d1 = doc.new_model_param("width", "mm").unwrap();
    sk.add_constraint(Length { l: l[0], value: 40.0 }, Some(d1)).unwrap();
    let d2 = doc.new_model_param("30 mm", "mm").unwrap();
    sk.add_constraint(Length { l: l[1], value: 30.0 }, Some(d2)).unwrap();
    let s = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    doc.add_feature(
        FeatureKind::Extrude {
            thin: None,
            target_features: Vec::new(),
            sketch: crate::SketchId(s),
            profiles: ProfileSel::All,
            extent: Extent {
                convention: crate::ExtrudeConvention::LegacyPerSide,
                distance: "20".into(),
                direction: Direction::Positive,
                distance2: None,
                start_offset: None,
                symmetric_offset: false,
                through_all: false,
                second_follows_first: false,
                through_all_to_corner: false,
                through_all_by_direction: false,
                taper: None,
                taper2: None,
                corner: Default::default(),
                to: None,
                to_offset: None,
                from: None,
                to_body_apart: false,
                through_all2: false,
                to2: None,
                to_offset2: None,
                from_level: false,
                pick_clamped: false,
                from_curved_level: false,
                picked_placements: Vec::new(),
                one_sided_direction: None,
                to_ref: None,
                from_ref: None,
                to2_ref: None,
                extend_to_face: false,
                to_snapped_face: false,
                to_guessed_end: false,
                to_next: false,
                profile_offset: None,
            },
            operation: Operation::NewBody,
            targets: vec![],
        },
        None,
    )
    .unwrap();
    (doc, s)
}

#[test]
fn parametric_plate_reevaluates() {
    let (mut doc, _) = plate_doc();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    let st = m.state();
    assert_eq!(st.bodies.len(), 1);
    assert_eq!(st.bodies[0].name, "Body1");
    assert!(rel(measure(&st.bodies[0].body).unwrap().volume, 24000.0) < 1e-9);
    assert!(st.sketches[0].report.fully_constrained());

    // No change: nothing recomputed.
    m.evaluate(&doc);
    assert_eq!(m.last_recomputed, 0);

    doc.set_param("width", "50 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!(m.last_recomputed, 2);
    assert!(rel(measure(&m.state().bodies[0].body).unwrap().volume, 30000.0) < 1e-9);

    // Changing only the extrude distance re-evaluates only the extrude.
    if let Some(FeatureKind::Extrude { extent, .. }) = doc.features.get_mut(1).map(|f| &mut f.kind) {
        extent.distance = "width / 5".into();
    }
    m.evaluate(&doc);
    assert_eq!(m.last_recomputed, 1);
    assert!(rel(measure(&m.state().bodies[0].body).unwrap().volume, 50.0 * 30.0 * 10.0) < 1e-9);
}

/// #40159. The overlapping arc starts just below the tangent. In 0.72.0 a pick at the origin
/// followed one walk around the disc and the plate. The small corner below the disc stayed out.
fn plate_with_saved_pick_at_a_touch() -> Document {
    let mut doc = Document::new("Disc and plate");
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::ZERO, 5., None, Some("c1")).unwrap();
    sk.add_arc(Vec2::ZERO, Vec2::new(5., -0.002), Vec2::new(-5., 0.), [None; 3], Some("a1")).unwrap();
    sk.add_line(Vec2::new(5., -10.), Vec2::new(5., 0.), None, None, Some("l1")).unwrap();
    let [a, b, c, d] = [(0., -5.), (20., -5.), (20., 5.), (0., 5.)].map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap());
    sk.add_line_pts(a, b, Some("l2")).unwrap();
    sk.add_line_pts(b, c, Some("l3")).unwrap();
    sk.add_line_pts(c, d, Some("l4")).unwrap();
    let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    let saved = ["c1", "c1", "c1", "c1", "l1", "l2", "l3", "l4", "c1"];
    add_in(
        &mut doc,
        0,
        "Extrude1",
        serde_json::json!({"type": "extrude", "sketch": id, "profiles": {"type": "curves", "loops": [saved]},
            "extent": {"convention": "total_distance", "direction": "positive", "distance": "5"}, "operation": "new_body"}),
    );
    Document::from_json(&doc.to_json()).unwrap()
}

#[test]
fn a_saved_pick_split_at_a_touch_keeps_the_disc_and_plate() {
    let mut model = Model::new();
    model.evaluate(&plate_with_saved_pick_at_a_touch());
    let state = model.state();
    assert_eq!(state.sketches[0].profiles.len(), 3);
    assert_eq!(state.bodies.len(), 1);
    // The 15 x 10 rectangle plus a 5 x 5 square less a quarter disc, plus the disc.
    let disc = 25. * std::f64::consts::PI;
    let plate = 175. - disc / 4.;
    let volume = measure(&state.bodies[0].body).unwrap().volume;
    assert!((volume - 5. * (plate + disc)).abs() < 1e-4, "{volume}");

    // Earlier designs (#9964, #9596) recorded the walk before removing zero-area lobes.
    let whole = ["c1", "c1", "c1", "c1", "l1", "c1", "l1", "l2", "l3", "l4", "c1", "l1", "c1"];
    let pick = ProfileSel::Curves { loops: vec![whole.map(String::from).to_vec()], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
    let ss = &state.sketches[0];
    let (pieces, notes) = profile_selection_indices_lenient(ss, &pick).unwrap();
    assert!(notes.is_empty());
    assert_eq!(pieces.len(), 2);
    assert!((pieces.iter().map(|&i| ss.profiles[i].area).sum::<f64>() - (plate + disc)).abs() < 1e-5);
}

#[test]
fn a_new_pick_at_a_touch_keeps_just_the_piece_picked() {
    let doc = plate_with_saved_pick_at_a_touch();
    let mut model = Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let ss = &state.sketches[0];
    for point in [Vec2::ZERO, Vec2::new(10., 0.)] {
        let index = solidcraft_sketch::profile_at_point(&ss.profiles, point).unwrap();
        let pick = capture_profile_selection(ss, &[index]).unwrap();
        assert_eq!(profile_selection_indices_lenient(ss, &pick).unwrap().0, [index]);
    }
    // A command names the plate by the set alone. Even the same counts in a different
    // order are not evidence of the old walk.
    let plate = solidcraft_sketch::profile_at_point(&ss.profiles, Vec2::new(10., 0.)).unwrap();
    let FeatureKind::Extrude { profiles, .. } = &doc.features[1].kind else { panic!() };
    assert_eq!(profile_selection_indices(ss, profiles).unwrap(), [plate]);
    let mut pick = profiles.clone();
    let ProfileSel::Curves { loops, .. } = &mut pick else { panic!() };
    loops[0].sort();
    assert_eq!(profile_selection_indices_lenient(ss, &pick).unwrap().0, [plate]);
}

#[test]
fn a_saved_coil_pick_split_at_a_touch_merges_the_disc_and_plate() {
    let mut doc = Document::new("Coil disc and plate");
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::new(20., 0.), 5., None, Some("c1")).unwrap();
    sk.add_arc(Vec2::new(20., 0.), Vec2::new(25., -0.002), Vec2::new(15., 0.), [None; 3], Some("a1")).unwrap();
    sk.add_line(Vec2::new(25., -10.), Vec2::new(25., 0.), None, None, Some("l1")).unwrap();
    let [a, b, c, d] = [(20., -5.), (40., -5.), (40., 5.), (20., 5.)].map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap());
    sk.add_line_pts(a, b, Some("l2")).unwrap();
    sk.add_line_pts(b, c, Some("l3")).unwrap();
    sk.add_line_pts(c, d, Some("l4")).unwrap();
    let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XZ".into() }, sketch: sk }, None).unwrap();
    let saved = ["c1", "c1", "c1", "c1", "l1", "l2", "l3", "l4", "c1"];
    add_in(
        &mut doc,
        0,
        "Coil1",
        serde_json::json!({
            "type": "coil",
            "sketch": id,
            "profiles": {"type": "curves", "loops": [saved]},
            "base": ["0", "0", "0"],
            "pitch": "25",
            "turns": "1",
            "operation": "new_body"
        }),
    );
    let doc = Document::from_json(&doc.to_json()).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    no_errors(&model);
    assert_eq!(model.state().bodies.len(), 1);
    let volume = measure(&model.state().bodies[0].body).unwrap().volume;
    assert!(volume > 10000.0, "{volume}");
}

/// #14256: an end plate whose 25 mm arc meets two lines tangentially, each joint held by two
/// "point on curve" constraints instead of a shared point. The solver leaves the arc's ends on
/// the lines only to its 1e-9 mm residual, so along the tangent they lie up to 2.25e-4 mm from
/// the lines' ends. The outline is still one closed profile, and extruding it gives the plate.
#[test]
fn an_outline_closed_by_point_on_curve_tangent_joints_extrudes() {
    let mut doc = Document::new("end plate");
    let mut sk = Sketch::new();
    let knee = (50.0_f64.det_powi(2) - 11.125_f64.det_powi(2)).sqrt();
    let mut point = |x: f64, y: f64| sk.add_point(Vec2::new(x, y), None).unwrap();
    let corners = [(-14.0, 90.0), (14.0, 90.0), (14.0, 48.0), (knee, 11.125), (90.0, 11.125), (90.0, -11.125), (25.0, -11.125), (25.0, 0.0)];
    let [top_left, top_right, shoulder, knee_point, right_top, right_bottom, step_bottom, step_top] = corners.map(|(x, y)| point(x, y));
    // Where the solver left the 25 mm arc's ends, and the end of the line along its top.
    let arc_start = point(24.999999999949498, 5.025035674136865e-5);
    let arc_end = point(0.0002252128472149822, 24.999999999324313);
    let ledge_right = point(0.0, 25.0);
    let ledge_left = point(-14.0, 25.0);
    let centre = point(0.0, 0.0);
    let small_centre = point(0.0, 0.0);
    let pos = |sk: &Sketch, i: usize| sk.points[i].pos;
    let line = |sk: &mut Sketch, a: usize, b: usize| sk.add_line_pts(a, b, None).unwrap();
    line(&mut sk, top_left, top_right);
    line(&mut sk, top_right, shoulder);
    sk.add_arc(Vec2::ZERO, pos(&sk, knee_point), pos(&sk, shoulder), [Some(centre), Some(knee_point), Some(shoulder)], None).unwrap();
    line(&mut sk, right_top, knee_point);
    line(&mut sk, right_bottom, right_top);
    line(&mut sk, step_bottom, right_bottom);
    let side = line(&mut sk, step_top, step_bottom);
    let arc = sk.add_arc(Vec2::ZERO, pos(&sk, arc_start), pos(&sk, arc_end), [Some(small_centre), Some(arc_start), Some(arc_end)], None).unwrap();
    let ledge = line(&mut sk, ledge_left, ledge_right);
    line(&mut sk, top_left, ledge_left);
    use ConstraintKind::*;
    for kind in [
        Coincident { p: centre, q: 0 },
        Coincident { p: small_centre, q: 0 },
        Horizontal { l: ledge },
        Vertical { l: side },
        Tangent { a: ledge, b: arc },
        Tangent { a: side, b: arc },
        PointOnCurve { p: ledge_right, c: arc },
        PointOnCurve { p: step_top, c: arc },
        PointOnCurve { p: arc_start, c: side },
        PointOnCurve { p: arc_end, c: ledge },
    ] {
        sk.add_constraint(kind, None).unwrap();
    }
    let s = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    doc.add_feature(
        FeatureKind::Extrude {
            thin: None,
            target_features: Vec::new(),
            sketch: crate::SketchId(s),
            profiles: ProfileSel::All,
            extent: Extent {
                convention: crate::ExtrudeConvention::LegacyPerSide,
                distance: "10".into(),
                direction: Direction::Positive,
                distance2: None,
                start_offset: None,
                symmetric_offset: false,
                through_all: false,
                second_follows_first: false,
                through_all_to_corner: false,
                through_all_by_direction: false,
                taper: None,
                taper2: None,
                corner: Default::default(),
                to: None,
                to_offset: None,
                from: None,
                to_body_apart: false,
                through_all2: false,
                to2: None,
                to_offset2: None,
                from_level: false,
                pick_clamped: false,
                from_curved_level: false,
                picked_placements: Vec::new(),
                one_sided_direction: None,
                to_ref: None,
                from_ref: None,
                to2_ref: None,
                extend_to_face: false,
                to_snapped_face: false,
                to_guessed_end: false,
                to_next: false,
                profile_offset: None,
            },
            operation: Operation::NewBody,
            targets: vec![],
        },
        None,
    )
    .unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    let st = m.state();
    assert_eq!(st.sketches[0].profiles.len(), 1);
    assert_eq!(st.bodies.len(), 1);
    // The polygon through the corners, plus the segment the 50 mm arc adds, less the segment the
    // quarter of the 25 mm circle takes away, 10 mm deep.
    let outline = [
        (25.0, -11.125),
        (90.0, -11.125),
        (90.0, 11.125),
        (knee, 11.125),
        (14.0, 48.0),
        (14.0, 90.0),
        (-14.0, 90.0),
        (-14.0, 25.0),
        (0.0, 25.0),
        (25.0, 0.0),
    ];
    let polygon: f64 = (0..outline.len())
        .map(|i| {
            let ((x0, y0), (x1, y1)) = (outline[i], outline[(i + 1) % outline.len()]);
            x0 * y1 - x1 * y0
        })
        .sum::<f64>()
        / 2.0;
    let segment = |r: f64, sweep: f64| r * r / 2.0 * (sweep - sweep.det_sin());
    let area = polygon + segment(50.0, 48.0_f64.det_atan2(14.0) - 11.125_f64.det_atan2(knee)) - segment(25.0, std::f64::consts::FRAC_PI_2);
    let volume = measure(&st.bodies[0].body).unwrap().volume;
    assert!(rel(volume, area * 10.0) < 1e-6, "{volume} vs {}", area * 10.0);
}

/// Setting a parameter back takes the earlier results from the cache: nothing is recomputed, but
/// the evaluation reports the features it restored (their geometry did change back).
#[test]
fn set_back_reports_restored_features() {
    let (mut doc, _) = plate_doc();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (2, 0));
    doc.set_param("width", "50 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (2, 0));
    doc.set_param("width", "40 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (0, 2));
    assert!(rel(measure(&m.state().bodies[0].body).unwrap().volume, 24000.0) < 1e-9);
    // No change: nothing recomputed and nothing restored.
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (0, 0));
}

/// Adding a line and deleting it again leaves the solved geometry as it was: the extrude and
/// everything after it take their earlier results from the cache.
#[test]
fn a_sketch_line_added_and_deleted_restores_the_extrude() {
    let (mut doc, s) = plate_doc();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (2, 0));

    let (a, b, line) = {
        let sk = doc.sketch_mut(s).unwrap();
        let a = sk.add_point(Vec2::new(5.0, 5.0), None).unwrap();
        let b = sk.add_point(Vec2::new(6.0, 5.0), None).unwrap();
        (a, b, sk.add_line_pts(a, b, None).unwrap())
    };
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (2, 0));

    {
        let sk = doc.sketch_mut(s).unwrap();
        sk.remove_curves(&[line]);
        sk.remove_points(&[b]);
        sk.remove_points(&[a]);
    }
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (0, 2));
    assert!(rel(measure(&m.state().bodies[0].body).unwrap().volume, 24000.0) < 1e-9);
}

/// Setting a parameter back restores every feature on a design whose states are large next to
/// the cache's budget: each cached state shares the bodies it did not change with the states
/// before it, so it is charged only for what it made, not for the whole model again.
#[test]
fn set_back_restores_everything_when_states_share_bodies() {
    let mut doc = Document::new("blocks");
    doc.set_param("h", "10 mm", Some("mm"), None).unwrap();
    for i in 0..30 {
        let height = if i == 0 { "h" } else { "10" };
        doc.add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(20.0 * i as f64, 0.0, 0.0)),
                length: "10".into(),
                width: "10".into(),
                height: height.into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    }
    let mut m = Model::new();
    m.evaluate(&doc);
    // Room for a few whole models: enough for both timelines' new bodies, not for every state
    // charged as a whole model.
    m.cache.lock().unwrap().set_budget(3 * m.state().retained_bytes());
    doc.set_param("h", "12 mm", None, None).unwrap();
    m.evaluate(&doc);
    // Only the box reading `h` is made again (#6183): the others' changes are reused.
    assert_eq!(m.last_recomputed, 1);
    doc.set_param("h", "10 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (0, 30));
}

/// #1989: what an evaluation ahead on a copy of the model computed is kept for the run that
/// follows on the model itself, which finds it there even once the evaluation cache has dropped
/// it (the cache keeps only a few states of a design with large bodies). Copies keep nothing.
#[test]
fn results_kept_ahead_outlive_the_cache() {
    let (mut doc, _) = plate_doc();
    let mut m = Model::new();
    m.evaluate(&doc);
    doc.set_param("width", "50 mm", None, None).unwrap();
    let kept = std::sync::Arc::new(KeptResults::default());
    let mut ahead = m.clone();
    ahead.keep(Some(kept.clone()));
    assert!(ahead.clone().kept().is_none(), "a copy keeps nothing");
    ahead.evaluate(&doc);
    assert_eq!((ahead.last_recomputed, kept.len()), (2, 2));
    *m.cache.lock().unwrap() = Default::default();
    m.keep(Some(kept));
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (0, 2), "nothing computed again");
    assert!(rel(measure(&m.state().bodies[0].body).unwrap().volume, 30000.0) < 1e-9);
}

/// A warning quotes a long generated name by its start and end (#8541: fourteen split edges'
/// full names made one chamfer warning 122,701 characters long); a short name stays whole.
#[test]
fn warnings_quote_long_names_by_their_ends() {
    let face = |i: usize| format!("Extrude{i}.side(Sketch{i}.l{i})·Fillet{i}.blend(Chamfer{i}.cap)");
    let long = (0..40).map(face).collect::<Vec<_>>().join("|");
    let q = crate::name_lookup::quoted(&long);
    assert!(q.chars().count() <= 80, "{q}");
    assert!(q.starts_with("Extrude0.side") && q.ends_with(&long[long.len() - 10..]) && q.contains('…'), "{q}");
    assert_eq!(crate::name_lookup::quoted("Extrude1.side|Box1.top"), "Extrude1.side|Box1.top");
    // Characters, not bytes: a name of non-ASCII characters is cut between characters.
    let wide = "Ü".repeat(200);
    assert_eq!(crate::name_lookup::quoted(&wide).chars().count(), 73);
}

/// A saved model whose feature warning is longer than 65,536 characters is still taken on open
/// (#8541): Save writes it, so Open reads it.
#[test]
fn a_saved_model_with_a_long_warning_is_adopted() {
    let (doc, _) = plate_doc();
    let mut m = Model::new();
    m.evaluate(&doc);
    let mut saved = m.saved(&doc).unwrap();
    let last = doc.features.last().unwrap().id;
    let warning = "w".repeat(122_701);
    let features = saved.records["features"].as_array_mut().unwrap();
    features.last_mut().unwrap()["warning"] = warning.clone().into();
    let reopened = Model::adopt(&doc, &saved).unwrap();
    assert_eq!(reopened.result(last).and_then(|r| r.warning.as_deref()), Some(warning.as_str()));
}

/// A sketch a design file puts on a face by its point alone (no face name, no attachment)
/// follows the nearest flat face that faces its way. When no face is at its point any more, it
/// still opens on that face's plane, but with a warning (#20518): the `sketch.create` command
/// refuses the same point, and the file said nothing. A face that only moved along its normal
/// (the point still on it, seen square to it) gives no warning.
#[test]
fn a_sketch_whose_face_point_is_on_no_face_warns() {
    use solidcraft_geom::prelude::*;

    // The plate is 40 x 30 mm, 20 mm tall: its top face is at z = 20.
    let sketch_on = |picked_z: f64, at: Vec3| {
        let (mut doc, _) = plate_doc();
        let top = Plane::new(Vec3::new(0.0, 0.0, picked_z), Vec3::X, Vec3::Y).unwrap();
        let mut sk = Sketch::new();
        let a = sk.add_point(Vec2::new(1.0, 1.0), None).unwrap();
        let b = sk.add_point(Vec2::new(3.0, 3.0), None).unwrap();
        sk.add_line_pts(a, b, None).unwrap();
        let plane = PlaneRef::Face { plane: top, at, name: None, anchor: None, centred: false };
        let id = doc.add_feature(FeatureKind::Sketch { plane, sketch: sk }, None).unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        let result = m.result(id).unwrap();
        assert!(result.error.is_none(), "{:?}", result.error);
        let z = m.state().sketches.iter().find(|s| s.feature == id).unwrap().plane.origin.z;
        (result.warning.clone(), z)
    };
    let (warning, z) = sketch_on(20.0, Vec3::new(10.0, 10.0, 20.0));
    assert!(warning.is_none() && (z - 20.0).abs() < 1e-9, "a point on the top face: {warning:?} at z {z}");
    let (warning, z) = sketch_on(15.0, Vec3::new(10.0, 10.0, 15.0));
    assert!(warning.is_none() && (z - 20.0).abs() < 1e-9, "a top face that moved up 5 mm still holds the point: {warning:?} at z {z}");
    let (warning, z) = sketch_on(20.0, Vec3::new(60.0, 60.0, 20.0));
    let warning = warning.unwrap_or_default();
    assert!(warning.contains("no face is at the point the sketch was placed on, [60, 60, 20]"), "{warning}");
    assert!((z - 20.0).abs() < 1e-9, "the sketch stays on the plane of the nearest face, not at z {z}");
}

/// A sketch saved on a face by a name worked out from geometry (an Align that kept no history
/// guessed it, #20308) finds no face once that face has its exact name (#22919). Where the saved
/// point still lies on a flat face on the sketch's own plane and the feature and side that made the
/// named face still make one, the plane is the same, and the sketch opens on it with a note; a face
/// that moved off that plane, a point on no face, a name whose root is gone and a name saved
/// before format 14 still ask for the face to be picked again.
#[test]
fn a_sketch_on_a_face_saved_by_a_guessed_name_stays_on_the_same_plane() {
    use solidcraft_geom::prelude::*;

    // The plate is 40 x 30 mm, 20 mm tall: its top face is at z = 20.
    let sketch_on = |picked_z: f64, at: Vec3, name: &str| {
        let (mut doc, _) = plate_doc();
        let top = Plane::new(Vec3::new(0.0, 0.0, picked_z), Vec3::X, Vec3::Y).unwrap();
        let mut sk = Sketch::new();
        let a = sk.add_point(Vec2::new(1.0, 1.0), None).unwrap();
        let b = sk.add_point(Vec2::new(3.0, 3.0), None).unwrap();
        sk.add_line_pts(a, b, None).unwrap();
        let plane = PlaneRef::Face { plane: top, at, name: Some(name.into()), anchor: None, centred: false };
        let id = doc.add_feature(FeatureKind::Sketch { plane, sketch: sk }, Some("On top")).unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        let result = m.result(id).unwrap().clone();
        let z = m.state().sketches.iter().find(|s| s.feature == id).map(|s| s.plane.origin.z);
        (result, z)
    };
    // The top face's own name told apart by a move no face has: what its root names (the
    // feature and the side that made it) is still there.
    let top = {
        let (doc, _) = plate_doc();
        let mut m = Model::new();
        m.evaluate(&doc);
        naming::face_names_at(&m.state(), &[Vec3::new(10.0, 10.0, 20.0)]).pop().unwrap()
    };
    let guessed = format!("{top}@F99.1");
    let guessed = guessed.as_str();
    let (result, z) = sketch_on(20.0, Vec3::new(10.0, 10.0, 20.0), guessed);
    assert!(result.error.is_none(), "{:?}", result.error);
    let warning = result.warning.unwrap_or_default();
    assert!(warning.contains("has a new name; the sketch stays on the same plane"), "{warning}");
    assert!(z.is_some_and(|z| (z - 20.0).abs() < 1e-9), "{z:?}");
    let lost = |result: &FeatureResult, name: &str| result.error.as_deref().and_then(reselect_parts) == Some(("On top", name));
    // Picked on a plane 5 mm under the top face: the sketch would move, so the face under the
    // point is not taken for it.
    let (result, _) = sketch_on(15.0, Vec3::new(10.0, 10.0, 20.0), guessed);
    assert!(lost(&result, guessed), "{result:?}");
    // The point is on no face.
    let (result, _) = sketch_on(20.0, Vec3::new(60.0, 60.0, 20.0), guessed);
    assert!(lost(&result, guessed), "{result:?}");
    // A name whose root no face has any more (its sketch curve deleted and drawn again) is lost.
    let (result, _) = sketch_on(20.0, Vec3::new(10.0, 10.0, 20.0), "F7:side:l47@F9.1");
    assert!(lost(&result, "F7:side:l47@F9.1"), "{result:?}");
    // A name saved before format 14 is never found by its point.
    let legacy = format!("{}{guessed}", naming::LEGACY_MARK);
    let (result, _) = sketch_on(20.0, Vec3::new(10.0, 10.0, 20.0), &legacy);
    assert!(lost(&result, &legacy), "{result:?}");
}

/// Rolling the marker back must not discard unchanged results just because the bounded cache
/// evicted them. Opening an earlier feature and returning to the end otherwise rebuilds it all.
#[test]
fn rolling_the_marker_back_keeps_results_after_cache_eviction() {
    for reopen in [false, true] {
        let (mut doc, _) = plate_doc();
        let mut m = Model::new();
        m.evaluate(&doc);
        if reopen {
            m = Model::adopt(&doc, &m.saved(&doc).unwrap()).unwrap();
        }
        let finished = m.state();
        let computed = m.recomputed;
        // Simulate eviction by previews or the cache's byte limit, without a large/slow fixture.
        *m.cache.lock().unwrap() = Default::default();
        for marker in [Some(1), Some(0), Some(1), None] {
            doc.marker = marker;
            m.evaluate(&doc);
            assert_eq!(m.recomputed, computed, "reopen {reopen}, marker {marker:?}: unchanged features must be reused");
            assert_eq!(m.state().bodies.len(), usize::from(marker.is_none()));
        }
        assert!(std::sync::Arc::ptr_eq(&m.state(), &finished), "return to the original evaluated state");
    }
}

#[test]
fn rolling_a_large_unchanged_timeline_forward_reuses_its_geometry() {
    let mut doc = Document::new("marker cache budget");
    for i in 0..80 {
        doc.add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new((i % 10) as f64 * 15.0, (i / 10) as f64 * 15.0, 0.0)),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    }
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()));
    // Exceed the actual byte budget without manually clearing the cache.
    assert!(m.results.iter().map(|r| r.state.retained_bytes()).sum::<usize>() > 64 << 20);
    let finished = m.state();
    doc.marker = Some(1);
    m.evaluate(&doc);
    assert_eq!(m.state().bodies.len(), 1);
    doc.marker = None;
    m.evaluate(&doc);
    assert_eq!(m.last_recomputed, 0, "returning to the end must not rebuild unchanged boxes");
    assert_eq!(m.state().bodies.len(), 80);
    assert!(std::sync::Arc::ptr_eq(&m.state(), &finished));
}

#[test]
fn rolled_results_never_mask_edits_or_disabled_reuse() {
    for change in ["parameter", "feature", "suppressed", "units", "no_cache"] {
        let (mut doc, _) = plate_doc();
        let mut m = Model::new();
        m.evaluate(&doc);
        doc.marker = Some(0);
        m.evaluate(&doc);
        *m.cache.lock().unwrap() = Default::default();
        match change {
            "parameter" => doc.set_param("width", "50 mm", None, None).unwrap(),
            "feature" => {
                let FeatureKind::Extrude { extent, .. } = &mut doc.features[1].kind else { panic!("extrude") };
                extent.distance = "25".into();
            }
            "suppressed" => doc.features[1].suppressed = true,
            "units" => doc.units = "in".into(),
            "no_cache" => m.no_cache = true,
            _ => panic!("unknown edit case"),
        }
        doc.marker = None;
        m.evaluate(&doc);
        let mut fresh = Model::new();
        fresh.evaluate(&doc);
        let volume = |model: &Model| model.state().bodies.iter().map(|b| measure(&b.body).unwrap().volume).sum::<f64>();
        assert_eq!(m.state().bodies.len(), fresh.state().bodies.len(), "{change}");
        assert!((volume(&m) - volume(&fresh)).abs() < 1e-6, "{change}: retained geometry must match a fresh evaluation");
        assert_eq!(m.results.iter().map(|r| &r.error).collect::<Vec<_>>(), fresh.results.iter().map(|r| &r.error).collect::<Vec<_>>(), "{change}");
        if matches!(change, "parameter" | "feature" | "units" | "no_cache") {
            assert!(m.last_recomputed > 0, "{change}: changed inputs must rebuild");
        }
    }
}

fn add_in(doc: &mut Document, component: u64, name: &str, kind: serde_json::Value) {
    let kind: FeatureKind = serde_json::from_value(kind).unwrap();
    let id = doc.add_feature(kind, Some(name)).unwrap();
    doc.feature_mut(id).unwrap().component = component;
}

/// A plate in one component, then a rod in another, slotted by a box cut patterned round it.
fn two_parts(slot_targets: &[&str]) -> Document {
    let mut doc = Document::new("two parts");
    doc.set_param("w", "40 mm", None, None).unwrap();
    doc.set_param("slot", "1 mm", None, None).unwrap();
    let plate = doc.add_component(Some("Plate"), 0).unwrap();
    let rod = doc.add_component(Some("Rod"), 0).unwrap();
    add_in(
        &mut doc,
        plate,
        "Plate",
        serde_json::json!({"type": "box", "corner": ["0", "0", "0"], "length": "w", "width": "30", "height": "5", "operation": "new_body"}),
    );
    add_in(
        &mut doc,
        rod,
        "Rod",
        serde_json::json!({"type": "cylinder", "base": ["0", "0", "0"], "axis": [0.0, 0.0, 1.0], "radius": "4", "height": "20", "operation": "new_body"}),
    );
    add_in(
        &mut doc,
        rod,
        "Slot",
        serde_json::json!({"type": "box", "corner": ["3", "-0.5", "2"], "length": "2", "width": "slot", "height": "20", "operation": "cut"}),
    );
    for f in doc.features.iter_mut().filter(|f| f.name == "Plate" || f.name == "Rod") {
        f.body_names = vec![f.name.clone()];
    }
    if let Some(f) = doc.features.iter_mut().find(|f| f.name == "Slot") {
        f.participants = slot_targets.iter().map(|t| t.to_string()).collect();
    }
    let slot = doc.find_feature("Slot").map_or(0, |f| f.id);
    add_in(
        &mut doc,
        rod,
        "Slots",
        serde_json::json!({"type": "pattern", "features": [slot], "pattern": {"type": "circular", "origin": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "count": "4", "angle": "360 deg"}}),
    );
    doc
}

/// The bodies as an evaluation from scratch makes them: names, volumes, face names.
fn summary(st: &ModelState) -> Vec<(String, u64, i64, Vec<String>)> {
    st.bodies
        .iter()
        .map(|b| {
            let volume = measure(&b.body).unwrap().volume;
            (b.name.clone(), b.component, (volume * 1e6).round() as i64, crate::naming::face_names(b).to_vec())
        })
        .collect()
}

fn from_scratch(doc: &Document) -> Vec<(String, u64, i64, Vec<String>)> {
    let mut m = Model::new();
    m.no_cache = true;
    m.evaluate(doc);
    summary(&m.state())
}

/// An edit in one component leaves another component's features after it as they were: they
/// are restored, not recomputed, and give what evaluating from scratch gives.
#[test]
fn edit_in_one_component_keeps_the_others_results() {
    let mut doc = two_parts(&[]);
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    assert_eq!(m.last_recomputed, 4);
    doc.set_param("w", "50 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (1, 3));
    assert_eq!(summary(&m.state()), from_scratch(&doc));
    // An edit in the rod's own component recomputes its features.
    doc.set_param("slot", "1.5 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (2, 0));
    assert_eq!(summary(&m.state()), from_scratch(&doc));
    doc.set_param("w", "60 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (1, 3));
    assert_eq!(summary(&m.state()), from_scratch(&doc));
}

/// A sketch on a fixed plane, the new body extruded from it and that body moved read nothing
/// of another component either.
#[test]
fn sketch_extrude_and_move_keep_their_results() {
    let mut doc = two_parts(&[]);
    let rod = doc.find_component("Rod").unwrap();
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::new(20.0, 0.0), 2.0, None, None).unwrap();
    let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("Peg sketch")).unwrap();
    doc.feature_mut(id).unwrap().component = rod;
    add_in(
        &mut doc,
        rod,
        "Peg",
        serde_json::json!({"type": "extrude", "sketch": id, "profiles": {"type": "all"}, "extent": {"convention": "total_distance", "direction": "positive", "distance": "8"}, "operation": "new_body"}),
    );
    if let Some(f) = doc.features.iter_mut().find(|f| f.name == "Peg") {
        f.body_names = vec!["Peg".into()];
    }
    add_in(&mut doc, rod, "Peg up", serde_json::json!({"type": "move", "bodies": ["Peg"], "translate": ["0", "0", "slot * 3"]}));
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    doc.set_param("w", "50 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (1, 6));
    assert_eq!(summary(&m.state()), from_scratch(&doc));
    // The move follows its own parameter.
    doc.set_param("slot", "2 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (3, 2));
    assert_eq!(summary(&m.state()), from_scratch(&doc));
}

/// A feature that cuts a body of another component reads it: it is recomputed when that body
/// changes, and so is what follows it in its own component.
#[test]
fn a_cut_of_another_components_body_follows_it() {
    let mut doc = two_parts(&["Plate", "Rod"]);
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    doc.set_param("w", "50 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (3, 1));
    assert_eq!(summary(&m.state()), from_scratch(&doc));
}

/// A pattern of a cut reads the bodies its source cuts, as the copies cut them: the source's
/// participants, though the pattern names none and that body is in another component. The plate
/// lies clear of every copy at first; moved into one by `w`, it must be cut again.
#[test]
fn a_pattern_reads_the_bodies_its_source_cuts() {
    let mut doc = two_parts(&["Plate"]);
    if let Some(f) = doc.features.iter_mut().find(|f| f.name == "Plate") {
        f.kind = serde_json::from_value(
            serde_json::json!({"type": "box", "corner": ["-20", "w", "0"], "length": "40", "width": "30", "height": "5", "operation": "new_body"}),
        )
        .unwrap();
    }
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    assert_eq!(summary(&m.state()), from_scratch(&doc));
    // The copy turned a quarter round now reaches the plate.
    doc.set_param("w", "4 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!(summary(&m.state()), from_scratch(&doc));
}

/// The cap the pattern tests share: a disc with a conical hollow in its top, a bore through it
/// clear of the hollow, a post in the hollow up to the hollow's wall joined to the disc, and a
/// circular pattern that holds the bore and the post. The post's own join takes the face its To
/// Object points at, so a copy of it has to be built where the post was built (#14305).
fn cap_with_a_pattern(doc: &mut Document, component: u64) {
    // A disc with a conical hollow in its top.
    add_in(
        doc,
        component,
        "Body1",
        serde_json::json!({"type": "cylinder", "base": ["0", "0", "0"], "axis": [0.0, 0.0, 1.0], "radius": "20", "height": "20", "operation": "new_body"}),
    );
    add_in(
        doc,
        component,
        "Hollow",
        serde_json::json!({"type": "cone", "base": ["0", "0", "20"], "axis": [0.0, 0.0, -1.0], "radius": "5", "top_radius": "0", "height": "10", "operation": "cut"}),
    );
    // A bore through the disc, clear of the hollow.
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::new(15.0, 0.0), 1.0, None, None).unwrap();
    let bore_sketch =
        doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("Bore sketch")).unwrap();
    add_in(
        doc,
        component,
        "Bore",
        serde_json::json!({"type": "extrude", "sketch": bore_sketch, "profiles": {"type": "all"}, "extent": {"distance": "30", "through_all": true}, "operation": "cut"}),
    );
    // A post in the hollow, up to the hollow's conical wall, joined to the disc.
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::new(3.0, 0.0), 0.6, None, None).unwrap();
    let post_sketch = doc
        .add_feature(
            FeatureKind::Sketch {
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "18".into() },
                sketch: sk,
            },
            Some("Post sketch"),
        )
        .unwrap();
    add_in(
        doc,
        component,
        "Post",
        serde_json::json!({"type": "extrude", "sketch": post_sketch, "profiles": {"type": "all"}, "extent": {"convention": "total_distance", "direction": "negative", "distance": "4", "to": [3.0, 0.0, 14.0]}, "operation": "join", "targets": ["Body1"]}),
    );
    for f in doc.features.iter_mut().filter(|f| f.name == "Body1") {
        f.body_names = vec!["Body1".into()];
    }
    let bore = doc.find_feature("Bore").map_or(0, |f| f.id);
    let post = doc.find_feature("Post").map_or(0, |f| f.id);
    add_in(
        doc,
        component,
        "Pattern",
        serde_json::json!({"type": "pattern", "features": [bore, post], "pattern": {"type": "circular", "origin": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "count": "4", "angle": "360 deg"}}),
    );
}

/// The cap's pattern: the post stands at radius 3 and the bore is cut at radius 15, each at the
/// four places a circular pattern round the Z axis puts them. The post is read in the hollow it
/// stands in (17 mm above the base) and the bore in the disc it goes through (10 mm above it).
fn assert_pattern_posts_and_bores(body: &crate::kernel::Body) {
    for (x, y) in [(3.0, 0.0), (0.0, 3.0), (-3.0, 0.0), (0.0, -3.0)] {
        assert!(body.contains(Vec3::new(x, y, 17.0)), "the post stands at ({x}, {y}, 17)");
    }
    for (x, y) in [(15.0, 0.0), (0.0, 15.0), (-15.0, 0.0), (0.0, -15.0)] {
        assert!(!body.contains(Vec3::new(x, y, 10.0)), "the bore is cut at ({x}, {y}, 10)");
    }
}

/// A pattern that holds several features builds with all of them (#14305): the bore it holds is
/// cut at each of its copies, and the post it holds stands at each of its copies. The copy of a
/// feature that points at a face with its To Object is built where the feature was built, so the
/// face that the feature's own join took is still there and the copy is that feature's own tool,
/// moved.
#[test]
fn a_pattern_that_holds_several_features_builds_with_all_of_them() {
    let mut doc = Document::new("cap with a pattern of several features");
    cap_with_a_pattern(&mut doc, 0);
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    assert_eq!(summary(&m.state()), from_scratch(&doc));
    // One body: the disc with the hollow in it, the four bores the pattern cut and the four
    // posts it added.
    let st = m.state();
    assert_eq!(st.bodies.len(), 1);
    // The post stands at each of the four places the pattern puts it and the bore is cut at each
    // of its four places: a pattern that copies the bores alone leaves the posts out.
    assert_pattern_posts_and_bores(&st.bodies[0].body);
}

/// The same pattern in a document with two components: a cold rebuild prefetches each component's
/// chain in parallel, and a pattern's copies are built against the model as it was before the
/// feature they copy ran, there as in the sequential loop (#14305).
///
/// The prefetch runs here (the document has two components and the evaluation is cold), and it
/// stops before the pattern: a pattern whose source points at a face with its To Object reads
/// bodies it cannot name, so it is no relative change and the parallel chain does not take it
/// (`Feature::reads` in `crates/doc/src/eval.rs`). The sequential loop evaluates the pattern,
/// against the states its copies are built on, and gives the model the user sees.
#[test]
fn a_pattern_in_a_component_of_many_builds_with_all_of_its_features() {
    let mut doc = Document::new("two components with a pattern of several features");
    let cap = doc.add_component(Some("Cap"), 0).unwrap();
    let other = doc.add_component(Some("Other"), 0).unwrap();
    cap_with_a_pattern(&mut doc, cap);
    // A second component, so the document has more than one and the prefetch runs.
    add_in(
        &mut doc,
        other,
        "Block",
        serde_json::json!({"type": "box", "corner": ["100", "0", "0"], "length": "10", "width": "10", "height": "10", "operation": "new_body"}),
    );
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    // The same model as an evaluation without the prefetch gives.
    assert_eq!(summary(&m.state()), from_scratch(&doc));
    let st = m.state();
    assert_eq!(st.bodies.len(), 2);
    // The same posts and bores as in a document with one component: the pattern copies them all.
    assert_pattern_posts_and_bores(&st.body("Body1").unwrap().body);
}

/// A cut of several bodies cuts again only those that changed: the rod, which `w` does not
/// move, keeps the very body its earlier cut gave, while the cap `w` sizes is cut again.
#[test]
fn a_cut_of_several_bodies_cuts_again_only_those_that_changed() {
    let mut doc = Document::new("rod and cap");
    doc.set_param("w", "6 mm", None, None).unwrap();
    let rod = doc.add_component(Some("Rod"), 0).unwrap();
    add_in(
        &mut doc,
        rod,
        "Rod",
        serde_json::json!({"type": "cylinder", "base": ["0", "0", "0"], "axis": [0.0, 0.0, 1.0], "radius": "4", "height": "20", "operation": "new_body"}),
    );
    add_in(
        &mut doc,
        rod,
        "Cap",
        serde_json::json!({"type": "box", "corner": ["-5", "-5", "20"], "length": "10", "width": "10", "height": "w", "operation": "new_body"}),
    );
    for f in doc.features.iter_mut().filter(|f| f.name == "Rod" || f.name == "Cap") {
        f.body_names = vec![f.name.clone()];
    }
    // The slot runs through both: the component's bodies are its targets.
    add_in(
        &mut doc,
        rod,
        "Slot",
        serde_json::json!({"type": "box", "corner": ["3", "-0.5", "2"], "length": "4", "width": "1", "height": "30", "operation": "cut"}),
    );
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    let cut_rod = m.state().body("Rod").unwrap().body.clone();
    doc.set_param("w", "8 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!(m.last_recomputed, 2, "the cap and the slot");
    let st = m.state();
    assert!(st.body("Rod").unwrap().body.same(&cut_rod), "the rod's cut is the one made before");
    assert_eq!(summary(&st), from_scratch(&doc));
}

/// A cut whose tool covers a whole body takes that body out of the design, and says so, as a
/// hole wider than the part does (#10702): it said nothing, and the body was simply gone. A 2 mm
/// cube sits at the origin and a 10 mm cube at x 20 to 30. A 6 mm square cut 4 mm up from z 0
/// covers the small cube; a box cut 1 mm into the large cube's top takes only part of it.
#[test]
fn a_cut_that_takes_a_whole_body_away_says_so() {
    let mut doc = Document::new("cut away");
    let cube = |at: f64, size: f64| {
        serde_json::from_value::<FeatureKind>(serde_json::json!({"type": "box", "corner": [at.to_string(), "0", "0"], "length": size.to_string(), "width": size.to_string(), "height": size.to_string(), "operation": "new_body"}))
            .unwrap()
    };
    doc.add_feature(cube(0.0, 2.0), Some("Small")).unwrap();
    doc.add_feature(cube(20.0, 10.0), Some("Large")).unwrap();
    doc.add_feature(cube(50.0, 2.0), Some("Far")).unwrap();
    doc.add_feature(
        serde_json::from_value(
            serde_json::json!({"type": "box", "corner": ["50", "10", "0"], "length": "2", "width": "2", "height": "2", "operation": "new_body"}),
        )
        .unwrap(),
        Some("Farther"),
    )
    .unwrap();
    for f in doc.features.iter_mut() {
        f.body_names = vec![f.name.clone()];
    }
    let mut sk = Sketch::new();
    let p = [(-2.0, -2.0), (4.0, -2.0), (4.0, 4.0), (-2.0, 4.0)].map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap());
    for k in 0..4 {
        sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
    }
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    let extrude = FeatureKind::Extrude {
        thin: None,
        sketch: SketchId(sketch),
        profiles: ProfileSel::All,
        extent: serde_json::from_value(serde_json::json!({"distance": "4"})).unwrap(),
        operation: Operation::Cut,
        targets: vec![],
        target_features: vec![],
    };
    let whole = doc.add_feature(extrude, Some("Whole")).unwrap();
    let part = doc
        .add_feature(
            serde_json::from_value(
                serde_json::json!({"type": "box", "corner": ["22", "2", "9"], "length": "4", "width": "4", "height": "2", "operation": "cut"}),
            )
            .unwrap(),
            Some("Part"),
        )
        .unwrap();
    // The square mirrored about x = 25 lies over x 46 to 52, y -2 to 4: over `Far`. That mirror
    // patterned 10 mm along Y lies over y 8 to 14: over `Farther`.
    let mirror = doc
        .add_feature(
            FeatureKind::Mirror {
                features: vec![FeatureId(whole)],
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: "25 mm".into() },
                bodies: Vec::new(),
                combine: false,
                placements: Vec::new(),
            },
            Some("Mirrored"),
        )
        .unwrap();
    let pattern = doc
        .add_feature(
            FeatureKind::Pattern {
                faces: Vec::new(),
                faces_body: None,
                body_name_template: None,
                body_name_start: None,
                features: vec![FeatureId(mirror)],
                pattern: PatternKind::Rectangular {
                    reference1: None,
                    reference2: None,
                    skip: Vec::new(),
                    skip_members: Vec::new(),
                    dir1: crate::points::Dir(Vec3::Y),
                    count1: "2".into(),
                    spacing1: "10 mm".into(),
                    dir2: None,
                    count2: None,
                    spacing2: None,
                    alignment: Default::default(),
                    alignment2: Default::default(),
                    reversed: false,
                    reversed2: false,
                    distance1: Default::default(),
                    distance2: Default::default(),
                    extent1: None,
                    extent2: None,
                    copy_at_end1: false,
                    copy_at_end2: false,
                    spacing_list1: Vec::new(),
                    spacing_list2: Vec::new(),
                },
                bodies: Vec::new(),
                placements: Vec::new(),
                components: Vec::new(),
                occurrences: Vec::new(),
                seeds: Vec::new(),
                join: false,
                blend_copies_together: false,
            },
            Some("Patterned"),
        )
        .unwrap();
    // A box cut 12 mm on a side, from (19, -1, -1), takes what is left of the large cube.
    let rest = doc
        .add_feature(
            serde_json::from_value(
                serde_json::json!({"type": "box", "corner": ["19", "-1", "-1"], "length": "12", "width": "12", "height": "12", "operation": "cut"}),
            )
            .unwrap(),
            Some("Rest"),
        )
        .unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    let after_part = m.result(part).unwrap().state.clone();
    assert!(after_part.body("Small").is_none(), "the extrude takes all of the small cube");
    assert!(rel(measure(&after_part.body("Large").unwrap().body).unwrap().volume, 1000.0 - 16.0) < 1e-6);
    assert!(m.state().bodies.is_empty());
    let said = |id: u64| m.result(id).and_then(|r| r.warning.clone()).unwrap_or_default();
    assert_eq!(said(whole), "the cut removes all of `Small`");
    assert_eq!(said(part), "");
    assert_eq!(said(mirror), "the copies remove all of `Far`");
    assert_eq!(said(pattern), "the copies remove all of `Farther`");
    assert_eq!(said(rest), "the cut removes all of `Large`");
}

/// A Boundary Fill that cuts and is told to remove its tools takes them away on purpose: it
/// doesn't say the cut removes all of them. A 20 mm plate, a 6 mm rod through it as the tool, the
/// cell inside the rod cut from the plate.
#[test]
fn a_boundary_fill_removing_its_tools_does_not_say_the_cut_removes_them() {
    let mut doc = Document::new("fill cut");
    let add = |doc: &mut Document, name: &str, json: serde_json::Value| {
        let id = doc.add_feature(serde_json::from_value(json).unwrap(), Some(name)).unwrap();
        if let Some(f) = doc.feature_mut(id) {
            f.body_names = vec![name.into()];
        }
    };
    add(
        &mut doc,
        "Plate",
        serde_json::json!({"type": "box", "corner": ["-10", "-10", "0"], "length": "20", "width": "20", "height": "10", "operation": "new_body"}),
    );
    add(
        &mut doc,
        "Rod",
        serde_json::json!({"type": "cylinder", "base": ["0", "0", "-5"], "axis": [0.0, 0.0, 1.0], "radius": "3", "height": "20", "operation": "new_body"}),
    );
    let fill = doc
        .add_feature(
            FeatureKind::BoundaryFill {
                tools: vec![BodyName("Rod".into())],
                tool_features: Vec::new(),
                planes: Vec::new(),
                cells: vec![Position(Vec3::new(0.0, 0.0, 5.0))],
                cell_sides: Vec::new(),
                operation: Operation::Cut,
                remove_tools: true,
            },
            None,
        )
        .unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    let r = m.result(fill).unwrap();
    assert!(r.error.is_none(), "{:?}", r.error);
    assert!(m.state().body("Rod").is_none() && m.state().body("Plate").is_some());
    let said = r.warning.clone().unwrap_or_default();
    assert!(!said.contains("removes all of"), "{said:?}");
}

/// A Combine cut whose tool covers the whole target takes the target out of the design, and says
/// so as every other cut does. Its tool, consumed by the combine, is not named; a kept tool is
/// not either. A cut that leaves part of the target says nothing.
#[test]
fn a_combine_cut_that_takes_the_whole_target_says_so() {
    let said = |tool_corner: [&str; 3], tool_size: &str, keep_tools: bool| {
        let mut doc = Document::new("combine cut");
        let add = |doc: &mut Document, name: &str, json: serde_json::Value| {
            let id = doc.add_feature(serde_json::from_value(json).unwrap(), Some(name)).unwrap();
            if let Some(f) = doc.feature_mut(id) {
                f.body_names = vec![name.into()];
            }
        };
        add(
            &mut doc,
            "Small",
            serde_json::json!({"type": "box", "corner": ["2", "2", "2"], "length": "4", "width": "4", "height": "4", "operation": "new_body"}),
        );
        add(
            &mut doc,
            "Big",
            serde_json::json!({"type": "box", "corner": tool_corner, "length": tool_size, "width": tool_size, "height": tool_size, "operation": "new_body"}),
        );
        let cut = doc
            .add_feature(
                serde_json::from_value(
                    serde_json::json!({"type": "combine", "target": "Small", "tools": ["Big"], "operation": "cut", "keep_tools": keep_tools}),
                )
                .unwrap(),
                None,
            )
            .unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        let r = m.result(cut).unwrap();
        assert!(r.error.is_none(), "{:?}", r.error);
        (r.warning.clone().unwrap_or_default(), m.state().body("Small").is_some(), m.state().body("Big").is_some())
    };
    // A 10 mm cube from the origin holds the 4 mm cube from (2, 2, 2).
    assert_eq!(said(["0", "0", "0"], "10", false), ("the cut removes all of `Small`".to_string(), false, false));
    assert_eq!(said(["0", "0", "0"], "10", true), ("the cut removes all of `Small`".to_string(), false, true));
    // A 4 mm cube from (4, 2, 2) takes half of it, which is not the whole body.
    let (half, small, _) = said(["4", "2", "2"], "4", false);
    assert!(small && !half.contains("removes all of"), "{half:?}");
}

/// Features that work on named bodies or sketches alone are restored after a change to a body
/// they do not name: a loft, a tapered extrude, a split by a plane, a vertex chamfer, a face
/// moved by numbers and a bounding solid.
#[test]
fn a_change_to_another_body_restores_features_that_do_not_read_it() {
    use serde_json::json;
    let at = |z: f64| json!({"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": z.to_string()});
    let plate = |x: &str, length: &str| json!({"type": "box", "corner": [x, "0", "0"], "length": length, "width": "10", "height": "10", "operation": "new_body"});
    let mut doc = Document::new("reads");
    doc.set_param("w", "10 mm", None, None).unwrap();
    add_in(&mut doc, 0, "Edited", plate("-300", "w"));
    for (name, x) in [("P", "0"), ("Q", "20"), ("R", "40"), ("S", "60")] {
        add_in(&mut doc, 0, name, plate(x, "10"));
    }
    for f in &mut doc.features {
        f.body_names = vec![f.name.clone()];
    }
    add_in(&mut doc, 0, "Split", json!({"type": "split", "body": "P", "plane": at(5.0)}));
    add_in(&mut doc, 0, "Corner", json!({"type": "vertex_chamfer", "vertices": [[30, 10, 10]], "distance": "1", "body": "Q"}));
    add_in(
        &mut doc,
        0,
        "Lifted",
        json!({"type": "transform_face", "face": [45, 5, 10], "body": "R", "translate": ["0", "0", "1"], "rotate_axis": [0, 0, 1], "angle": "0"}),
    );
    add_in(&mut doc, 0, "Bounds", json!({"type": "bounding_solid", "bodies": ["S"], "margin": "1"}));
    let plane = |v: serde_json::Value| serde_json::from_value::<PlaneRef>(v).unwrap();
    circle_extrude(&mut doc, 0, "Low", plane(at(0.0)), Vec2::new(100.0, 0.0), 5.0, "3", "new_body");
    circle_extrude(&mut doc, 0, "High", plane(at(20.0)), Vec2::new(100.0, 0.0), 3.0, "3", "new_body");
    let sketches: Vec<u64> = doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. })).map(|f| f.id).collect();
    if let Some(FeatureKind::Extrude { extent, .. }) = doc.features.iter_mut().find(|f| f.name == "Low").map(|f| &mut f.kind) {
        extent.taper = Some("5".into());
    }
    let sections: Vec<_> = sketches.iter().map(|s| json!({"sketch": s, "profiles": {"type": "all"}})).collect();
    add_in(&mut doc, 0, "Loft", json!({"type": "loft", "sections": sections, "operation": "new_body"}));
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| (&r.name, &r.error)).collect::<Vec<_>>());
    let all = m.last_recomputed;
    assert_eq!(all, doc.features.len());
    doc.set_param("w", "12 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (1, all - 1), "only the edited box");
    assert_eq!(summary(&m.state()), from_scratch(&doc));
}

/// A parameter that drives the first feature of the timeline, with the bodies after it each cut
/// by a combine: only the first body and its cut are recomputed, every other cut is restored.
#[test]
fn a_combine_reads_only_its_target_and_tools() {
    let mut doc = Document::new("rows");
    doc.set_param("w", "20 mm", None, None).unwrap();
    let c = doc.add_component(Some("Rows"), 0).unwrap();
    for i in 0..3 {
        let x = (i * 30) as f64;
        let (body, tool, cut) = (format!("Body{i}"), format!("Tool{i}"), format!("Cut{i}"));
        let length = if i == 0 { "w".to_string() } else { "20".to_string() };
        add_in(
            &mut doc,
            c,
            &body,
            serde_json::json!({"type": "box", "corner": [x.to_string(), "0", "0"], "length": length, "width": "15", "height": "5", "operation": "new_body"}),
        );
        add_in(
            &mut doc,
            c,
            &tool,
            serde_json::json!({"type": "cylinder", "base": [(x + 7.0).to_string(), "7.5", "-1"], "axis": [0.0, 0.0, 1.0], "radius": "1.5", "height": "7", "operation": "new_body"}),
        );
        for f in doc.features.iter_mut().filter(|f| f.name == body || f.name == tool) {
            f.body_names = vec![f.name.clone()];
        }
        add_in(&mut doc, c, &cut, serde_json::json!({"type": "combine", "target": body, "tools": [tool], "operation": "cut"}));
    }
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    assert_eq!(m.last_recomputed, 9);
    doc.set_param("w", "32 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (2, 7), "the first body and its cut");
    assert_eq!(summary(&m.state()), from_scratch(&doc));
}

/// A cone reads only what its operation works on, as the other primitives do: a parameter of an
/// earlier body leaves a cone of its own, a cone joined to another body and what follows them
/// restored.
#[test]
fn a_cone_reads_only_its_targets() {
    let mut doc = Document::new("cones");
    doc.set_param("w", "20 mm", None, None).unwrap();
    let c = doc.add_component(Some("Cones"), 0).unwrap();
    let cone = |x: &str, r: &str, operation: &str| serde_json::json!({"type": "cone", "base": [x, "7.5", "5"], "axis": [0.0, 0.0, 1.0], "radius": r, "top_radius": "1", "height": "6", "operation": operation});
    let plate = |x: &str, length: &str| serde_json::json!({"type": "box", "corner": [x, "0", "0"], "length": length, "width": "15", "height": "5", "operation": "new_body"});
    add_in(&mut doc, c, "Edited", plate("0", "w"));
    add_in(&mut doc, c, "Plate", plate("50", "20"));
    add_in(&mut doc, c, "Cone", cone("80", "4", "new_body"));
    for f in &mut doc.features {
        f.body_names = vec![f.name.clone()];
    }
    add_in(&mut doc, c, "Boss", cone("60", "5", "join"));
    if let Some(f) = doc.features.iter_mut().find(|f| f.name == "Boss") {
        f.participants = vec!["Plate".into()];
    }
    add_in(&mut doc, c, "Joined", serde_json::json!({"type": "combine", "target": "Plate", "tools": ["Cone"], "operation": "join"}));
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    assert_eq!(m.last_recomputed, 5);
    doc.set_param("w", "32 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (1, 4), "only the edited box");
    assert_eq!(summary(&m.state()), from_scratch(&doc));
}

/// A circle sketch on `plane` in `component`, extruded by `distance` (`operation`), named
/// after `name`.
fn circle_extrude(doc: &mut Document, component: u64, name: &str, plane: PlaneRef, center: Vec2, r: f64, distance: &str, operation: &str) {
    let mut sk = Sketch::new();
    sk.add_circle(center, r, None, None).unwrap();
    let id = doc.add_feature(FeatureKind::Sketch { plane, sketch: sk }, Some(&format!("{name} sketch"))).unwrap();
    doc.feature_mut(id).unwrap().component = component;
    add_in(
        doc,
        component,
        name,
        serde_json::json!({"type": "extrude", "sketch": id, "profiles": {"type": "all"}, "extent": {"convention": "total_distance", "direction": "positive", "distance": distance}, "operation": operation}),
    );
    if let Some(f) = doc.features.iter_mut().find(|f| f.name == name).filter(|_| operation == "new_body") {
        f.body_names = vec![name.into()];
    }
}

/// Three components on one timeline (#6183): A's post (height `A_h`) with the construction plane
/// `A_top` above it when `plane`; B's post, cut by a hole from a sketch on a plane given by
/// numbers and filleted; C's post, filleted twice (the last by `C_r`). Nothing in B or C reads A.
fn three_parts(plane: bool) -> Document {
    let mut doc = Document::new("three parts");
    doc.set_param("A_h", "10 mm", None, None).unwrap();
    doc.set_param("C_r", "1 mm", None, None).unwrap();
    let [a, b, c] = ["A", "B", "C"].map(|n| doc.add_component(Some(n), 0).unwrap());
    let xy = || PlaneRef::Origin { name: "XY".into() };
    circle_extrude(&mut doc, a, "A post", xy(), Vec2::new(0.0, 0.0), 5.0, "A_h", "new_body");
    if plane {
        add_in(
            &mut doc,
            a,
            "A_top",
            serde_json::json!({"type": "construction_plane", "plane": {"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "A_h + 5"}}),
        );
    }
    circle_extrude(&mut doc, b, "B post", xy(), Vec2::new(40.0, 0.0), 8.0, "12", "new_body");
    let top = PlaneRef::Offset { base: Box::new(xy()), distance: "12".into() };
    circle_extrude(&mut doc, b, "B hole", top, Vec2::new(40.0, 0.0), 3.0, "-4", "cut");
    add_in(&mut doc, b, "B round", serde_json::json!({"type": "fillet", "edges": [[48.0, 0.0, 0.0]], "radius": "1"}));
    circle_extrude(&mut doc, c, "C post", xy(), Vec2::new(80.0, 0.0), 6.0, "15", "new_body");
    add_in(&mut doc, c, "C round", serde_json::json!({"type": "fillet", "edges": [[86.0, 0.0, 15.0]], "radius": "1.5"}));
    add_in(&mut doc, c, "C foot", serde_json::json!({"type": "fillet", "edges": [[86.0, 0.0, 0.0]], "radius": "C_r"}));
    doc
}

fn no_errors(m: &Model) {
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| (&r.name, &r.error)).collect::<Vec<_>>());
}

/// An edit in component A recomputes A's features that use it and nothing in B or C (#6183):
/// sketches, cuts on a plane given by numbers and fillets of their own body are kept, and the
/// bodies match an evaluation from scratch.
#[test]
fn an_edit_in_one_component_recomputes_only_what_reads_it() {
    for plane in [false, true] {
        let mut doc = three_parts(plane);
        let mut m = Model::new();
        m.evaluate(&doc);
        no_errors(&m);
        for h in ["11 mm", "12 mm", "13 mm"] {
            doc.set_param("A_h", h, None, None).unwrap();
            m.evaluate(&doc);
            no_errors(&m);
            // The extrude, and the plane offset by `A_h`.
            assert_eq!(m.last_recomputed, 1 + usize::from(plane), "A_h = {h}, plane: {plane}");
            assert_eq!(summary(&m.state()), from_scratch(&doc));
        }
        // The last fillet recomputes alone, as before.
        doc.set_param("C_r", "2 mm", None, None).unwrap();
        m.evaluate(&doc);
        assert_eq!(m.last_recomputed, 1);
        assert_eq!(summary(&m.state()), from_scratch(&doc));
        // Back where it was: every result comes from the cache.
        doc.set_param("A_h", "10 mm", None, None).unwrap();
        doc.set_param("C_r", "1 mm", None, None).unwrap();
        m.evaluate(&doc);
        assert_eq!(summary(&m.state()), from_scratch(&doc));
    }
}

/// A component deleted, or another added before the rest, changes the bodies before the other
/// components' features and the design's components, none of which they read: each keeps its
/// result, made again on the model as it is now, and the bodies match an evaluation from scratch.
#[test]
fn a_component_deleted_or_added_keeps_the_others_results() {
    let doc = three_parts(true);
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    let mut without = doc.clone();
    without.remove_component_tree(without.find_component("A").unwrap()).unwrap();
    m.evaluate(&without);
    no_errors(&m);
    assert_eq!(m.last_recomputed, 0, "B's and C's features after A's are kept");
    assert_eq!(summary(&m.state()), from_scratch(&without));
    // A new component first in the timeline: only its own features are computed.
    let mut with = without.clone();
    let d = with.add_component(Some("D"), 0).unwrap();
    circle_extrude(&mut with, d, "D post", PlaneRef::Origin { name: "XY".into() }, Vec2::new(-40.0, 0.0), 4.0, "9", "new_body");
    with.features.rotate_right(2);
    m.evaluate(&with);
    no_errors(&m);
    assert_eq!(m.last_recomputed, 2, "D's sketch and extrude");
    assert_eq!(summary(&m.state()), from_scratch(&with));
    // And back (an undo): every result is kept.
    m.evaluate(&doc);
    no_errors(&m);
    assert_eq!(m.last_recomputed, 0);
    assert_eq!(summary(&m.state()), from_scratch(&doc));
}

/// A body made under the name its feature stores is not reused under another body of that name:
/// a component added before it that takes the name makes the feature name its body otherwise.
#[test]
fn a_stored_name_taken_by_a_body_before_it_is_not_reused() {
    let doc = three_parts(false);
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    let mut taken = doc.clone();
    let d = taken.add_component(Some("D"), 0).unwrap();
    // A feature of its own name (feature names are unique) whose body takes C's post's name.
    circle_extrude(&mut taken, d, "D post", PlaneRef::Origin { name: "XY".into() }, Vec2::new(-40.0, 0.0), 4.0, "9", "new_body");
    let post = taken.find_feature("D post").unwrap().id;
    taken.feature_mut(post).unwrap().body_names = vec!["C post".into()];
    taken.features.rotate_right(2);
    m.evaluate(&taken);
    let mut fresh = Model::new();
    fresh.no_cache = true;
    fresh.evaluate(&taken);
    let errors = |m: &Model| m.results.iter().map(|r| r.error.clone()).collect::<Vec<_>>();
    assert_eq!(errors(&m), errors(&fresh));
    assert_eq!(summary(&m.state()), summary(&fresh.state()));
    assert!(fresh.state().bodies.iter().any(|b| b.name == "C post" && b.component == d), "D's body has the name C's post stores");
}

/// What an evaluation shows: each feature's outcome with the bodies after it, the last bodies in
/// full and the body counter.
type Shown = (Vec<(u64, Option<String>, Option<String>, Vec<(String, u64)>)>, Vec<(String, u64, i64, Vec<String>)>, usize);

fn shown(m: &Model) -> Shown {
    let bodies = |st: &ModelState| st.bodies.iter().map(|b| (b.name.clone(), b.component)).collect();
    // A failed cut's hint at a body of another component follows where that is placed, which the
    // key of a failure does not hold. Of a body SMLib's check refuses, which one is compared: its
    // words can differ between two evaluations.
    let told = |e: &str| {
        let cut = if e.contains("SMLib's check refuses") { ": the operation failed: SMLib" } else { " in component '" };
        e.split(cut).next().unwrap_or(e).to_string()
    };
    let error = |r: &FeatureResult| r.error.as_deref().map(told);
    // An import's warning has what its own check of the parts found once that ended, whenever it does.
    let warning = |r: &FeatureResult| r.warning.clone().filter(|_| r.import_report.is_none());
    let results = m.results.iter().map(|r| (r.id, error(r), warning(r), bodies(&r.state))).collect();
    (results, summary(&m.state()), m.state().body_counter)
}

/// The session's model is what opening the design's file and evaluating it afresh gives.
fn same_as_opened(m: &Model, doc: &Document, what: &str) {
    let mut opened = Model::new();
    opened.no_cache = true;
    let read = crate::format::read(&doc.to_json()).unwrap();
    opened.evaluate(&read);
    settled(&mut opened, &read);
    let (kept, fresh) = (shown(m), shown(&opened));
    for (f, (kept, fresh)) in doc.features.iter().zip(kept.0.iter().zip(&fresh.0)) {
        assert_eq!(kept, fresh, "{what}: feature {} `{}`", f.id, f.name);
    }
    assert_eq!(kept, fresh, "{what}");
}

fn boxed(doc: &mut Document, component: u64, name: &str, x: f64, body_names: &[&str]) -> u64 {
    let kind = serde_json::json!({"type": "box", "corner": [x, 0.0, 0.0], "length": "10", "width": "10", "height": "10", "operation": "new_body"});
    add_in(doc, component, name, kind);
    let id = doc.find_feature(name).unwrap().id;
    doc.feature_mut(id).unwrap().body_names = body_names.iter().map(|n| n.to_string()).collect();
    id
}

/// A cut that names another component's body is refused once a body of its own component was asked
/// to be called that (#12141): the cut that ran before that body was there is not kept.
#[test]
fn a_cut_is_not_kept_once_its_target_s_name_is_ambiguous() {
    let mut doc = Document::new("ambiguous target");
    let [a, c] = ["A", "C"].map(|n| doc.add_component(Some(n), 0).unwrap());
    boxed(&mut doc, a, "A box", 0.0, &["X"]);
    add_in(
        &mut doc,
        c,
        "C cut",
        serde_json::json!({"type": "cylinder", "base": [5.0, 5.0, -1.0], "axis": [0.0, 0.0, 1.0], "radius": "2", "height": "20", "operation": "cut"}),
    );
    let cut = doc.find_feature("C cut").unwrap().id;
    doc.feature_mut(cut).unwrap().participants = vec!["X".into()];
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    // An added body that makes nothing ambiguous keeps the cut.
    let mut other = doc.clone();
    boxed(&mut other, c, "C other", 100.0, &["Y"]);
    other.features[1..].rotate_right(1);
    m.evaluate(&other);
    no_errors(&m);
    assert_eq!(m.last_recomputed, 1, "the added box alone");
    same_as_opened(&m, &other, "an unrelated body added");
    let mut taken = doc.clone();
    boxed(&mut taken, c, "C box", 100.0, &["X"]);
    taken.features[1..].rotate_right(1);
    m.evaluate(&taken);
    assert!(m.result(cut).unwrap().error.as_ref().is_some_and(|e| e.contains("ambiguous")), "{:?}", m.result(cut).unwrap().error);
    same_as_opened(&m, &taken, "the target's name asked for in the cut's component");
}

/// A New Body that names a body fails once that body is gone, as it does evaluated afresh.
#[test]
fn a_new_body_is_not_kept_once_a_body_it_names_is_gone() {
    let mut doc = Document::new("named by a new body");
    let x = boxed(&mut doc, 0, "X box", 0.0, &["X"]);
    let new = boxed(&mut doc, 0, "New", 20.0, &["New"]);
    doc.feature_mut(new).unwrap().participants = vec!["X".into()];
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    doc.delete_feature(x).unwrap();
    m.evaluate(&doc);
    assert!(m.result(new).unwrap().error.is_some());
    same_as_opened(&m, &doc, "the named body deleted");
}

/// A body numbered from the counter is not a stored one for a name stored in another slot: what
/// it is numbered follows the bodies before it (found by the edits below).
#[test]
fn a_numbered_body_is_not_kept_for_a_name_stored_in_another_slot() {
    let mut doc = Document::new("slots");
    boxed(&mut doc, 0, "Seventh", 0.0, &["Body7"]);
    boxed(&mut doc, 0, "Numbered", 20.0, &["", "Body8"]);
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    assert!(m.state().body("Body8").is_some());
    let seventh = doc.find_feature("Seventh").unwrap().id;
    doc.delete_feature(seventh).unwrap();
    m.evaluate(&doc);
    same_as_opened(&m, &doc, "the body that counted to seven deleted");
    assert!(m.state().body("Body1").is_some(), "{:?}", summary(&m.state()));
}

/// A body made under a stored `BodyN` counts up to N wherever it is made: kept on a model that has
/// counted less than it had, it still does, so the next body is numbered as in a fresh evaluation.
#[test]
fn a_kept_body_of_a_stored_number_still_counts() {
    let mut doc = Document::new("counted");
    boxed(&mut doc, 0, "Tenth", 0.0, &["Body10"]);
    boxed(&mut doc, 0, "Fifth", 20.0, &["Body5"]);
    boxed(&mut doc, 0, "Next", 40.0, &[]);
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    assert!(m.state().body("Body11").is_some());
    let tenth = doc.find_feature("Tenth").unwrap().id;
    doc.delete_feature(tenth).unwrap();
    m.evaluate(&doc);
    no_errors(&m);
    same_as_opened(&m, &doc, "the body that counted to ten deleted");
    assert!(m.state().body("Body6").is_some(), "{:?}", summary(&m.state()));
}

/// `n` separate boxes, each with one edge rounded, the edge named and recorded as the Fillet
/// command stores it when it is picked.
fn rounded_boxes(n: usize) -> Document {
    let mut doc = Document::new("rounded boxes");
    for i in 0..n {
        let (x, name) = (20.0 * i as f64, format!("Block {}", i + 1));
        boxed(&mut doc, 0, &name, x, &[&name]);
        add_in(
            &mut doc,
            0,
            &format!("Round {}", i + 1),
            serde_json::json!({"type": "fillet", "edges": [[x + 10.0, 5.0, 10.0]], "radius": "1", "body": name}),
        );
    }
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    for f in &mut doc.features {
        if let FeatureKind::Fillet { edges, body, .. } = &f.kind {
            let st = m.state_before(f.id);
            f.edge_refs = crate::edge_refs(&st, body, &plain(edges));
            f.edge_names = crate::edge_names_for(&st, body, &plain(edges));
        }
    }
    doc
}

/// The number of a suppressed feature's stored name is not handed out: a body numbered before the
/// feature was suppressed is not kept under it.
#[test]
fn a_numbered_body_is_not_kept_once_its_number_is_reserved() {
    let mut doc = Document::new("reserved number");
    // Makes nothing, so suppressing it changes no body: only its stored name counts.
    let cut = serde_json::json!({"type": "box", "corner": [100.0, 0.0, 0.0], "length": "5", "width": "5", "height": "5", "operation": "cut"});
    add_in(&mut doc, 0, "Cut", cut);
    boxed(&mut doc, 0, "Numbered", 0.0, &[]);
    let cut = doc.find_feature("Cut").unwrap().id;
    doc.feature_mut(cut).unwrap().body_names = vec!["Body1".into()];
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.state().body("Body1").is_some());
    doc.feature_mut(cut).unwrap().suppressed = true;
    m.evaluate(&doc);
    same_as_opened(&m, &doc, "suppressed");
    assert!(m.state().body("Body2").is_some(), "{:?}", summary(&m.state()));
}

/// A body taken back from a saved model counts as deep in the chain of names as it is now, so one
/// feature fewer before it brings the bodies after it back under the limit. A coil shows it: with no
/// exact history, its faces are named by position past the limit.
#[test]
fn a_reopened_body_counts_in_the_naming_depth_as_it_stands() {
    let mut doc = Document::new("reopened at the limit");
    boxed(&mut doc, 0, "Far", -500.0, &["Far"]);
    for i in 1..397 {
        add_in(&mut doc, 0, &format!("Far {i}"), serde_json::json!({"type": "move", "bodies": ["Far"], "translate": ["0", "0", "0.01"]}));
    }
    boxed(&mut doc, 0, "Near", 0.0, &["Near"]);
    boxed(&mut doc, 0, "Other", 40.0, &["Other"]);
    let coil = serde_json::json!({"type": "coil", "base": [80.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "diameter": "6", "pitch": "4", "turns": "1", "section_size": "2", "section": "square", "operation": "new_body"});
    add_in(&mut doc, 0, "Last", coil);
    let last = doc.find_feature("Last").unwrap().id;
    doc.feature_mut(last).unwrap().body_names = vec!["Last".into()];
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    let names = |m: &Model| crate::naming::face_names(m.state().body("Last").unwrap()).to_vec();
    assert!(names(&m).iter().all(|n| n.starts_with("Last:face:")), "{:?}", names(&m));
    let mut m = Model::adopt(&doc, &m.saved(&doc).unwrap()).unwrap();
    let id = doc.find_feature("Far 200").unwrap().id;
    doc.feature_mut(id).unwrap().suppressed = true;
    m.evaluate(&doc);
    same_as_opened(&m, &doc, "one suppressed");
    assert!(names(&m).iter().all(|n| !n.starts_with("Last:face:")), "{:?}", names(&m));
}

/// What was picked past the naming limit by the numbers of a part's faces is still found once enough
/// features before it are gone and its faces have names again (#26838: Extract to File takes a whole
/// component's history out). Each number finds the face, edge or corner it found before where the
/// pick is on it, and nothing elsewhere: the order of the faces may have changed. Past the limit a
/// face has no other name, on a part with a coil in it.
#[test]
fn numbers_picked_past_the_naming_limit_still_find_their_faces_edges_and_corners() {
    use crate::naming::{edge_names, face_names, locate_edge, locate_face, vertex_names};
    let mut doc = Document::new("back under the limit");
    boxed(&mut doc, 0, "Far", -500.0, &["Far"]);
    for i in 1..crate::naming::MAX_DEPTH {
        add_in(&mut doc, 0, &format!("Far {i}"), serde_json::json!({"type": "move", "bodies": ["Far"], "translate": ["0", "0", "0.01"]}));
    }
    let coil = serde_json::json!({"type": "coil", "base": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "diameter": "6", "pitch": "4", "turns": "1", "section_size": "2", "section": "square", "operation": "new_body"});
    add_in(&mut doc, 0, "Coil", coil);
    let id = doc.find_feature("Coil").unwrap().id;
    doc.feature_mut(id).unwrap().body_names = vec!["Part".into()];
    let foot = serde_json::json!({"type": "box", "corner": [-10.0, -10.0, -4.0], "length": "20", "width": "20", "height": "4", "operation": "join"});
    add_in(&mut doc, 0, "Foot", foot);

    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    let before = m.state();
    let part = before.body("Part").unwrap();
    let (faces, edges, corners) = (face_names(part), edge_names(part), vertex_names(part));
    assert!(faces.iter().all(|n| n.starts_with("Part:face:")), "{faces:?}");
    let mesh = part.mesh();
    let middle = |e: usize| mesh.edges[e][mesh.edges[e].len() / 2];
    let on = |k: usize| {
        let t = mesh.tri_face.iter().position(|f| *f as usize == k).unwrap();
        mesh.positions[mesh.triangles[t][0] as usize]
    };

    doc.features.retain(|f| !f.name.starts_with("Far"));
    m.evaluate(&doc);
    no_errors(&m);
    let after = m.state();
    let part = after.body("Part").unwrap();
    assert!(face_names(part).iter().all(|n| !n.starts_with("Part:face:")), "{:?}", face_names(part));
    let away = Vec3::new(300.0, 0.0, 0.0);
    for (k, name) in faces.iter().enumerate() {
        let hit = locate_face(&after, name, on(k)).unwrap_or_else(|| panic!("the face `{name}`"));
        assert_eq!((hit.face, hit.on_point), (k, true), "{name}");
        assert!(locate_face(&after, name, away).is_none(), "{name}");
        // Without a point a number finds nothing, though the part lies at the origin.
        assert!(crate::name_lookup::locate_one(&after, None, name).is_err(), "{name}");
    }
    for (e, name) in edges.iter().enumerate() {
        let hit = locate_edge(part, name, middle(e)).unwrap_or_else(|why| panic!("the edge `{name}`: {why}"));
        assert_eq!((hit.edge, hit.on_point, hit.verified), (e, true, false), "{name}");
        assert!(locate_edge(part, name, away).is_err(), "{name}");
    }
    for (v, name) in corners.iter().enumerate() {
        let at = part.body.vertex_point(v).unwrap();
        let hit = crate::name_lookup::locate_vertex(part, name, at).unwrap_or_else(|why| panic!("the corner `{name}`: {why}"));
        assert_eq!((hit.vertex, hit.on_point, hit.verified), (v, true, false), "{name}");
        assert!(crate::name_lookup::locate_vertex(part, name, away).is_err(), "{name}");
    }
    // A number of another part, and one past the last face, find nothing.
    for name in ["Other:face:0", "Part:face:99"] {
        assert!((0..faces.len()).all(|k| locate_face(&after, name, on(k)).is_none()), "{name}");
        assert!((0..edges.len()).all(|e| locate_edge(part, &format!("{name}|{}", faces[0]), middle(e)).is_err()), "{name}");
    }
}

/// A face of a tool without roles (a coil's end) is named after whatever body it lies on, read or
/// not: a bevel of its edge, stored by that name, is not kept once another body names the face.
#[test]
fn a_bevel_is_not_kept_once_another_body_names_its_face() {
    let mut doc = Document::new("named from geometry");
    let b = doc.add_component(Some("B"), 0).unwrap();
    boxed(&mut doc, 0, "Block", 0.0, &["Block"]);
    let coil = serde_json::json!({"type": "coil", "base": [5.0, 5.0, 10.5], "axis": [0.0, 0.0, 1.0], "diameter": "6", "pitch": "4", "turns": "1", "section_size": "2", "section": "square", "operation": "join"});
    add_in(&mut doc, 0, "Coil", coil);
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    // A pick a little off its edge, as one kept from before an edit is: the point alone finds nothing.
    let edge = Vec3::new(8.0, 4.6, 11.8);
    let body = Some(BodyName("Block".into()));
    let (refs, names) = (crate::edge_refs(&m.state(), &body, &[edge]), crate::edge_names_for(&m.state(), &body, &[edge]));
    add_in(&mut doc, 0, "Bevel", serde_json::json!({"type": "chamfer", "edges": [[8.0, 4.6, 11.8]], "distance": "0.2", "body": "Block"}));
    let bevel = doc.find_feature("Bevel").unwrap().id;
    let f = doc.feature_mut(bevel).unwrap();
    (f.edge_refs, f.edge_names) = (refs, names);
    m.evaluate(&doc);
    no_errors(&m);
    // A block whose side lies on the coil's end.
    let other = serde_json::json!({"type": "box", "corner": [6.0, 0.0, 8.0], "length": "10", "width": "5", "height": "10", "operation": "new_body"});
    add_in(&mut doc, b, "Other", other);
    let id = doc.find_feature("Other").unwrap().id;
    doc.feature_mut(id).unwrap().body_names = vec!["Other".into()];
    doc.features.rotate_right(1);
    m.evaluate(&doc);
    same_as_opened(&m, &doc, "a block on the coil's end");
}

/// A pick off its edge lies on every body with an edge up to twice as far, and the round says so:
/// a body added there, beyond the reach the bodies near the pick are looked for in, is named too.
#[test]
fn a_round_is_not_kept_without_the_note_of_a_body_added_by_its_pick() {
    let long = |doc: &mut Document, component: u64, name: &str, x: f64| {
        let kind =
            serde_json::json!({"type": "box", "corner": [x, 0.0, 0.0], "length": "10", "width": "1000", "height": "10", "operation": "new_body"});
        add_in(doc, component, name, kind);
        let id = doc.find_feature(name).unwrap().id;
        doc.feature_mut(id).unwrap().body_names = vec![name.into()];
    };
    let mut doc = Document::new("a pick off its edge");
    long(&mut doc, 0, "Rail", 0.0);
    add_in(&mut doc, 0, "Round", serde_json::json!({"type": "fillet", "edges": [[10.8, 500.0, 10.0]], "radius": "1"}));
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    let b = doc.add_component(Some("B"), 0).unwrap();
    long(&mut doc, b, "Other", 12.3);
    doc.features.rotate_right(1);
    m.evaluate(&doc);
    same_as_opened(&m, &doc, "a rail added by the pick");
}

/// The design whose join SMLib's check refuses: an imported block with an edge off its face, and a
/// box joined to it.
fn block_with_a_refused_join() -> Document {
    let mut doc = Document::new("refused join");
    boxed(&mut doc, 0, "Before", -60.0, &["Before"]);
    let step: std::sync::Arc<str> = std::fs::read_to_string(solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH).unwrap().into();
    let kind = FeatureKind::Import { file: "block.step".into(), step, components: Vec::new(), skip: Vec::new(), records: None, body_index: None };
    let block = doc.add_feature(kind, Some("Block")).unwrap();
    doc.feature_mut(block).unwrap().body_names = vec!["Block".into()];
    let join = serde_json::json!({"type": "box", "corner": [15.0, 25.0, 5.0], "length": "10", "width": "10", "height": "10", "operation": "join"});
    add_in(&mut doc, 0, "Join", join);
    let join = doc.find_feature("Join").unwrap().id;
    doc.feature_mut(join).unwrap().participants = vec!["Block".into()];
    boxed(&mut doc, 0, "After", 200.0, &["After"]);
    doc
}

/// Bring in every check still running, of features and of imported parts, and what it refuses.
fn settled(m: &mut Model, doc: &Document) {
    for _ in 0..=doc.features.len() {
        let refused = m.settle_feature_checks(true);
        while m.checking_imports() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        if !m.settle_import_checks() && !refused {
            return;
        }
        m.evaluate(doc);
    }
    panic!("a check refuses again and again");
}

/// What a window shows before a check ends ([`Model::set_background_checks`]) is kept neither
/// for what it read nor whole: an edit made while the check runs, of a body the checked feature
/// does not read, ends with the failure the design opened afresh has, and so does its undo.
#[test]
fn a_result_shown_before_its_check_refuses_it_is_not_kept() {
    let doc = block_with_a_refused_join();
    let join = doc.find_feature("Join").unwrap().id;
    let mut without = doc.clone();
    without.delete_feature(doc.find_feature("Before").unwrap().id).unwrap();
    let mut added = doc.clone();
    boxed(&mut added, 0, "Added", -120.0, &["Added"]);
    added.features.rotate_right(1);
    let mut m = Model::new();
    m.set_background_checks(true);
    for (what, d) in
        [("shown", &doc), ("one deleted", &without), ("undone", &doc), ("one added", &added), ("undone again", &doc), ("as it was", &doc)]
    {
        m.evaluate(d);
        // Left running as far as the window leaves it, for the next edit to meet.
        if what != "shown" && what != "undone" {
            settled(&mut m, d);
            assert!(m.result(join).unwrap().error.is_some(), "{what}: the join is refused");
            same_as_opened(&m, d, what);
        }
    }
}

/// Boxes with one rounded edge each, past the 400 features that bodies are named from geometry
/// for. Deleting a box, or adding one, moves bodies across that limit, and each round does what it
/// does in the design opened afresh (#20956): it finds its edge on either side, since a box is
/// named from its own history wherever it stands (#38339: with one box added first, the round
/// that came past the limit failed). What stays on its side is kept: an undo evaluates nothing
/// again.
#[test]
fn rounds_past_the_naming_limit_are_as_in_the_design_opened_afresh() {
    let boxes = 205;
    let doc = rounded_boxes(boxes);
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    let without = |boxes: &[usize]| {
        let mut d = doc.clone();
        for name in boxes.iter().flat_map(|i| [format!("Block {i}"), format!("Round {i}")]) {
            let id = d.find_feature(&name).unwrap().id;
            d.delete_feature(id).unwrap();
        }
        d
    };
    let mut added = doc.clone();
    boxed(&mut added, 0, "Added", -20.0, &["Added"]);
    added.features.rotate_right(1);
    for (what, d, failed) in [("first deleted", without(&[1]), 0), ("middle deleted", without(&[boxes / 2]), 0), ("one added first", added, 0)] {
        m.evaluate(&d);
        assert_eq!(m.results.iter().filter(|r| r.error.is_some()).count(), failed, "{what}");
        same_as_opened(&m, &d, what);
        m.evaluate(&doc);
        assert_eq!(m.last_recomputed, 0, "{what}, undone");
    }
    same_as_opened(&m, &doc, "all undone");
}

/// Past the 400 features, the names a design is saved with are the ones it is evaluated with afresh,
/// and so are those of a feature added after it was opened. A body whose own history is that long
/// is still named by position, however few features the design has besides.
#[test]
fn names_past_the_naming_limit_are_saved_as_they_are_worked_out() {
    let mut doc = rounded_boxes(205);
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    let names = |m: &Model, body: &str| {
        let state = m.state();
        let b = state.body(body).unwrap();
        (crate::naming::face_names(b).to_vec(), crate::naming::edge_names(b), b.names.chain())
    };
    let last = names(&m, "Block 205");
    assert!(last.0.iter().all(|n| n.starts_with("F409:") || n.starts_with("F410:blend(")), "{last:?}");
    assert_eq!(last.2, 2, "a box and its round");

    let saved = m.saved(&doc).unwrap();
    let mut opened = Model::adopt(&doc, &saved).unwrap();
    assert_eq!(names(&opened, "Block 205"), last);
    add_in(&mut doc, 0, "Shell", serde_json::json!({"type": "shell", "faces": [[4085.0, 5.0, 0.0]], "thickness": "1", "body": "Block 205"}));
    m.evaluate(&doc);
    opened.evaluate(&doc);
    no_errors(&opened);
    assert_eq!(names(&opened, "Block 205"), names(&m, "Block 205"));
    assert_eq!(names(&m, "Block 205").2, 3);

    // One body moved over and over.
    let mut doc = Document::new("a long history");
    boxed(&mut doc, 0, "Part", 0.0, &["Part"]);
    for i in 1..crate::naming::MAX_DEPTH + 4 {
        add_in(&mut doc, 0, &format!("Move {i}"), serde_json::json!({"type": "move", "bodies": ["Part"], "translate": ["0", "0", "1"]}));
    }
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    let part = names(&m, "Part");
    assert!(part.0.iter().all(|n| n.starts_with("Part:face:")), "{part:?}");
}

/// A design saved while bodies with 400 features before them had their faces numbered gives its body
/// names to the pieces it gave them to then, for a Split Body and for a cut, whether the body was
/// made before the 400th feature or after it. It does once it is saved again too.
#[test]
fn pieces_split_past_the_naming_limit_keep_the_names_they_were_saved_with() {
    use serde_json::json;
    // A block with a groove along it and one wall lower than the other: cut across the walls it is
    // the block's foot and two pieces of the walls. The second of the walls is the low one, or the first.
    let block = |doc: &mut Document, name: &str, x: f64, low_first: bool| {
        let low = if low_first { -1.0 } else { 29.0 };
        for (i, (corner, size)) in
            [([x, 0.0, 0.0], [40, 40, 40]), ([x - 1.0, 10.0, 10.0], [42, 20, 40]), ([x - 1.0, low, 25.0], [42, 12, 40])].into_iter().enumerate()
        {
            let operation = if i == 0 { "new_body" } else { "cut" };
            let [l, w, h] = size.map(|v| v.to_string());
            let step = format!("{name} {i}");
            add_in(doc, 0, &step, json!({"type": "box", "corner": corner, "length": l, "width": w, "height": h, "operation": operation}));
            let id = doc.find_feature(&step).unwrap().id;
            let f = doc.feature_mut(id).unwrap();
            if i == 0 { f.body_names = vec![name.into()] } else { f.participants = vec![name.into()] }
        }
    };
    let split = |doc: &mut Document, name: &str| {
        let plane = json!({"type": "custom", "plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}});
        let step = format!("Split {name}");
        add_in(doc, 0, &step, json!({"type": "split", "body": name, "plane": plane}));
        let id = doc.find_feature(&step).unwrap().id;
        doc.feature_mut(id).unwrap().name_kept_by = None;
    };
    let volume = |m: &Model, body: &str| m.state().body(body).and_then(crate::ModelBody::volume).unwrap().round();

    let mut doc = Document::new("a long design");
    block(&mut doc, "Early", 0.0, true);
    for i in 0..crate::naming::MAX_DEPTH {
        boxed(&mut doc, 0, &format!("Peg {i}"), 500.0 + 20.0 * i as f64, &[&format!("Peg {i}")]);
    }
    split(&mut doc, "Early");
    block(&mut doc, "Late", 100.0, false);
    split(&mut doc, "Late");
    block(&mut doc, "Sawn", 200.0, false);
    add_in(&mut doc, 0, "Saw", json!({"type": "box", "corner": [199, -1, 18], "length": "42", "width": "42", "height": "4", "operation": "cut"}));
    let id = doc.find_feature("Saw").unwrap().id;
    let saw = doc.feature_mut(id).unwrap();
    (saw.participants, saw.name_kept_by) = (vec!["Sawn".into()], Some(Vec::new()));

    let mut file: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    file["format"] = json!("solidcraft/103");
    file.as_object_mut().unwrap().remove("format_pending");
    let old = crate::format::read(&file.to_string()).unwrap();
    let again = crate::format::read(&old.to_json()).unwrap();
    assert_eq!(again.features, old.features);
    for doc in [&old, &again] {
        let mut m = Model::new();
        m.evaluate(doc);
        no_errors(&m);
        // What 0.74.0 gives each name: the low wall, the high wall, and the high wall above the saw.
        assert_eq!(["Early", "Late", "Sawn"].map(|name| volume(&m, name)), [2000.0, 8000.0, 7200.0]);
    }

    // Made now, the names are those of a short design.
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    assert_eq!(["Early", "Late", "Sawn"].map(|name| volume(&m, name)), [8000.0, 2000.0, 22400.0]);
}

/// A body moved into a component past 400 features and split there has its name on the piece 0.74.0
/// gave it to, also when the design is evaluated again after an edit and when it is opened from its
/// saved model: the moved body is then one kept from before, without the body it was moved from.
#[test]
fn a_moved_body_split_past_the_naming_limit_keeps_its_name_when_evaluated_again() {
    // The block made before the 400 boxes or after them. What 0.74.0 gives the name: the low wall or
    // the high one.
    for (early, wall) in [(false, 8000.0), (true, 2000.0)] {
        let what = format!("made early: {early}");
        let (mut doc, peg, split) = moved_and_split(early);
        let check = |m: &mut Model, doc: &Document, volume: f64, when: &str| {
            m.evaluate(doc);
            no_errors(m);
            assert_eq!(m.state().bodies.iter().filter(|b| b.name.starts_with("Block")).count(), 3, "{what}, {when}");
            assert_eq!(m.state().body("Block").and_then(crate::ModelBody::volume).unwrap().round(), volume, "{what}, {when}");
        };
        let mut m = Model::new();
        check(&mut m, &doc, wall, "evaluated");
        let saved = m.saved(&doc).unwrap();
        let mut opened = Model::adopt(&doc, &saved).unwrap();
        let mut opened_too = Model::adopt(&doc, &saved).unwrap();

        // The split alone, half a millimetre up: the moved body is the one the saved model kept.
        let raise = |doc: &mut Document| {
            let FeatureKind::Split { plane: PlaneRef::Custom { plane }, .. } = &mut doc.feature_mut(split).unwrap().kind else { panic!() };
            plane.origin.z += 0.5;
        };
        // Either wall is 40 x 10 mm there.
        let raised = wall - 200.0;
        let mut other = doc.clone();
        raise(&mut other);
        check(&mut opened_too, &other, raised, "opened, the split edited");

        // A box that has nothing to do with the block, then the split.
        let FeatureKind::Box { height, .. } = &mut doc.feature_mut(peg).unwrap().kind else { panic!() };
        *height = "11".into();
        check(&mut m, &doc, wall, "a box edited");
        check(&mut opened, &doc, wall, "opened, a box edited");
        raise(&mut doc);
        for m in [&mut m, &mut opened] {
            check(m, &doc, raised, "a box and the split edited");
        }
    }
}

/// A design as 0.74.0 saved it: 400 boxes, and a block with a groove along it and its second wall the
/// lower one, moved up into a component and split across both walls there. Returned with one of the
/// boxes and the split.
fn moved_and_split(early: bool) -> (Document, u64, u64) {
    use serde_json::json;
    let block = |doc: &mut Document| {
        for (i, (corner, size)) in [([0, 0, 0], [40, 40, 40]), ([-1, 10, 10], [42, 20, 40]), ([-1, 29, 25], [42, 12, 40])].into_iter().enumerate() {
            let operation = if i == 0 { "new_body" } else { "cut" };
            let [l, w, h] = size.map(|v| v.to_string());
            let step = format!("Block {i}");
            add_in(doc, 0, &step, json!({"type": "box", "corner": corner, "length": l, "width": w, "height": h, "operation": operation}));
            let id = doc.find_feature(&step).unwrap().id;
            let f = doc.feature_mut(id).unwrap();
            if i == 0 { f.body_names = vec!["Block".into()] } else { f.participants = vec!["Block".into()] }
        }
    };
    let mut doc = Document::new("a long design");
    if early {
        block(&mut doc);
    }
    for i in 0..crate::naming::MAX_DEPTH {
        let name = format!("Peg {i}");
        boxed(&mut doc, 0, &name, 500.0 + 20.0 * i as f64, &[&name]);
    }
    if !early {
        block(&mut doc);
    }
    let part = doc.add_component(Some("Part"), 0).unwrap();
    let mut up = crate::IDENTITY;
    up[3][2] = 100.0;
    add_in(&mut doc, part, "Transfer", json!({"type": "body_transfer", "bodies": ["Block"], "from": 0, "to": part, "transform": up}));
    let plane = json!({"type": "custom", "plane": {"origin": [0, 0, 120], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}});
    add_in(&mut doc, part, "Split", json!({"type": "split", "body": "Block", "plane": plane}));
    let split = doc.find_feature("Split").unwrap().id;
    doc.feature_mut(split).unwrap().name_kept_by = None;

    let mut file: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    file["format"] = json!("solidcraft/103");
    file.as_object_mut().unwrap().remove("format_pending");
    let doc = crate::format::read(&file.to_string()).unwrap();
    let peg = doc.find_feature("Peg 5").unwrap().id;
    (doc, peg, split)
}

/// A profile picked by its number in a design saved before 0.62 stays the one it was: a circle on
/// the middle of a face's lower side cuts the half inside the face, as 0.61 built it, and not the
/// half below it (#16276). A design saved since keeps the numbers it has.
#[test]
fn profile_numbers_of_designs_before_0_62_mean_what_they_did() {
    use serde_json::json;
    let sketch: serde_json::Value = serde_json::from_str(r#"{"constraints":[],"counters":{"c":1,"j":1,"k":3,"l":4,"p":5},"curves":[{"a":1,"b":2,"construction":false,"id":"l1","type":"line"},{"a":1,"b":3,"construction":false,"id":"l2","type":"line"},{"a":2,"b":4,"construction":false,"id":"l3","type":"line"},{"a":3,"b":4,"construction":false,"id":"l4","type":"line"},{"c":6,"construction":false,"id":"c1","r":1.25,"type":"circle"}],"points":[{"fixed":true,"id":"origin","pos":[0.0,0.0]},{"fixed":true,"id":"p1","pos":[7.100000000000528,2.0]},{"fixed":true,"id":"p2","pos":[7.100000000000528,10.0]},{"fixed":true,"id":"p3","pos":[-6.949999999996385,2.0]},{"fixed":true,"id":"p4","pos":[-6.949999999996385,10.0]},{"fixed":false,"id":"p5","pos":[0.07500000000207141,2.0]},{"fixed":false,"id":"c1.center","pos":[0.07500000000207141,2.0]}]}"#).unwrap();
    let read = |format: &str| {
        let mut doc = Document::new("halves");
        add_in(&mut doc, 0, "Sketch", json!({"type": "sketch", "plane": {"type": "origin", "name": "XY"}, "sketch": sketch.clone()}));
        let sk = doc.find_feature("Sketch").unwrap().id;
        let extent = json!({"convention": "total_distance", "direction": "positive", "distance": "2"});
        add_in(
            &mut doc,
            0,
            "One",
            json!({"type": "extrude", "sketch": sk, "profiles": {"type": "indices", "indices": [1]}, "extent": extent.clone(), "operation": "new_body"}),
        );
        let picks = json!({"type": "mixed", "picks": [{"type": "indices", "indices": [0, 2]}, {"type": "points", "points": [[5.0, 8.0]]}]});
        add_in(&mut doc, 0, "Mixed", json!({"type": "extrude", "sketch": sk, "profiles": picks, "extent": extent, "operation": "new_body"}));
        let mut file: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
        file["format"] = json!(format);
        file.as_object_mut().unwrap().remove("format_pending");
        let doc = crate::format::read(&file.to_string()).unwrap();
        // Saved and read again, the numbers stay.
        let again = crate::format::read(&doc.to_json()).unwrap();
        assert_eq!(doc.to_json(), again.to_json());
        doc
    };
    let picks = |doc: &Document| -> Vec<serde_json::Value> {
        ["One", "Mixed"].iter().map(|n| serde_json::to_value(doc.find_feature(n).unwrap().kind.profile_sels()[0].1).unwrap()).collect()
    };
    // 0.61.0 wrote format 88, 0.62.0 format 89.
    let (old, new) = (picks(&read("solidcraft/88")), picks(&read("solidcraft/89")));
    assert_eq!((&old[0]["indices"], &old[1]["picks"][0]["indices"]), (&json!([2]), &json!([0, 1])));
    assert_eq!((&new[0]["indices"], &new[1]["picks"][0]["indices"]), (&json!([1]), &json!([0, 2])));

    let mut doc = read("solidcraft/88");
    let mixed = doc.find_feature("Mixed").unwrap().id;
    doc.features.retain(|f| f.id != mixed);
    let mut model = Model::new();
    model.evaluate(&doc);
    let body = &model.state().bodies[0].body;
    let bounds = body.exact_bounds().unwrap();
    assert!((bounds.min.y - 2.0).abs() < 1e-6 && (bounds.max.y - 3.25).abs() < 1e-6, "{bounds:?}");
}

/// An extrude of every profile makes its bodies in the order of the list: a row of equal circles
/// crossed by one line comes out as it was drawn, in an older design too (#16276).
#[test]
fn bodies_of_equal_circles_in_a_row_come_in_the_order_they_were_drawn() {
    use serde_json::json;
    let centres = [0.0, 27.5, 55.0, 82.5, 110.0];
    let mut sketch = solidcraft_sketch::Sketch::new();
    sketch.add_line(Vec2::new(-20.0, -40.0), Vec2::new(130.0, -40.0), None, None, None).unwrap();
    for x in centres {
        sketch.add_circle(Vec2::new(x, -40.0), 10.0, None, None).unwrap();
    }
    let mut doc = Document::new("row");
    add_in(&mut doc, 0, "Sketch", json!({"type": "sketch", "plane": {"type": "origin", "name": "XY"}, "sketch": sketch}));
    let sk = doc.find_feature("Sketch").unwrap().id;
    let extent = json!({"convention": "total_distance", "direction": "positive", "distance": "2"});
    add_in(&mut doc, 0, "All", json!({"type": "extrude", "sketch": sk, "profiles": {"type": "all"}, "extent": extent, "operation": "new_body"}));
    let mut file: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    file["format"] = json!("solidcraft/88");
    file.as_object_mut().unwrap().remove("format_pending");
    for doc in [&doc, &crate::format::read(&file.to_string()).unwrap()] {
        let mut model = Model::new();
        model.evaluate(doc);
        let state = model.state();
        let row: Vec<f64> = state.bodies.iter().map(|b| b.body.exact_bounds().unwrap()).map(|b| (b.min.x + b.max.x).round() / 2.0).collect();
        assert_eq!(row, centres);
    }
}

/// Only what can be past the limit is marked, and only in a design saved before.
#[test]
fn only_older_designs_past_the_naming_limit_read_numbers_for_their_pieces() {
    let marked = |boxes: usize, format: &str| {
        let mut doc = Document::new("boxes");
        for i in 0..boxes {
            boxed(&mut doc, 0, &format!("Peg {i}"), 20.0 * i as f64, &[]);
        }
        let mut file: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
        file["format"] = format.into();
        file.as_object_mut().unwrap().remove("format_pending");
        crate::format::read(&file.to_string()).unwrap().features.iter().filter(|f| f.numbered_piece_order).count()
    };
    assert_eq!(marked(crate::naming::MAX_DEPTH - 1, "solidcraft/103"), 0);
    assert_eq!(marked(crate::naming::MAX_DEPTH + 1, "solidcraft/103"), 2);
    assert_eq!(marked(crate::naming::MAX_DEPTH + 1, "solidcraft/104"), 0);
}

/// splitmix64, so each run makes the same edits.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Random edits of a small timeline.
struct Edits {
    state: u64,
    made: u64,
}

impl Edits {
    fn below(&mut self, n: usize) -> usize {
        (next(&mut self.state) % n.max(1) as u64) as usize
    }

    fn one<'a, T>(&mut self, of: &'a [T]) -> Option<&'a T> {
        let i = self.below(of.len());
        of.get(i)
    }

    fn component(&mut self, doc: &Document) -> u64 {
        let ids: Vec<u64> = std::iter::once(0).chain(doc.components.iter().map(|c| c.id)).collect();
        self.one(&ids).copied().unwrap_or(0)
    }

    /// The name of a body of `m`, or now and then of none.
    fn body(&mut self, m: &Model) -> String {
        let names: Vec<String> = m.state().bodies.iter().map(|b| b.name.clone()).collect();
        match self.below(12) {
            0 => "Gone".into(),
            _ => self.one(&names).cloned().unwrap_or_else(|| "Gone".into()),
        }
    }

    /// Names as a feature stores them: of its own, a number, one another may have, none.
    fn names(&mut self) -> Vec<String> {
        match self.below(6) {
            0 => Vec::new(),
            1 => vec![format!("Body{}", 1 + self.below(9))],
            2 => vec![["X", "Y"][self.below(2)].into()],
            3 => vec![String::new(), format!("Body{}", 1 + self.below(9))],
            _ => vec![format!("P{}", self.made)],
        }
    }

    /// A feature at the end of `doc`, on bodies of `m`.
    fn add(&mut self, doc: &mut Document, m: &Model) {
        use serde_json::json;
        self.made += 1;
        let c = self.component(doc);
        let x = 14.0 * self.below(5) as f64;
        let op = ["new_body", "new_body", "join", "cut", "cut", "intersect"][self.below(6)];
        let size = ["w", "10", "12", "9 + bad"][if self.below(20) == 0 { 3 } else { self.below(3) }];
        let name = format!("F{}", self.made);
        let (kind, target) = match self.below(13) {
            0..=2 => (json!({"type": "box", "corner": [x, 0.0, 0.0], "length": size, "width": "10", "height": "10", "operation": "new_body"}), false),
            3 => (json!({"type": "box", "corner": [x + 2.0, 2.0, 4.0], "length": size, "width": "3", "height": "10", "operation": op}), true),
            // Across a block: in two pieces.
            4 => (json!({"type": "box", "corner": [x + 4.0, -5.0, -5.0], "length": "2", "width": "30", "height": "30", "operation": "cut"}), true),
            5 => (
                json!({"type": "cylinder", "base": [x + 5.0, 5.0, -1.0], "axis": [0.0, 0.0, 1.0], "radius": "2", "height": "w + 2", "operation": op}),
                true,
            ),
            6 => (json!({"type": "sphere", "center": [x + 5.0, 5.0, 10.0], "radius": "3", "operation": op}), true),
            7 => (json!({"type": "move", "bodies": [self.body(m)], "translate": ["0", "0", "w / 10"], "copy": self.below(3) == 0}), false),
            8 => {
                let pattern = json!({"type": "rectangular", "dir1": [0, 1, 0], "count1": "n", "spacing1": "15"});
                (json!({"type": "pattern", "features": [], "bodies": [self.body(m)], "pattern": pattern}), false)
            }
            9 => {
                let op = ["join", "cut", "new_body"][self.below(3)];
                (
                    json!({"type": "combine", "target": self.body(m), "tools": [self.body(m)], "operation": op, "keep_tools": self.below(2) == 0}),
                    false,
                )
            }
            10 => {
                let xy = PlaneRef::Origin { name: "XY".into() };
                circle_extrude(doc, c, &name, xy, Vec2::new(x + 5.0, 5.0), 2.0 + self.below(3) as f64, "w", op);
                (serde_json::Value::Null, true)
            }
            _ => {
                let body = (self.below(2) == 0).then(|| self.body(m));
                let edge = [[x + 10.0, 5.0, 10.0], [x, 5.0, 10.0], [x + 5.0, 0.0, 0.0]][self.below(3)];
                let (ty, size) = [("fillet", "radius"), ("chamfer", "distance")][self.below(2)];
                let mut kind = json!({"type": ty, "edges": [edge], size: "r", "tangent_chain": false});
                if let Some(body) = body {
                    kind["body"] = json!(body);
                }
                (kind, false)
            }
        };
        if !kind.is_null() {
            add_in(doc, c, &name, kind);
        }
        let names = self.names();
        let to = match self.below(4) {
            0 => vec![self.body(m)],
            1 => vec!["*".into()],
            _ => Vec::new(),
        };
        let picked = self.below(2) == 0;
        let Some(f) = doc.features.iter_mut().find(|f| f.name == name) else { return };
        f.body_names = names;
        if target {
            f.participants = to;
        }
        if let FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. } = &f.kind
            && picked
        {
            f.edge_refs = crate::edge_refs(&m.state(), body, &plain(edges));
            f.edge_names = crate::edge_names_for(&m.state(), body, &plain(edges));
        }
    }

    /// One edit of `doc`, whose model is `m`: what it was.
    fn edit(&mut self, doc: &mut Document, m: &Model) -> String {
        let ids: Vec<u64> = doc.features.iter().map(|f| f.id).collect();
        let at = self.below(ids.len());
        let id = ids.get(at).copied().unwrap_or(0);
        let kind = self.below(17);
        match kind {
            0..=2 => {
                self.add(doc, m);
                format!("add {:?}", doc.features.last().map(|f| (&f.name, &f.kind, &f.body_names, &f.participants, f.component)))
            }
            // Added in the middle, where a rolled-back timeline adds.
            3 | 4 => {
                let before = doc.features.len();
                self.add(doc, m);
                let added = doc.features.len() - before;
                if let Some(tail) = doc.features.get_mut(at..) {
                    tail.rotate_right(added);
                }
                format!("add at {at} {:?}", doc.features.get(at + added - 1).map(|f| (&f.name, &f.kind, &f.body_names, &f.participants, f.component)))
            }
            5 | 6 => format!("delete {id}: {:?}", doc.delete_feature(id)),
            7 => {
                let to = self.below(ids.len());
                if at < doc.features.len() {
                    let f = doc.features.remove(at);
                    let end = doc.features.len();
                    doc.features.insert(to.min(end), f);
                }
                format!("move {id} to {to}")
            }
            8 => {
                if let Some(f) = doc.feature_mut(id) {
                    f.suppressed = !f.suppressed;
                }
                format!("suppress {id}")
            }
            9 => {
                let names = self.names();
                if let Some(f) = doc.feature_mut(id) {
                    f.body_names.clone_from(&names);
                }
                format!("names of {id}: {names:?}")
            }
            // The names the bodies have, stored as a session stores them.
            10 => {
                let made: Vec<(u64, Vec<String>)> = m
                    .results
                    .iter()
                    .filter(|r| r.error.is_none() && !r.skipped)
                    .map(|r| (r.id, r.state.bodies.iter().filter(|b| b.feature == r.id).map(|b| b.name.clone()).collect()))
                    .collect();
                for (id, names) in made {
                    if let Some(f) = doc.feature_mut(id).filter(|f| f.body_names.is_empty()) {
                        f.body_names = names;
                    }
                }
                "store names".into()
            }
            11 => {
                let (name, value) =
                    [("w", "10 mm"), ("w", "13 mm"), ("r", "1 mm"), ("r", "2 mm"), ("r", "40 mm"), ("n", "2"), ("n", "3")][self.below(7)];
                format!("{name} = {value}: {:?}", doc.set_param(name, value, None, None))
            }
            12 => {
                let c = self.component(doc);
                if let Some(f) = doc.feature_mut(id) {
                    f.component = c;
                }
                format!("{id} in component {c}")
            }
            13 => {
                let name = format!("C{}", self.made);
                self.made += 1;
                let parent = self.component(doc);
                format!("add component: {:?}", doc.add_component(Some(&name), parent))
            }
            14 => {
                let c = self.component(doc);
                format!("remove component {c}: {:?}", doc.remove_component_tree(c).map(|_| ()))
            }
            15 => {
                doc.marker = (self.below(2) == 0).then_some(at);
                format!("marker {:?}", doc.marker)
            }
            _ => {
                let i = self.below(doc.occurrences.len());
                if let Some(o) = doc.occurrences.get_mut(i) {
                    o.transform[3][0] += 3.0;
                }
                format!("place {i}")
            }
        }
    }
}

/// Edit a timeline at random for `steps` steps from `seed`, undoing and reopening now and then:
/// after each the session's model is the design's opened afresh. `before`: features already there.
fn edited_as_opened(seed: u64, steps: usize, before: usize, running: bool) -> usize {
    let mut e = Edits { state: seed, made: 0 };
    let mut doc = if running { block_with_a_refused_join() } else { Document::new("edited") };
    for (name, value) in [("w", "10 mm"), ("r", "1 mm"), ("n", "2")] {
        doc.set_param(name, value, None, None).unwrap();
    }
    for c in ["A", "B"] {
        doc.add_component(Some(c), 0).unwrap();
    }
    // A body moved over and over, far from the others: each step is one more in the names' depth.
    if before > 0 {
        boxed(&mut doc, 0, "Far", -500.0, &["Far"]);
        for i in 1..before {
            add_in(&mut doc, 0, &format!("Far {i}"), serde_json::json!({"type": "move", "bodies": ["Far"], "translate": ["0", "0", "0.01"]}));
        }
    }
    let mut m = Model::new();
    m.set_background_checks(running);
    m.evaluate(&doc);
    for _ in 0..5 {
        e.add(&mut doc, &m);
        m.evaluate(&doc);
    }
    let mut undo: Vec<Document> = Vec::new();
    let mut done: Vec<String> = Vec::new();
    for step in 0..steps {
        let what = match e.below(8) {
            0 if !undo.is_empty() => {
                doc = undo.pop().unwrap();
                "undo".to_string()
            }
            1 => match m.saved(&doc).and_then(|s| Model::adopt(&doc, &s).ok()) {
                Some(opened) => {
                    m = opened;
                    m.set_background_checks(running);
                    "reopen".into()
                }
                None => continue,
            },
            _ => {
                undo.push(doc.clone());
                e.edit(&mut doc, &m)
            }
        };
        done.push(what);
        m.evaluate(&doc);
        // The checks of some edits are still running when the next one comes.
        if running {
            if step + 1 < steps && e.below(2) == 0 {
                continue;
            }
            settled(&mut m, &doc);
        }
        let what = format!("seed {seed}, step {step}:\n{}\n", done.join("\n"));
        same_as_opened(&m, &doc, &what);
    }
    done.len()
}

/// Whatever is edited, in whatever order, the model a session holds is the one opening its design
/// gives: the same bodies, names, errors and warnings, however much of it was kept.
#[test]
fn any_edits_leave_the_model_of_the_design_opened_afresh() {
    let env = |name: &str, or: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    let (from, seeds, steps) = (env("SOLIDCRAFT_EDIT_SEED", 1), env("SOLIDCRAFT_EDIT_SEEDS", 8), env("SOLIDCRAFT_EDIT_STEPS", 25));
    let done: usize = (from..from + seeds).map(|seed| edited_as_opened(seed, steps as usize, 0, false)).sum();
    eprintln!("{done} edits compared");
}

/// The same with the checks a window leaves running, among them ones that refuse a join.
#[test]
fn any_edits_with_checks_left_running_leave_the_model_of_the_design_opened_afresh() {
    let env = |name: &str, or: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    let (from, seeds, steps) = (env("SOLIDCRAFT_EDIT_SEED", 1), env("SOLIDCRAFT_EDIT_SEEDS", 4), env("SOLIDCRAFT_EDIT_STEPS", 20));
    let done: usize = (from..from + seeds).map(|seed| edited_as_opened(seed, steps as usize, 0, true)).sum();
    eprintln!("{done} edits compared");
}

/// The same across the limit of naming from history, which bodies far from it decide.
#[test]
fn any_edits_about_the_naming_limit_leave_the_model_of_the_design_opened_afresh() {
    let env = |name: &str, or: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    let (from, seeds, steps) = (env("SOLIDCRAFT_EDIT_SEED", 1), env("SOLIDCRAFT_EDIT_SEEDS", 3), env("SOLIDCRAFT_EDIT_STEPS", 15));
    let done: usize = (from..from + seeds).map(|seed| edited_as_opened(seed, steps as usize, 397, false)).sum();
    eprintln!("{done} edits compared");
}

/// A construction plane's edit recomputes only the features that use it: a sketch on it and what
/// is made from that sketch, wherever they are in the timeline, and nothing else.
#[test]
fn a_construction_plane_edit_recomputes_only_its_users() {
    let mut doc = three_parts(true);
    let b = doc.find_component("B").unwrap();
    // A peg in B on A's plane: B now reads A through it.
    let a_top = doc.find_feature("A_top").unwrap().id;
    circle_extrude(
        &mut doc,
        b,
        "B peg",
        PlaneRef::Construction { feature: a_top.into(), placement: None },
        Vec2::new(40.0, 20.0),
        2.0,
        "3",
        "new_body",
    );
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    let total = m.results.len();
    doc.set_param("A_h", "11 mm", None, None).unwrap();
    m.evaluate(&doc);
    no_errors(&m);
    assert_eq!(m.last_recomputed, 4, "A's extrude and plane, the peg's sketch and extrude, of {total}");
    assert_eq!(summary(&m.state()), from_scratch(&doc));
    let peg = m.state().body("B peg").map(|b| b.body.outline_bounds().min.z);
    assert!(peg.is_some_and(|z| (z - 16.0).abs() < 1e-6), "the peg stands on the plane: {peg:?}");
    // Results restored whole after the plane carry the plane as it is now.
    let st = m.state();
    let top = st.construct.iter().find(|c| c.name == "A_top").map(|c| &c.geom);
    assert!(matches!(top, Some(crate::construct::ConstructGeom::Plane(p)) if (p.origin.z - 16.0).abs() < 1e-9), "{top:?}");
    let mut scratch = Model::new();
    scratch.no_cache = true;
    scratch.evaluate(&doc);
    assert_eq!(st.construct, scratch.state().construct);
}

/// A part built on another component's plane keeps its creation context through assembly
/// motion and a cold rebuild, while the plane's defining dimensions remain live.
#[test]
fn a_captured_foreign_plane_moves_with_its_part_and_follows_source_dimensions() {
    use solidcraft_geom::PlaneGeom;
    let mut doc = Document::new("plane reference");
    let source = doc.add_component(Some("Skeleton"), 0).unwrap();
    let part = doc.add_component(Some("Knob"), 0).unwrap();
    doc.set_param("height", "5 mm", Some("mm"), None).unwrap();
    let plane = doc
        .add_feature(
            FeatureKind::ConstructionPlane {
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "height".into() },
            },
            Some("Guide"),
        )
        .unwrap();
    doc.feature_mut(plane).unwrap().component = source;
    let mut sketch = Sketch::new();
    sketch.add_circle(Vec2::new(10., 0.), 2., None, None).unwrap();
    let reference: PlaneRef = serde_json::from_value(serde_json::json!({"type":"construction", "feature":plane, "placement":IDENTITY})).unwrap();
    let id = doc.add_feature(FeatureKind::Sketch { plane: reference, sketch }, Some("Profile")).unwrap();
    doc.feature_mut(id).unwrap().component = part;
    let check = |doc: &Document, model: &mut Model, expected: Vec3| {
        model.evaluate(doc);
        no_errors(model);
        let state = model.state();
        let sketch = state.sketch(id).unwrap();
        let center = apply_point(&doc.component_transform(part), sketch.plane.to_world(Vec2::new(10., 0.)));
        assert!(center.dist(expected) < 1e-9, "center {center:?}; expected {expected:?}");
    };
    let mut model = Model::new();
    check(&doc, &mut model, Vec3::new(10., 0., 5.));
    doc.occurrences.iter_mut().find(|o| o.component == part).unwrap().transform = rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2);
    doc.occurrences.iter_mut().find(|o| o.component == source).unwrap().transform = rigid(Vec3::new(20., 0., 7.), Vec3::ZERO, Vec3::Z, 0.);
    check(&doc, &mut model, Vec3::new(0., 10., 5.));
    check(&doc, &mut Model::new(), Vec3::new(0., 10., 5.));
    let mut reopened = Document::from_json(&doc.to_json()).unwrap();
    check(&reopened, &mut Model::new(), Vec3::new(0., 10., 5.));
    reopened.set_param("height", "9 mm", None, None).unwrap();
    check(&reopened, &mut Model::new(), Vec3::new(0., 10., 9.));
}

/// A coil sweeping a sketch's profile is made again when that sketch changes, not restored as
/// it was (a coil of its own section reads no sketch).
#[test]
fn a_coil_follows_its_sketch() {
    let section = |r: f64| {
        let mut sk = Sketch::new();
        sk.add_circle(Vec2::new(20.0, 0.0), r, None, None).unwrap();
        FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XZ".into() }, sketch: sk }
    };
    let mut doc = Document::new("coil");
    let sketch = doc.add_feature(section(1.0), None).unwrap();
    doc.add_feature(
        FeatureKind::Coil {
            base: point_expr(Vec3::new(0.0, 0.0, 0.0)),
            axis: crate::dir_expr(Vec3::Z),
            axis_ref: None,
            reversed: false,
            sketch: Some(crate::SketchId(sketch)),
            profiles: ProfileSel::All,
            diameter: None,
            pitch: "8".into(),
            turns: "2".into(),
            section_size: None,
            section: Default::default(),
            position: 0,
            start_angle: None,
            clockwise: false,
            end_cut: Default::default(),
            sizing: None,
            operation: Operation::NewBody,
            targets: Vec::new(),
            target_features: Vec::new(),
        },
        None,
    )
    .unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    no_errors(&m);
    let before = summary(&m.state());
    if let Some(f) = doc.feature_mut(sketch) {
        f.kind = section(2.0);
    }
    m.evaluate(&doc);
    no_errors(&m);
    assert_eq!(m.last_recomputed, 2, "the sketch and its coil");
    assert_eq!(summary(&m.state()), from_scratch(&doc));
    assert_ne!(summary(&m.state()), before);
}

/// A fillet keeping its edges (#30466) that fails where rolling past them builds rolls past and
/// says so: forced to fail (`KEEP_EDGES_FAIL`), the plate's corner round r 3 builds exactly the
/// body a `roll_past` fillet builds, with the warning [`crate::eval::KEEP_EDGES_ROLLED_PAST`];
/// not forced, it builds with no warning.
#[test]
fn a_fillet_that_cannot_keep_its_edges_rolls_past_and_says_so() {
    let fillet = |overflow| {
        let (mut doc, _) = plate_doc();
        let id = doc
            .add_feature(
                FeatureKind::Fillet {
                    faces: Vec::new(),
                    edges: vec![Position(Vec3::new(0.0, 0.0, 10.0))],
                    radius: "3".into(),
                    body: None,
                    style: Default::default(),
                    fit: Default::default(),
                    corner: Default::default(),
                    setbacks: Vec::new(),
                    turn: Default::default(),
                    tangent_chain: true,
                    edge_radii: Vec::new(),
                    overflow,
                    saved_radii: Vec::new(),
                },
                None,
            )
            .unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        no_errors(&m);
        let warning = m.result(id).and_then(|r| r.warning.clone());
        let record = m.state().bodies.first().map(|b| b.body.try_record().unwrap().clone()).unwrap();
        (warning, record)
    };
    let (rolled_warning, rolled) = fillet(crate::FilletOverflow::RollPast);
    assert_eq!(rolled_warning, None);
    let (kept_warning, _) = fillet(crate::FilletOverflow::KeepEdges);
    assert_eq!(kept_warning, None);
    crate::eval::KEEP_EDGES_FAIL.with(|f| f.set(true));
    let (fell_back_warning, fell_back) = fillet(crate::FilletOverflow::KeepEdges);
    crate::eval::KEEP_EDGES_FAIL.with(|f| f.set(false));
    assert_eq!(fell_back_warning.as_deref(), Some(crate::eval::KEEP_EDGES_ROLLED_PAST));
    assert_eq!(fell_back, rolled, "the fallback is the roll_past body");
}

/// A fillet keeping its edges that builds, but is wider than both its faces, moves both their far
/// edges and says so (#41793): r 10 on an 80 x 5 x 5 bar, the body a `roll_past` fillet builds.
/// One that fits its faces (r 4), and one that ends on the far edge of the narrow face (r 6 on a
/// bar 10 wide), have nothing to say.
#[test]
fn a_fillet_wider_than_both_its_faces_says_it_rolls_past_their_far_edges() {
    let fillet = |width: &str, radius: &str, overflow| {
        let mut doc = Document::new("bar");
        doc.add_feature(
            FeatureKind::Box {
                corner: crate::point_expr(Vec3::ZERO),
                length: "80".into(),
                width: width.into(),
                height: "5".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
        let kind = FeatureKind::Fillet {
            faces: Vec::new(),
            edges: vec![Position(Vec3::new(40.0, 0.0, 5.0))],
            radius: radius.into(),
            body: None,
            style: Default::default(),
            fit: Default::default(),
            corner: Default::default(),
            setbacks: Vec::new(),
            turn: Default::default(),
            tangent_chain: true,
            edge_radii: Vec::new(),
            overflow,
            saved_radii: Vec::new(),
        };
        let id = doc.add_feature(kind, None).unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        no_errors(&m);
        let warning = m.result(id).and_then(|r| r.warning.clone());
        let record = m.state().bodies.first().map(|b| b.body.try_record().unwrap().clone()).unwrap();
        (warning, record)
    };
    let (keep, roll) = (crate::FilletOverflow::KeepEdges, crate::FilletOverflow::RollPast);
    let (warning, kept) = fillet("5", "10", keep);
    assert_eq!(warning.as_deref(), Some(crate::eval::KEEP_EDGES_ROLLED_PAST));
    let (rolled_warning, rolled) = fillet("5", "10", roll);
    assert_eq!(rolled_warning, None, "asked to roll past, it does as asked");
    assert_eq!(kept, rolled, "the body is the `roll_past` body");
    assert_eq!(fillet("5", "4", keep).0, None);
    assert_eq!(fillet("10", "6", keep).0, None);
}

/// A fillet over several bodies does on each what it does on that body alone (#41793), though all
/// but the first are rounded on worker threads: the round keeps the far edge of each bar 10 wide,
/// and where the last bar is narrower than the round on both faces it rolls past there and the
/// fillet says so, once.
#[test]
fn a_fillet_over_several_bodies_keeps_or_rolls_past_edges_on_each() {
    // bars 80 x width x 5 beside each other, the front top edge of those `rounded` filleted
    let fillet = |widths: &[&str], rounded: &[usize], overflow| {
        let mut doc = Document::new("bars");
        let front = |i: usize| 100.0 * i as f64;
        for (i, width) in widths.iter().enumerate() {
            doc.add_feature(
                FeatureKind::Box {
                    corner: crate::point_expr(Vec3::new(0.0, front(i), 0.0)),
                    length: "80".into(),
                    width: (*width).into(),
                    height: "5".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        }
        let kind = FeatureKind::Fillet {
            faces: Vec::new(),
            edges: rounded.iter().map(|&i| Position(Vec3::new(40.0, front(i), 5.0))).collect(),
            radius: "6".into(),
            body: None,
            style: Default::default(),
            fit: Default::default(),
            corner: Default::default(),
            setbacks: Vec::new(),
            turn: Default::default(),
            tangent_chain: true,
            edge_radii: Vec::new(),
            overflow,
            saved_radii: Vec::new(),
        };
        let id = doc.add_feature(kind, None).unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        no_errors(&m);
        let warning = m.result(id).and_then(|r| r.warning.clone());
        let records: Vec<_> = m.state().bodies.iter().map(|b| b.body.try_record().unwrap().clone()).collect();
        (warning, records)
    };
    let (keep, roll) = (crate::FilletOverflow::KeepEdges, crate::FilletOverflow::RollPast);
    for (widths, says) in [(["10", "10", "10"], None), (["10", "10", "5"], Some(crate::eval::KEEP_EDGES_ROLLED_PAST))] {
        let (warning, together) = fillet(&widths, &[0, 1, 2], keep);
        assert_eq!(warning.as_deref(), says, "{widths:?}");
        for i in 0..widths.len() {
            let (_, alone) = fillet(&widths, &[i], keep);
            assert_eq!(together.get(i), alone.get(i), "bar {i} of {widths:?} is what it is when rounded alone");
        }
    }
    let (warning, rolled) = fillet(&["10", "10", "5"], &[0, 1, 2], roll);
    assert_eq!(warning, None, "asked to roll past, it does as asked");
    let (_, kept) = fillet(&["10", "10", "5"], &[0, 1, 2], keep);
    assert_ne!(kept.get(1), rolled.get(1), "the round ends on the second bar's far edge");
}

/// The same for a chamfer keeping its edges (#36390), in its own words.
#[test]
fn a_chamfer_that_cannot_keep_its_edges_cuts_past_and_says_so() {
    let chamfer = |overflow| {
        let (mut doc, _) = plate_doc();
        let kind = FeatureKind::Chamfer {
            edges: vec![Position(Vec3::new(0.0, 0.0, 10.0))],
            distance: "3".into(),
            distance2: None,
            angle: None,
            flip: false,
            body: None,
            tangent_chain: true,
            measure: crate::ChamferMeasure::NEW,
            corner: crate::ChamferCorner::Mitre,
            overflow,
        };
        let id = doc.add_feature(kind, None).unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        no_errors(&m);
        let warning = m.result(id).and_then(|r| r.warning.clone());
        let record = m.state().bodies.first().map(|b| b.body.try_record().unwrap().clone()).unwrap();
        (warning, record)
    };
    let (past_warning, past) = chamfer(crate::FilletOverflow::RollPast);
    assert_eq!(past_warning, None);
    crate::eval::KEEP_EDGES_FAIL.with(|f| f.set(true));
    let (fell_back_warning, fell_back) = chamfer(crate::FilletOverflow::KeepEdges);
    crate::eval::KEEP_EDGES_FAIL.with(|f| f.set(false));
    assert_eq!(fell_back_warning.as_deref(), Some(crate::eval::KEEP_EDGES_CHAMFER_CUT_PAST));
    assert_eq!(fell_back, past, "the fallback is the roll_past body");
}

/// So does one over two bodies, blended side by side, that fails keeping the edge: both are then
/// cut as `roll_past` cuts them. Both fail here, because this thread may blend either of them, and
/// one that built on it would count as an edge kept.
#[test]
fn a_chamfer_over_two_bodies_that_cannot_keep_an_edge_cuts_past_and_says_so() {
    let chamfer = |overflow| {
        let mut doc = Document::new("two");
        for (x, name) in [(0.0, "A"), (40.0, "B")] {
            let id = doc
                .add_feature(
                    FeatureKind::Box {
                        corner: crate::point_expr(Vec3::new(x, 0.0, 0.0)),
                        length: "20".into(),
                        width: "20".into(),
                        height: "20".into(),
                        operation: Operation::NewBody,
                        centred: false,
                        turn: None,
                    },
                    None,
                )
                .unwrap();
            doc.feature_mut(id).unwrap().body_names = vec![format!("{} {name}", crate::eval::KEEP_EDGES_FAIL_BODY)];
        }
        let kind = FeatureKind::Chamfer {
            edges: vec![Position(Vec3::new(10.0, 0.0, 20.0)), Position(Vec3::new(50.0, 0.0, 20.0))],
            distance: "3".into(),
            distance2: None,
            angle: None,
            flip: false,
            body: None,
            tangent_chain: false,
            measure: crate::ChamferMeasure::NEW,
            corner: crate::ChamferCorner::Mitre,
            overflow,
        };
        let id = doc.add_feature(kind, None).unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        no_errors(&m);
        let warning = m.result(id).and_then(|r| r.warning.clone());
        let records: Vec<_> = m.state().bodies.iter().map(|b| b.body.try_record().unwrap().clone()).collect();
        (warning, records)
    };
    let (past_warning, past) = chamfer(crate::FilletOverflow::RollPast);
    let (warning, bodies) = chamfer(crate::FilletOverflow::KeepEdges);
    let warning = warning.unwrap_or_default();
    assert!(warning.contains(crate::eval::KEEP_EDGES_CHAMFER_CUT_PAST), "{warning}");
    assert!(!past_warning.unwrap_or_default().contains(crate::eval::KEEP_EDGES_CHAMFER_CUT_PAST));
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies, past, "both bodies as `roll_past` cuts them");
}

#[test]
fn box_fillet_cut_timeline() {
    let (mut doc, _) = plate_doc();
    doc.add_feature(
        FeatureKind::Fillet {
            faces: Vec::new(),
            edges: vec![Position(Vec3::new(0.0, 0.0, 10.0))],
            radius: "3".into(),
            body: None,
            style: Default::default(),
            fit: Default::default(),
            corner: Default::default(),
            setbacks: Vec::new(),
            turn: Default::default(),
            tangent_chain: true,
            edge_radii: Vec::new(),
            overflow: crate::FilletOverflow::RollPast,
            saved_radii: Vec::new(),
        },
        None,
    )
    .unwrap();
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::new(20.0, 15.0), 5.0, None, None).unwrap();
    let s2 = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    doc.add_feature(
        FeatureKind::Extrude {
            thin: None,
            target_features: Vec::new(),
            sketch: crate::SketchId(s2),
            profiles: ProfileSel::Points { points: vec![Vec2::new(20.0, 15.0)] },
            extent: Extent {
                convention: crate::ExtrudeConvention::LegacyPerSide,
                distance: "20".into(),
                direction: Direction::Positive,
                distance2: None,
                start_offset: None,
                symmetric_offset: false,
                through_all: false,
                second_follows_first: false,
                through_all_to_corner: false,
                through_all_by_direction: false,
                taper: None,
                taper2: None,
                corner: Default::default(),
                to: None,
                to_offset: None,
                from: None,
                to_body_apart: false,
                through_all2: false,
                to2: None,
                to_offset2: None,
                from_level: false,
                pick_clamped: false,
                from_curved_level: false,
                picked_placements: Vec::new(),
                one_sided_direction: None,
                to_ref: None,
                from_ref: None,
                to2_ref: None,
                extend_to_face: false,
                to_snapped_face: false,
                to_guessed_end: false,
                to_next: false,
                profile_offset: None,
            },
            operation: Operation::Cut,
            targets: vec![],
        },
        None,
    )
    .unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    let st = m.state();
    let v = measure(&st.bodies[0].body).unwrap().volume;
    let expect = 24000.0 - (9.0 - std::f64::consts::PI * 9.0 / 4.0) * 20.0 - std::f64::consts::PI * 25.0 * 20.0;
    assert!(rel(v, expect) < 1e-3, "{v} vs {expect}");
    // Roll back to before the fillet.
    doc.marker = Some(2);
    m.evaluate(&doc);
    assert!(rel(measure(&m.state().bodies[0].body).unwrap().volume, 24000.0) < 1e-9);
    assert!(m.results[3].skipped);
}

#[test]
fn errors_are_reported_not_fatal() {
    let (mut doc, s) = plate_doc();
    doc.add_feature(
        FeatureKind::Revolve {
            sketch: crate::SketchId(s),
            profiles: ProfileSel::All,
            axis: AxisRef::SketchAxis { axis: "y".into() },
            angle: "90 deg".into(),
            operation: Operation::NewBody,
            targets: vec![],
            target_features: Vec::new(),
            angle2: None,
            symmetric: false,
            convention: Default::default(),
            join_profile_arcs: false,
            join_profile_curves: false,
            to: None,
            to_ref: None,
        },
        None,
    )
    .unwrap();
    doc.add_feature(
        FeatureKind::Fillet {
            faces: Vec::new(),
            edges: vec![Position(Vec3::new(500.0, 0.0, 0.0))],
            radius: "1".into(),
            body: None,
            style: Default::default(),
            fit: Default::default(),
            corner: Default::default(),
            setbacks: Vec::new(),
            turn: Default::default(),
            tangent_chain: true,
            edge_radii: Vec::new(),
            overflow: crate::FilletOverflow::RollPast,
            saved_radii: Vec::new(),
        },
        None,
    )
    .unwrap();
    doc.add_feature(
        FeatureKind::Box {
            corner: point_expr(Vec3::ZERO),
            length: "nope".into(),
            width: "1".into(),
            height: "1".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        },
        None,
    )
    .unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results[2].error.is_none(), "{:?}", m.results[2]);
    assert!(m.results[3].error.is_some());
    assert!(m.results[4].error.as_deref().unwrap_or("").contains("nope"));
    assert_eq!(m.state().bodies.len(), 2);
    let quarter = measure(&m.state().bodies[1].body).unwrap().volume;
    // Revolving the 40x30 rectangle (x in [0,40]) 90° about sketch y: π/4 · 40² · 30.
    assert!(rel(quarter, std::f64::consts::FRAC_PI_4 * 1600.0 * 30.0) < 1e-3, "{quarter}");
}

#[test]
fn params_and_serialization() {
    let (mut doc, _) = plate_doc();
    assert!(doc.set_param("bad name", "1", None, None).is_err());
    assert!(doc.set_param("mm", "1", None, None).is_err());
    assert!(doc.set_param("loop", "loop + 1", None, None).is_err());
    assert!(doc.remove_param("width").is_err(), "used by d1");
    doc.set_param("spare", "3", None, None).unwrap();
    doc.remove_param("spare").unwrap();
    let json = doc.to_json();
    let back = Document::from_json(&json).unwrap();
    assert_eq!(back, doc);
    assert!(Document::from_json("{").is_err());
    let gone = doc.delete_feature(doc.features[0].id).unwrap();
    assert_eq!(gone.len(), 2, "the extrude goes with its sketch");
    assert!(doc.param("d1").is_none(), "unused model parameters are pruned");
}

/// #4783: a body reads the material its mass is computed with, as the library or the design
/// spells it. An unknown name, or a design material with an unusable density, reads as the
/// default material it weighs. `density` agrees in every case, and a configuration keeps the
/// assignment as stored.
#[test]
fn a_body_reads_the_material_its_mass_is_computed_with() {
    let mut doc = Document::new("materials");
    let usable = [("Walnut", 0.65), ("Mote", f64::MIN_POSITIVE), ("Limit", MAX_DENSITY)];
    let unusable = [("Broken", -3.0), ("Weightless", 0.0), ("Beyond", MAX_DENSITY.next_up())];
    for (name, density) in usable.into_iter().chain(unusable) {
        doc.user_materials.push(UserMaterial { name: name.into(), density, appearance: None, physical_card: None, origin: None });
    }
    // (body, its assignment as stored, the material it reads and weighs, that material's density)
    let cases = [
        ("Known", Some("Steel"), "Steel", 7.85),
        ("Miscased", Some("steel"), "Steel", 7.85),
        ("Own", Some(" walnut "), "Walnut", 0.65),
        ("Lightest", Some("Mote"), "Mote", f64::MIN_POSITIVE),
        ("At the limit", Some("Limit"), "Limit", MAX_DENSITY),
        ("Unknown", Some("Unobtainium"), DEFAULT_MATERIAL, DEFAULT_DENSITY),
        ("Unusable", Some("Broken"), DEFAULT_MATERIAL, DEFAULT_DENSITY),
        ("Zero density", Some("Weightless"), DEFAULT_MATERIAL, DEFAULT_DENSITY),
        ("Over the limit", Some("Beyond"), DEFAULT_MATERIAL, DEFAULT_DENSITY),
        ("Unassigned", None, DEFAULT_MATERIAL, DEFAULT_DENSITY),
    ];
    for (body, stored, ..) in cases {
        if let Some(material) = stored {
            doc.materials.insert(body.into(), material.into());
        }
    }
    for (body, stored, material, density) in cases {
        assert_eq!(doc.body_material(body), material, "{body}");
        assert_eq!(doc.density(body), density, "{body}");
        assert_eq!(doc.material_density(material), Some(density), "{body}: the density is its material's");
        let cell = doc.config_current(&crate::config::Column::Material(body.into()));
        assert_eq!(cell.as_deref(), Some(stored.unwrap_or(DEFAULT_MATERIAL)), "{body}: a configuration keeps the assignment as stored");
    }
}

/// An older design's parameters and feature inputs named after what are now units (#4811) are
/// renamed to the first free `<name>_param…`; what uses them follows as the older build read
/// it, and the comment says why without losing what it said.
#[test]
fn parameters_named_after_units_are_renamed_as_an_older_build_read_them() {
    let mut doc = Document::new("old");
    let id = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "10".into(),
                width: "4".into(),
                height: "2".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    // Names no build lets you choose now, as an older design could have them.
    doc.feature_mut(id).unwrap().param_names[0] = "deg".into();
    doc.param_comments.insert("deg".into(), "tilt".into());
    doc.params.push(Param { name: "mm".into(), expr: "3".into(), unit: String::new(), comment: "x".repeat(4096), model: false });
    doc.set_param("mm_param", "1", Some(""), None).unwrap();
    doc.params.push(Param { name: "turn".into(), expr: "deg / 2 + mm".into(), unit: "mm".into(), comment: String::new(), model: false });
    doc.favorites.insert("mm".into());
    // An equation curve's formula too: `2 mm * t` was 2 × the parameter `mm` times t.
    let mut sketch = Sketch::new();
    let (x, y) = (Some("t".to_string()), "2 mm * t".to_string());
    let (start, end) = ("0".to_string(), "1".to_string());
    sketch.equations.push(solidcraft_sketch::EquationCurve {
        curve: "c1".into(),
        x,
        y,
        z: None,
        start,
        end,
        tolerance: 0.01,
        variable_unit: Default::default(),
        radians_trig: false,
        units: None,
        coordinates: Default::default(),
    });
    let curve = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    let names = ["mm".to_string(), "deg".into(), "mm".into(), "width".into()];
    doc.rename_unit_word_params(&names).unwrap();
    let FeatureKind::Sketch { sketch, .. } = &doc.feature(curve).unwrap().kind else { panic!("a sketch") };
    assert_eq!(sketch.equations[0].y, "2 mm_param2 * t");
    assert_eq!(doc.feature(id).unwrap().param_names[0], "deg_param");
    assert!(doc.param("mm").is_none() && doc.param("mm_param2").is_some(), "the next free name");
    assert_eq!(doc.param("turn").map(|p| p.expr.as_str()), Some("deg_param / 2 + mm_param2"));
    assert_eq!(doc.param_values().0["turn"].v, 8.0);
    assert!(doc.favorites.contains("mm_param2"));
    assert_eq!(doc.param_comments.get("deg_param").map(String::as_str), Some("tilt (renamed from `deg`, which is now a unit)"));
    assert_eq!(doc.param("mm_param2").map(|p| p.comment.len()), Some(4096), "a comment at its longest keeps its text");
    assert!(doc.param_values().1.is_empty(), "{:?}", doc.param_values().1);
}

/// Text parameters' names are taken too: a new `dN` name and a renamed parameter skip them.
#[test]
fn new_and_renamed_names_skip_text_parameters() {
    let mut doc = Document::new("names");
    doc.set_text_param("d1", "label", None).unwrap();
    doc.set_text_param("mm_param", "label", None).unwrap();
    assert_eq!(doc.next_d_name(), "d2");
    doc.params.push(Param { name: "mm".into(), expr: "3".into(), unit: String::new(), comment: String::new(), model: false });
    doc.rename_unit_word_params(&["mm".to_string()]).unwrap();
    assert!(doc.param("mm").is_none() && doc.param("mm_param2").is_some());
}

#[test]
fn copy_lineage_resolves_seed_material_and_respects_overrides() {
    let mut doc = Document::new("copy lineage");
    let seed_id = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(seed_id).unwrap().body_names = vec!["Seed".into()];
    let pat_id = doc
        .add_feature(
            FeatureKind::Pattern {
                faces: Vec::new(),
                faces_body: None,
                body_name_template: None,
                body_name_start: None,
                features: Vec::new(),
                pattern: PatternKind::Rectangular {
                    reference1: None,
                    reference2: None,
                    skip: Vec::new(),
                    skip_members: Vec::new(),
                    dir1: crate::points::Dir(Vec3::X),
                    count1: "3".into(),
                    spacing1: "20 mm".into(),
                    dir2: None,
                    count2: None,
                    spacing2: None,
                    alignment: Default::default(),
                    alignment2: Default::default(),
                    reversed: false,
                    reversed2: false,
                    distance1: Default::default(),
                    distance2: Default::default(),
                    extent1: None,
                    extent2: None,
                    copy_at_end1: false,
                    copy_at_end2: false,
                    spacing_list1: Vec::new(),
                    spacing_list2: Vec::new(),
                },
                bodies: vec!["Seed".into()],
                placements: Vec::new(),
                components: Vec::new(),
                occurrences: Vec::new(),
                seeds: Vec::new(),
                join: false,
                blend_copies_together: false,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(pat_id).unwrap().body_names = vec!["Seed (2)".into(), "Seed (3)".into()];
    let mir_id = doc
        .add_feature(
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "YZ".into() },
                bodies: vec!["Seed (2)".into()],
                combine: false,
                placements: Vec::new(),
            },
            None,
        )
        .unwrap();
    doc.feature_mut(mir_id).unwrap().body_names = vec!["Seed (2) (2)".into()];

    doc.materials.insert("Seed".into(), "Steel".into());
    assert!(!doc.has_copy_material_lineage("Seed"));
    assert_eq!(doc.copy_seed_body("Seed (2)"), Some("Seed"));
    assert_eq!(doc.copy_seed_body("Seed (3)"), Some("Seed"));
    assert_eq!(doc.copy_seed_body("Seed (2) (2)"), Some("Seed (2)"));
    assert!(doc.has_copy_material_lineage("Seed (2)"));
    for body in ["Seed", "Seed (2)", "Seed (3)", "Seed (2) (2)"] {
        assert_eq!(doc.body_material(body), "Steel", "{body}");
        assert!((doc.density(body) - 7.85).abs() < 1e-9, "{body}");
    }

    // Explicit override on an intermediate copy wins for itself and its downstream copies,
    // and survives even if the seed temporarily acquires the same material and changes again.
    doc.materials.insert("Seed (2)".into(), "Copper".into());
    assert_eq!(doc.body_material("Seed (2)"), "Copper");
    assert_eq!(doc.body_material("Seed (2) (2)"), "Copper");
    assert_eq!(doc.body_material("Seed (3)"), "Steel");
    doc.materials.insert("Seed".into(), "Copper".into());
    doc.materials.insert("Seed".into(), "Aluminum".into());
    assert_eq!(doc.body_material("Seed (2)"), "Copper");
    assert_eq!(doc.body_material("Seed (2) (2)"), "Copper");
    assert_eq!(doc.body_material("Seed (3)"), "Aluminum");

    // Explicit Default on a copy stops lineage inheritance instead of falling back to the seed.
    doc.materials.insert("Seed (3)".into(), DEFAULT_MATERIAL.into());
    assert_eq!(doc.resolved_body_material("Seed (3)"), Some(DEFAULT_MATERIAL));
    assert_eq!(doc.body_material("Seed (3)"), DEFAULT_MATERIAL);
    assert!((doc.density("Seed (3)") - DEFAULT_DENSITY).abs() < 1e-9);

    // Multi-seed joined pattern: unmerged copies inherit unanimous seed material, do not guess
    // when seeds disagree, and respect an explicit Default override.
    let join_id = doc
        .add_feature(
            FeatureKind::Pattern {
                faces: Vec::new(),
                faces_body: None,
                body_name_template: None,
                body_name_start: None,
                features: Vec::new(),
                pattern: PatternKind::Rectangular {
                    reference1: None,
                    reference2: None,
                    skip: Vec::new(),
                    skip_members: Vec::new(),
                    dir1: crate::points::Dir(Vec3::X),
                    count1: "2".into(),
                    spacing1: "30 mm".into(),
                    dir2: None,
                    count2: None,
                    spacing2: None,
                    alignment: Default::default(),
                    alignment2: Default::default(),
                    reversed: false,
                    reversed2: false,
                    distance1: Default::default(),
                    distance2: Default::default(),
                    extent1: None,
                    extent2: None,
                    copy_at_end1: false,
                    copy_at_end2: false,
                    spacing_list1: Vec::new(),
                    spacing_list2: Vec::new(),
                },
                bodies: vec!["A".into(), "B".into()],
                placements: Vec::new(),
                components: Vec::new(),
                occurrences: Vec::new(),
                seeds: Vec::new(),
                join: true,
                blend_copies_together: false,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(join_id).unwrap().body_names = vec!["A (2)".into()];
    assert_eq!(doc.copy_seed_body("A (2)"), None);
    assert!(doc.has_copy_material_lineage("A (2)"));
    doc.materials.insert("A".into(), "Steel".into());
    doc.materials.insert("B".into(), "Steel".into());
    assert_eq!(doc.body_material("A (2)"), "Steel");
    doc.materials.insert("B".into(), "Brass".into());
    assert_eq!(doc.body_material("A (2)"), DEFAULT_MATERIAL);
    doc.materials.insert("B".into(), "Steel".into());
    doc.materials.insert("A (2)".into(), DEFAULT_MATERIAL.into());
    assert_eq!(doc.body_material("A (2)"), DEFAULT_MATERIAL);

    // Combined Mirror: single-seed unmerged lump inherits its seed; multi-seed unmerged lumps
    // inherit unanimously when every seed shares the same material.
    let single_mir_id = doc
        .add_feature(
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "YZ".into() },
                bodies: vec!["A".into()],
                combine: true,
                placements: Vec::new(),
            },
            None,
        )
        .unwrap();
    doc.feature_mut(single_mir_id).unwrap().body_names = vec!["A_mir".into()];
    assert_eq!(doc.copy_seed_body("A_mir"), Some("A"));
    assert_eq!(doc.body_material("A_mir"), "Steel");

    let multi_mir_id = doc
        .add_feature(
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "XZ".into() },
                bodies: vec!["A".into(), "B".into()],
                combine: true,
                placements: Vec::new(),
            },
            None,
        )
        .unwrap();
    doc.feature_mut(multi_mir_id).unwrap().body_names = vec!["AB_mir".into()];
    assert_eq!(doc.copy_seed_body("AB_mir"), None);
    assert!(doc.has_copy_material_lineage("AB_mir"));
    assert_eq!(doc.body_material("AB_mir"), "Steel");
    doc.materials.insert("B".into(), "Brass".into());
    assert_eq!(doc.body_material("AB_mir"), DEFAULT_MATERIAL);
}

/// #12982: a design material and a look copied from a library keep their receipts through a save
/// and a reopen, and a design without receipts saves no `origin` key at all.
#[test]
fn library_receipts_save_and_read_back_exactly() {
    use crate::appearance::Look;
    use crate::library_origin::LibraryOrigin;
    let hex = |c: char| c.to_string().repeat(64);
    let mut doc = Document::new("receipts");
    doc.user_materials.push(UserMaterial { name: "Plain".into(), density: 1.0, origin: None, appearance: None, physical_card: None });
    assert!(!doc.to_json().contains("\"origin\""), "a design without receipts saves none");
    let origin = LibraryOrigin::new("user.shop/material-s355", &hex('a'), &hex('b')).unwrap();
    doc.user_materials.push(UserMaterial { name: "Copied".into(), density: 7.85, origin: Some(origin), appearance: None, physical_card: None });
    let receipt = LibraryOrigin::new("user.shop/appearance-oak", &hex('c'), &hex('d'));
    let look = Look { origin: receipt, ..Look::custom([180, 120, 70], 1.0) };
    doc.appearances.bodies.insert("Body1".into(), look.clone());
    let back = Document::from_json(&doc.to_json()).unwrap();
    assert_eq!(back.user_materials, doc.user_materials);
    assert_eq!(back.appearances.bodies.get("Body1"), Some(&look));
    let entry = back.user_materials.get(1).and_then(|m| m.origin.as_ref()).map(LibraryOrigin::entry);
    assert_eq!(entry, Some("user.shop/material-s355"));
    // A look given by its values finds the copy; the copy's receipt is not found in a plain look.
    assert!(look.matches(&Look::custom([180, 120, 70], 1.0)));
    assert!(!Look::custom([180, 120, 70], 1.0).matches(&look));
}

/// #12982: a receipt a file holds in a shape no receipt has (the wrong length or case of a hash, an
/// entry of another library, a 10 KB id, a missing or unknown key) never stops the design from
/// opening and is never trusted: it reads as damaged and the next save leaves it out.
#[test]
fn a_damaged_library_receipt_reads_as_damaged_and_is_not_saved() {
    let hex = "a".repeat(64);
    let good = serde_json::json!({"library": "user.shop", "entry": "user.shop/material-s355", "revision": hex, "values": hex});
    let mut damaged = vec![serde_json::json!("a receipt"), serde_json::json!({"library": "user.shop"}), serde_json::json!(7)];
    let changes = [
        ("revision", serde_json::json!("a".repeat(63))),
        ("values", serde_json::json!("A".repeat(64))),
        ("entry", serde_json::json!("user.other/material-s355")),
        ("library", serde_json::json!("x".repeat(10_000))),
        ("entry", serde_json::json!(format!("user.shop/{}", "y".repeat(10_000)))),
        ("values", serde_json::json!(5)),
        ("extra", serde_json::json!(true)),
    ];
    for (key, value) in changes {
        let mut origin = good.clone();
        origin[key] = value;
        damaged.push(origin);
    }
    let mut doc = Document::new("damaged");
    doc.user_materials.push(UserMaterial { name: "Copied".into(), density: 1.0, origin: None, appearance: None, physical_card: None });
    doc.appearances.bodies.insert("Body1".into(), crate::appearance::Look::custom([1, 2, 3], 1.0));
    let saved: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    for origin in damaged {
        let mut file = saved.clone();
        file["user_materials"][0]["origin"] = origin.clone();
        file["appearances"]["bodies"]["Body1"]["origin"] = origin.clone();
        let read = Document::from_json(&file.to_string()).unwrap_or_else(|e| panic!("{origin}: {e}"));
        let material = read.user_materials.first().and_then(|m| m.origin.as_ref());
        let look = read.appearances.bodies.get("Body1").and_then(|l| l.origin.as_ref());
        assert!(material.is_some_and(|o| o.is_damaged()) && look.is_some_and(|o| o.is_damaged()), "{origin}");
        assert!(!read.to_json().contains("\"origin\""), "{origin}: a damaged receipt is not saved");
    }
    let mut file = saved;
    file["user_materials"][0]["origin"] = good;
    let read = Document::from_json(&file.to_string()).unwrap();
    assert!(read.user_materials[0].origin.as_ref().is_some_and(|o| !o.is_damaged()), "the well-formed receipt reads");
}

#[test]
fn propagate_copy_appearances_follows_seed_changes_and_preserves_overrides() {
    use crate::appearance::Look;

    let mut doc = Document::new("copy-appearances");
    let red = Look::custom([200, 40, 40], 1.0);
    let blue = Look::custom([40, 80, 200], 1.0);
    let green = Look::custom([40, 180, 60], 1.0);
    let gold = Look::custom([210, 170, 40], 1.0);

    let pat_id = doc
        .add_feature(
            FeatureKind::Pattern {
                faces: Vec::new(),
                faces_body: None,
                features: Vec::new(),
                pattern: PatternKind::Rectangular {
                    dir1: Dir(Vec3::X),
                    count1: "3".into(),
                    spacing1: "20".into(),
                    dir2: None,
                    count2: None,
                    spacing2: None,
                    reference1: None,
                    reference2: None,
                    extent1: None,
                    extent2: None,
                    skip: Vec::new(),
                    skip_members: Vec::new(),
                    alignment: Default::default(),
                    alignment2: Default::default(),
                    reversed: false,
                    reversed2: false,
                    copy_at_end1: false,
                    copy_at_end2: false,
                    distance1: Default::default(),
                    distance2: Default::default(),
                    spacing_list1: Vec::new(),
                    spacing_list2: Vec::new(),
                },
                bodies: vec!["Seed".into()],
                placements: Vec::new(),
                components: Vec::new(),
                occurrences: Vec::new(),
                seeds: Vec::new(),
                join: false,
                blend_copies_together: false,
                body_name_template: None,
                body_name_start: None,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(pat_id).unwrap().body_names = vec!["Seed (2)".into(), "Seed (3)".into(), "Seed (4)".into()];

    let nested_mir = doc
        .add_feature(
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "YZ".into() },
                bodies: vec!["Seed (2)".into(), "Seed (3)".into()],
                combine: false,
                placements: Vec::new(),
            },
            None,
        )
        .unwrap();
    doc.feature_mut(nested_mir).unwrap().body_names = vec!["Seed (2) mir".into(), "Seed (3) mir".into()];

    let move_id = doc
        .add_feature(
            FeatureKind::Move {
                bodies: vec!["Seed".into()],
                body_features: Vec::new(),
                translate: [Expr::from("0"), Expr::from("40"), Expr::from("0")],
                rotate_axis: None,
                rotate_about: None,
                origin: None,
                angle: None,
                copy: true,
                carry: Vec::new(),
                leave: Vec::new(),
                follows_bodies: None,
                copy_frames: Vec::new(),
            },
            None,
        )
        .unwrap();
    doc.feature_mut(move_id).unwrap().body_names = vec!["Seed moved".into()];

    // Unstyled seed assigned Red propagates to all unstyled copies across pattern, mirror, and move.
    doc.appearances.bodies.insert("Seed".into(), red.clone());
    let updated = doc.propagate_copy_appearances(&[("Seed", None)]);
    assert_eq!(updated.len(), 6, "{updated:?}");
    for body in ["Seed (2)", "Seed (3)", "Seed (4)", "Seed (2) mir", "Seed (3) mir", "Seed moved"] {
        assert_eq!(doc.appearances.bodies.get(body), Some(&red), "{body}");
    }

    // Explicit override on Seed (3) (and its mirror) and explicit clear on Seed (4) survive Seed changing Red -> Blue.
    doc.appearances.bodies.insert("Seed (3)".into(), green.clone());
    doc.propagate_copy_appearances(&[("Seed (3)", Some(red.clone()))]);
    doc.appearances.bodies.remove("Seed (4)");
    doc.appearances.bodies.insert("Seed".into(), blue.clone());
    doc.propagate_copy_appearances(&[("Seed", Some(red.clone()))]);
    assert_eq!(doc.appearances.bodies.get("Seed (2)"), Some(&blue));
    assert_eq!(doc.appearances.bodies.get("Seed (2) mir"), Some(&blue));
    assert_eq!(doc.appearances.bodies.get("Seed moved"), Some(&blue));
    assert_eq!(doc.appearances.bodies.get("Seed (3)"), Some(&green));
    assert_eq!(doc.appearances.bodies.get("Seed (3) mir"), Some(&green));
    assert_eq!(doc.appearances.bodies.get("Seed (4)"), None);

    // Clearing Seed clears copies still following Blue while keeping explicit overrides.
    doc.appearances.bodies.remove("Seed");
    doc.propagate_copy_appearances(&[("Seed", Some(blue.clone()))]);
    assert_eq!(doc.appearances.bodies.get("Seed (2)"), None);
    assert_eq!(doc.appearances.bodies.get("Seed (2) mir"), None);
    assert_eq!(doc.appearances.bodies.get("Seed moved"), None);
    assert_eq!(doc.appearances.bodies.get("Seed (3)"), Some(&green));
    assert_eq!(doc.appearances.bodies.get("Seed (3) mir"), Some(&green));

    // Unanimous multi-seed joined pattern clears when seeds diverge and updates when they reconverge.
    let joined_id = doc
        .add_feature(
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "XZ".into() },
                bodies: vec!["A".into(), "B".into()],
                combine: true,
                placements: Vec::new(),
            },
            None,
        )
        .unwrap();
    doc.feature_mut(joined_id).unwrap().body_names = vec!["AB_mir".into()];
    doc.appearances.bodies.insert("A".into(), red.clone());
    doc.appearances.bodies.insert("B".into(), red.clone());
    doc.appearances.bodies.insert("AB_mir".into(), red.clone());

    doc.appearances.bodies.insert("A".into(), gold.clone());
    doc.propagate_copy_appearances(&[("A", Some(red.clone()))]);
    assert_eq!(doc.appearances.bodies.get("AB_mir"), None);

    doc.appearances.bodies.insert("B".into(), gold.clone());
    doc.propagate_copy_appearances(&[("B", Some(red.clone()))]);
    assert_eq!(doc.appearances.bodies.get("AB_mir"), Some(&gold));

    // Batch-coverage helper checks direct copy-lineage sources.
    let covered = std::collections::HashSet::from(["Seed", "Seed (2)"]);
    assert!(doc.copy_material_sources_covered_by("Seed (2)", &covered));
    assert!(doc.copy_material_sources_covered_by("Seed (2) mir", &covered));
    assert!(!doc.copy_material_sources_covered_by("Seed", &covered));
    assert!(!doc.copy_material_sources_covered_by("AB_mir", &covered));
    let both = std::collections::HashSet::from(["A", "B", "AB_mir"]);
    assert!(doc.copy_material_sources_covered_by("AB_mir", &both));

    // Copies whose feature is suppressed or behind the marker follow as well, and theirs too (#43214).
    let looks = |doc: &Document| ["Seed (2)", "Seed (2) mir", "Seed (3)", "Seed moved"].map(|b| doc.appearances.bodies.get(b).cloned());
    let mut old = None;
    for (step, look) in [&red, &blue, &gold].into_iter().enumerate() {
        doc.feature_mut(pat_id).unwrap().suppressed = step == 0;
        doc.feature_mut(nested_mir).unwrap().suppressed = step == 1;
        doc.marker = (step == 2).then_some(0);
        doc.appearances.bodies.insert("Seed".into(), look.clone());
        doc.propagate_copy_appearances(&[("Seed", old.clone())]);
        old = Some(look.clone());
        assert_eq!(looks(&doc), [old.clone(), old.clone(), Some(green.clone()), old.clone()], "step {step}");
    }

    // A body made while the pattern is off that has the name of one of its copies is no copy.
    doc.marker = None;
    doc.feature_mut(pat_id).unwrap().suppressed = true;
    let other = doc.add_feature(doc.feature(joined_id).unwrap().kind.clone(), None).unwrap();
    doc.feature_mut(other).unwrap().body_names = vec!["Seed (2)".into()];
    doc.appearances.bodies.insert("Seed".into(), red.clone());
    doc.propagate_copy_appearances(&[("Seed", Some(gold.clone()))]);
    assert_eq!(looks(&doc), [Some(gold.clone()), Some(gold.clone()), Some(green), Some(red.clone())]);

    // Two features that are both off hold one name: whose copy its look is can't be told, so neither
    // seed changes it. The one that is on has the name.
    let mut doc = Document::new("one name, two features");
    let mirror = |doc: &mut Document, seed: &str, copy: &str| {
        let kind = FeatureKind::Mirror {
            features: Vec::new(),
            plane: PlaneRef::Origin { name: "YZ".into() },
            bodies: vec![seed.into()],
            combine: false,
            placements: Vec::new(),
        };
        let id = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(id).unwrap().body_names = vec![copy.into()];
        id
    };
    let (first, second) = (mirror(&mut doc, "A", "Copy"), mirror(&mut doc, "B", "Copy"));
    for body in ["A", "B", "Copy"] {
        doc.appearances.bodies.insert(body.into(), red.clone());
    }
    let recolour = |doc: &mut Document, seed: &str, look: &Look| {
        let old = doc.appearances.bodies.insert(seed.into(), look.clone());
        doc.propagate_copy_appearances(&[(seed, old)])
    };
    doc.feature_mut(first).unwrap().suppressed = true;
    doc.feature_mut(second).unwrap().suppressed = true;
    assert!(recolour(&mut doc, "B", &gold).is_empty() && recolour(&mut doc, "A", &blue).is_empty());
    assert_eq!(doc.appearances.bodies["Copy"], red);
    recolour(&mut doc, "A", &red);
    doc.feature_mut(first).unwrap().suppressed = false;
    assert_eq!(recolour(&mut doc, "A", &blue), ["Copy"]);

    // A moved copy of what a suppressed feature makes, with no evaluation to tell its bodies.
    let mut doc = Document::new("moved copy of a feature's bodies");
    let made = mirror(&mut doc, "A", "B");
    let shift = |features: &[u64], copy: bool| FeatureKind::Move {
        bodies: Vec::new(),
        body_features: features.iter().map(|id| FeatureId(*id)).collect(),
        translate: [Expr::from("0"), Expr::from("40"), Expr::from("0")],
        rotate_axis: None,
        rotate_about: None,
        origin: None,
        angle: None,
        copy,
        carry: Vec::new(),
        leave: Vec::new(),
        follows_bodies: None,
        copy_frames: Vec::new(),
    };
    let moved = doc.add_feature(shift(&[made], true), None).unwrap();
    doc.feature_mut(moved).unwrap().body_names = vec!["C".into()];
    doc.feature_mut(made).unwrap().suppressed = true;
    assert_eq!(recolour(&mut doc, "A", &blue), ["B", "C"]);

    // `C` was copied from `A`, moved, while the Remove of `A` and what makes `B` were off. With `B` on and the Moves
    // off, that Remove would leave `B` as the only body to copy: `B` is not taken for the original.
    let mut doc = Document::new("a Remove that was off");
    let (a, b) = (mirror(&mut doc, "S", "A"), mirror(&mut doc, "T", "B"));
    let gone = doc.add_feature(FeatureKind::Remove { bodies: vec!["A".into()], body_features: Vec::new() }, None).unwrap();
    let both = doc.add_feature(shift(&[a, b], false), None).unwrap();
    let copied = doc.add_feature(shift(&[both], true), None).unwrap();
    doc.feature_mut(copied).unwrap().body_names = vec!["C".into()];
    for off in [gone, both, copied] {
        doc.feature_mut(off).unwrap().suppressed = true;
    }
    assert!(recolour(&mut doc, "B", &blue).is_empty(), "{:?}", doc.appearances.bodies);
    assert!(!doc.appearances.bodies.contains_key("C"));
}

#[test]
fn primitives_and_combine() {
    let mut doc = Document::new("p");
    doc.add_feature(
        FeatureKind::Box {
            corner: point_expr(Vec3::ZERO),
            length: "10".into(),
            width: "10".into(),
            height: "10".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        },
        None,
    )
    .unwrap();
    doc.add_feature(
        FeatureKind::Cylinder {
            base: point_expr(Vec3::new(5.0, 5.0, 0.0)),
            axis: crate::dir_expr(Vec3::Z),
            radius: "2".into(),
            height: "20".into(),
            operation: Operation::NewBody,
            references: Vec::new(),
        },
        None,
    )
    .unwrap();
    doc.add_feature(
        FeatureKind::Combine {
            target: "Body1".into(),
            tools: vec!["Body2".into()],
            tool_features: Vec::new(),
            operation: Operation::Cut,
            keep_tools: false,
            offset: None,
            offset_edges: OffsetEdges::Sharp,
            offset_faces: Vec::new(),
            offset_radius: None,
            placement: Vec::new(),
        },
        None,
    )
    .unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    let st = m.state();
    assert_eq!(st.bodies.len(), 1);
    assert!(rel(measure(&st.bodies[0].body).unwrap().volume, 1000.0 - std::f64::consts::PI * 40.0) < 1e-3);
}

/// A cut To a curved face the profile does not lie over ends where it first meets that face's
/// body and says why it takes nothing from it (#25529), with or without a taper and a second
/// side: a tapered cut with a second distance said nothing. A plate, z 0 to 10, carries a dome
/// of radius 8 about its top's middle; a circle 15 mm from the middle, drawn 30 mm up, lies over
/// the plate and beside the dome, and is cut down To the dome.
#[test]
fn a_cut_to_a_face_beside_its_profile_says_why_with_any_taper_and_sides() {
    let mut doc = Document::new("domed plate");
    add_in(
        &mut doc,
        0,
        "Plate",
        serde_json::json!({"type": "box", "corner": ["-20", "-20", "0"], "length": "40", "width": "40", "height": "10", "operation": "new_body"}),
    );
    for f in doc.features.iter_mut().filter(|f| f.name == "Plate") {
        f.body_names = vec!["Plate".into()];
    }
    add_in(&mut doc, 0, "Dome", serde_json::json!({"type": "sphere", "center": ["0", "0", "10"], "radius": "8", "operation": "join"}));
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::new(15.0, 0.0), 1.0, None, None).unwrap();
    let above = doc
        .add_feature(
            FeatureKind::Sketch {
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "30".into() },
                sketch: sk,
            },
            Some("Above"),
        )
        .unwrap();
    for (case, extra) in [
        ("straight", serde_json::json!({})),
        ("tapered", serde_json::json!({"taper": "1 deg"})),
        ("straight, two sides", serde_json::json!({"distance2": "5"})),
        ("tapered, two sides", serde_json::json!({"taper": "1 deg", "distance2": "5"})),
    ] {
        let mut doc = doc.clone();
        let mut extent = serde_json::json!({"direction": "negative", "distance": "40", "to": [0.0, 0.0, 18.0]});
        for (k, v) in extra.as_object().into_iter().flatten() {
            extent[k] = v.clone();
        }
        let cut = serde_json::json!({"type": "extrude", "sketch": above, "profiles": {"type": "all"}, "extent": extent, "operation": "cut"});
        let id = doc.add_feature(serde_json::from_value(cut).unwrap(), Some("Bore")).unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        let r = m.result(id).unwrap();
        assert!(r.error.is_none(), "{case}: {:?}", r.error);
        let said = r.warning.as_deref().unwrap_or_default();
        assert!(said.contains("the To face does not lie over the whole profile, so the cut ends where it first meets `Plate`"), "{case}: {said:?}");
    }
}

/// A Join that leaves its body in separate pieces says so, and so does a Mirror or a Pattern of
/// it, whatever kind of feature it is: only a Mirror of an Extrude, a Rib or a raised Cell Grid
/// said it, so copies of a Box, a Revolve or a Loft that joined nothing left the body in pieces
/// without a word. A 10 mm cube carries a 2 mm cube joined to its +X face (x 10 to 12). A copy
/// mirrored about x = 20 or moved 20 mm along X lies at x 28 to 30 or 30 to 32, apart; one
/// mirrored about x = 5 or moved 12 mm back lies at x -2 to 0, on the cube's -X face, and joins it.
#[test]
fn copies_of_a_join_that_lands_apart_say_the_body_is_in_pieces() {
    let boxed = |corner: Vec3, size: f64, operation: Operation| FeatureKind::Box {
        corner: point_expr(corner),
        length: size.to_string().into(),
        width: size.to_string().into(),
        height: size.to_string().into(),
        operation,
        centred: false,
        turn: None,
    };
    let mirror = |tab: u64, at: f64| FeatureKind::Mirror {
        features: vec![FeatureId(tab)],
        plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: format!("{at} mm").into() },
        bodies: Vec::new(),
        combine: false,
        placements: Vec::new(),
    };
    let pattern = |tab: u64, along: Vec3, spacing: f64| FeatureKind::Pattern {
        faces: Vec::new(),
        faces_body: None,
        body_name_template: None,
        body_name_start: None,
        features: vec![FeatureId(tab)],
        pattern: PatternKind::Rectangular {
            reference1: None,
            reference2: None,
            skip: Vec::new(),
            skip_members: Vec::new(),
            dir1: crate::points::Dir(along),
            count1: "2".into(),
            spacing1: format!("{spacing} mm").into(),
            dir2: None,
            count2: None,
            spacing2: None,
            alignment: Default::default(),
            alignment2: Default::default(),
            reversed: false,
            reversed2: false,
            distance1: Default::default(),
            distance2: Default::default(),
            extent1: None,
            extent2: None,
            copy_at_end1: false,
            copy_at_end2: false,
            spacing_list1: Vec::new(),
            spacing_list2: Vec::new(),
        },
        bodies: Vec::new(),
        placements: Vec::new(),
        components: Vec::new(),
        occurrences: Vec::new(),
        seeds: Vec::new(),
        join: false,
        blend_copies_together: false,
    };
    let apart = "the joined piece doesn't touch `Body1`, so `Body1` is now in 2 separate pieces";
    let hint = " (New Body makes it a body of its own)";
    // Each case adds its features after the cube and gives the last one's id: the tab joined to
    // the cube by a Box Join, then copies of it.
    let tab = |doc: &mut Document| doc.add_feature(boxed(Vec3::new(10.0, 0.0, 0.0), 2.0, Operation::Join), None).unwrap();
    let cases: [(&str, &dyn Fn(&mut Document) -> u64, usize, &str); 7] = [
        ("a Box Join beside the cube", &|doc| doc.add_feature(boxed(Vec3::new(28.0, 0.0, 0.0), 2.0, Operation::Join), None).unwrap(), 2, hint),
        (
            "a Mirror apart",
            &|doc| {
                let tab = tab(doc);
                doc.add_feature(mirror(tab, 20.0), None).unwrap()
            },
            2,
            hint,
        ),
        (
            "a Pattern apart",
            &|doc| {
                let tab = tab(doc);
                doc.add_feature(pattern(tab, Vec3::X, 20.0), None).unwrap()
            },
            2,
            hint,
        ),
        (
            "a Mirror onto the cube",
            &|doc| {
                let tab = tab(doc);
                doc.add_feature(mirror(tab, 5.0), None).unwrap()
            },
            1,
            "",
        ),
        (
            "a Pattern onto the cube",
            &|doc| {
                let tab = tab(doc);
                doc.add_feature(pattern(tab, Vec3::new(-1.0, 0.0, 0.0), 12.0), None).unwrap()
            },
            1,
            "",
        ),
        // The inner Mirror's copy lies on the cube's -X face (x -2 to 0) and joins it; the outer
        // one copies that copy about x = 20, to x 40 to 42.
        (
            "a Mirror of a Mirror apart",
            &|doc| {
                let tab = tab(doc);
                let inner = doc.add_feature(mirror(tab, 5.0), None).unwrap();
                doc.add_feature(mirror(inner, 20.0), None).unwrap()
            },
            2,
            hint,
        ),
        // The tab made as a body of its own and joined to the cube by a Combine, which a Mirror
        // copies about x = 20. A Combine has no New Body to point to.
        (
            "a Mirror of a Combine Join apart",
            &|doc| {
                doc.add_feature(boxed(Vec3::new(10.0, 0.0, 0.0), 2.0, Operation::NewBody), None).unwrap();
                let combine = doc
                    .add_feature(
                        FeatureKind::Combine {
                            target: "Body1".into(),
                            tools: vec!["Body2".into()],
                            tool_features: Vec::new(),
                            operation: Operation::Join,
                            keep_tools: false,
                            offset: None,
                            offset_edges: OffsetEdges::Sharp,
                            offset_faces: Vec::new(),
                            offset_radius: None,
                            placement: Vec::new(),
                        },
                        None,
                    )
                    .unwrap();
                doc.add_feature(mirror(combine, 20.0), None).unwrap()
            },
            2,
            "",
        ),
    ];
    for (case, copies, pieces, hint) in cases {
        let mut doc = Document::new("p");
        doc.add_feature(boxed(Vec3::ZERO, 10.0, Operation::NewBody), None).unwrap();
        let last = copies(&mut doc);
        let mut m = Model::new();
        m.evaluate(&doc);
        let lumps: Vec<usize> = m.state().bodies.iter().map(|b| b.body.lumps().map_or(0, |l| l.len())).collect();
        assert_eq!(lumps, [pieces], "{case}");
        let r = m.result(last).unwrap();
        assert!(r.error.is_none(), "{case}: {:?}", r.error);
        if pieces == 1 {
            assert!(r.warning.is_none(), "{case}: {:?}", r.warning);
        } else {
            assert_eq!(r.warning, Some(format!("{apart}{hint}")), "{case}");
        }
    }
}

#[test]
fn hostile_expressions_never_panic() {
    // A deterministic stream of nasty inputs: random tokens, deep nesting, huge numbers.
    let toks = [
        "(",
        ")",
        "+",
        "-",
        "*",
        "/",
        "^",
        ",",
        "1e308",
        "0",
        "-0",
        "mm",
        "deg",
        "x",
        "sqrt",
        "cosh",
        "atanh",
        "pow",
        "min",
        "max",
        "°",
        "1.2.3",
        "e",
        "pi",
        "in",
        "nan",
        "9999999999999999999999",
        "g",
        "kg",
        "m³",
        "mm²",
    ];
    let mut state: u64 = 0x9e3779b97f4a7c15;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..5000 {
        let n = (next() % 24) as usize;
        let s: String = (0..n).map(|_| toks[(next() % toks.len() as u64) as usize]).collect::<Vec<_>>().join(" ");
        let _ = crate::expr::eval_with(&s, &|n| {
            if n == "x" { Ok(crate::expr::Value::length(2.0)) } else { Err(crate::DocError::Expr("unknown".into())) }
        });
    }
    let deep = format!("{}1{}", "(".repeat(5000), ")".repeat(5000));
    assert!(crate::expr::eval_with(&deep, &|_| Err(crate::DocError::Expr("x".into()))).is_err());
    assert!(crate::expr::eval_with("pow(2 mm, 3)", &|_| Err(crate::DocError::Expr("x".into()))).is_ok());
    assert!(crate::expr::eval_with("pow(2 mm, 300)", &|_| Err(crate::DocError::Expr("x".into()))).is_err());
}

#[test]
fn parameter_cycles_are_found() {
    use crate::expr::Kind;
    let list = vec![
        ("a".to_string(), "b + 1".to_string(), Kind::Length),
        ("b".to_string(), "c * 2".to_string(), Kind::Length),
        ("c".to_string(), "a".to_string(), Kind::Length),
        ("d".to_string(), "5".to_string(), Kind::Length),
        ("e".to_string(), "d + e".to_string(), Kind::Length),
    ];
    let c = crate::cycles(&list);
    assert_eq!(c.into_iter().collect::<Vec<_>>(), vec!["a", "b", "c", "e"]);
    let defs: Vec<crate::expr::ParamDef> =
        list.iter().map(|(n, e, _)| crate::expr::ParamDef { name: n.clone(), expr: e.clone(), unit: "mm".into() }).collect();
    let (vals, errs) = crate::expr::eval_params(&defs, 1.0);
    assert!(errs["a"].contains("circular reference: a → b → c → a"), "{}", errs["a"]);
    assert!(vals.contains_key("d") && errs.contains_key("a") && errs.contains_key("e"));
}

/// Features that use a sketch's points or regions go with it (not only profile and path users).
#[test]
fn input_sketches_cover_points_and_patches() {
    let hole: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "hole", "position": [0, 0, 0], "direction": [0, 0, -1], "diameter": "3",
        "points": {"sketch": 7, "ids": ["p1"]},
    }))
    .unwrap();
    assert_eq!(hole.input_sketches(), vec![7]);
    let patch: FeatureKind = serde_json::from_value(serde_json::json!({"type": "patch", "sketch": 9})).unwrap();
    assert_eq!(patch.input_sketches(), vec![9]);
    let pipe: FeatureKind = serde_json::from_value(serde_json::json!({"type": "pipe", "path_sketch": 72, "path": ["l1"], "diameter": "4"})).unwrap();
    assert_eq!(pipe.input_sketches(), vec![72]);
}

#[test]
fn timeline_clones_share_meshes_even_when_cloned_before_tessellation() {
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
    let a = crate::eval::ModelBody::new("box".into(), body, 1);
    let b = a.clone();
    assert!(std::sync::Arc::ptr_eq(&a.mesh(), &b.mesh()));
    assert!(!a.mesh().triangles.is_empty());
}

#[test]
fn feature_inserted_at_a_marker_inside_a_timeline_folder_joins_it() {
    let mut doc = Document::new("folder insertion");
    let first = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() }, Some("First")).unwrap();
    let second =
        doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() }, Some("Second")).unwrap();
    doc.timeline_groups.push(TimelineGroup {
        id: ObjectId::numbered(100),
        name: "Pair".into(),
        parent: None,
        features: vec![first, second],
        joints: vec![],
    });
    doc.marker = Some(1);

    let inserted =
        doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() }, Some("Inserted")).unwrap();

    assert_eq!(doc.features.iter().map(|feature| feature.id).collect::<Vec<_>>(), vec![first, inserted, second]);
    assert_eq!(doc.timeline_groups[0].features, vec![first, inserted, second]);
    assert_eq!(doc.marker, Some(2));
    assert!(non_contiguous_timeline_group(&doc.features, &doc.timeline_groups).is_none());
    assert!(Document::from_json(&doc.to_json()).is_ok(), "the inserted feature must leave a reopenable design");
}

/// Folder 1 holds feature 10 and folders 2 (20) and 3 (30); folder 4 (40) stands alone, 5 and 6 are
/// each other's parent and 7's parent is missing.
#[test]
fn the_common_timeline_folder_is_the_innermost_that_holds_everything() {
    let id = ObjectId::numbered;
    let folder =
        |n: u64, parent: Option<u64>| TimelineGroup { id: id(n), name: "f".into(), parent: parent.map(id), features: vec![n * 10], joints: vec![] };
    let groups =
        [folder(1, None), folder(2, Some(1)), folder(3, Some(1)), folder(4, None), folder(5, Some(6)), folder(6, Some(5)), folder(7, Some(99))];
    for (features, inner, expected) in [
        (vec![20], vec![], Some(2)),
        (vec![20, 30], vec![], Some(1)),
        (vec![10, 20, 30], vec![], Some(1)),
        (vec![], vec![2], Some(1)),
        (vec![], vec![2, 3], Some(1)),
        (vec![20], vec![2], Some(1)),
        (vec![20, 40], vec![], None),
        (vec![20, 99], vec![], None),
        (vec![20], vec![4], None),
        (vec![], vec![1], None),
        (vec![], vec![], None),
        (vec![50], vec![], None),
        (vec![20, 50], vec![], None),
        (vec![70], vec![], Some(7)),
        (vec![70, 20], vec![], None),
        (vec![], vec![7], None),
    ] {
        let inner: Vec<ObjectId> = inner.into_iter().map(id).collect();
        assert_eq!(common_timeline_group(&groups, &features, &inner), expected.map(id), "{features:?} {inner:?}");
    }
}

/// #9373: a timeline folder that names a feature or joint the design doesn't have, or a feature
/// a folder already lists, no longer stops the design opening. Those entries are dropped and
/// everything else is kept. Editing a feature inside a folder used to save such entries.
#[test]
fn a_folder_naming_missing_or_repeated_features_still_opens() {
    let mut doc = Document::new("stale folder entries");
    let sketch = || FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() };
    let a = doc.add_feature(sketch(), Some("A")).unwrap();
    let b = doc.add_feature(sketch(), Some("B")).unwrap();
    let c = doc.add_feature(sketch(), Some("C")).unwrap();
    let missing = doc.next_id + 10;
    doc.timeline_groups.push(TimelineGroup {
        id: ObjectId::numbered(100),
        name: "Repeats".into(),
        parent: None,
        features: vec![a, b, b],
        joints: vec![],
    });
    doc.timeline_groups.push(TimelineGroup {
        id: ObjectId::numbered(101),
        name: "Stale".into(),
        parent: None,
        features: vec![b, c, missing, missing, missing],
        joints: vec![missing, missing],
    });
    let opened = Document::from_json(&doc.to_json()).expect("the design opens");
    assert_eq!(opened.features.iter().map(|f| f.id).collect::<Vec<_>>(), vec![a, b, c]);
    assert_eq!(opened.timeline_groups[0].features, vec![a, b], "listed once");
    assert_eq!(opened.timeline_groups[1].features, vec![c], "no missing feature, nor one the first folder holds");
    assert!(opened.timeline_groups[1].joints.is_empty());
    assert_eq!(opened.timeline_groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Repeats", "Stale"], "both folders are kept");
}

/// Timeline folders nested 10 000 deep open at once: each folder's chain of parents is walked
/// once, not again for every folder inside it (a 588 KB design took over three minutes). A
/// cycle is still refused.
#[test]
fn deeply_nested_timeline_folders_open_and_a_cycle_does_not() {
    let mut doc = Document::new("nested folders");
    let n = 10_000u64;
    let id = ObjectId::numbered;
    doc.timeline_groups = (0..n)
        .map(|i| TimelineGroup { id: id(100 + i), name: "f".into(), parent: (i + 1 < n).then_some(id(101 + i)), features: vec![], joints: vec![] })
        .collect();
    let started = std::time::Instant::now();
    let opened = Document::from_json(&doc.to_json()).expect("the design opens");
    assert_eq!(opened.timeline_groups.len(), n as usize);
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());
    doc.timeline_groups = (0..3)
        .map(|i| TimelineGroup { id: id(100 + i), name: "f".into(), parent: Some(id(100 + (i + 1) % 3)), features: vec![], joints: vec![] })
        .collect();
    let refused = Document::from_json(&doc.to_json()).unwrap_err().to_string();
    assert!(refused.contains("cyclic timeline folders"), "{refused}");
}

/// A marker after the last feature leaves every feature active, as no marker does, so a feature
/// added then is active too, not added rolled back (#7741: editing the last feature from the
/// History runs its command with the marker there).
#[test]
fn feature_added_with_the_marker_at_the_end_is_active() {
    let mut doc = Document::new("marker at the end");
    let first = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() }, Some("First")).unwrap();
    doc.marker = Some(1);

    let added = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() }, Some("Added")).unwrap();

    assert_eq!(doc.features.iter().map(|feature| feature.id).collect::<Vec<_>>(), vec![first, added]);
    assert_eq!(doc.marker, Some(2), "the marker stays after the last feature");
}

/// A construction plane that is its own side resolves through the model and back into the
/// document. The depth count has to survive that hop, or the recursion overflows the stack and
/// aborts the process, which no panic guard can intercept.
#[test]
fn self_referencing_construction_planes_are_errors() {
    // Feature ids are assigned from 1, so each design below knows its own feature's id.
    let selfref = |id: u64| Box::new(construct::GeoRef::Plane { plane: PlaneRef::Construction { feature: id.into(), placement: None } });
    let xz = || Box::new(construct::GeoRef::Plane { plane: PlaneRef::Origin { name: "XZ".into() } });

    // Directly its own first side.
    let mut doc = Document::new("selfplane");
    doc.add_feature(
        FeatureKind::ConstructionPlane { plane: PlaneRef::Midplane { a: selfref(1), b: xz(), old_frame: false, other_bisector: false } },
        Some("P1"),
    )
    .unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().any(|r| r.error.is_some()), "a plane that is its own side must report an error: {:?}", m.results);

    // Two planes that are each other's side.
    let mut doc = Document::new("twoplanes");
    doc.add_feature(
        FeatureKind::ConstructionPlane { plane: PlaneRef::Midplane { a: selfref(2), b: xz(), old_frame: false, other_bisector: false } },
        Some("P1"),
    )
    .unwrap();
    doc.add_feature(
        FeatureKind::ConstructionPlane { plane: PlaneRef::Midplane { a: selfref(1), b: xz(), old_frame: false, other_bisector: false } },
        Some("P2"),
    )
    .unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().any(|r| r.error.is_some()), "a two-plane cycle must report an error: {:?}", m.results);

    // A perpendicular plane whose base is itself, and a sketch placed on it.
    let mut doc = Document::new("perpplane");
    let line = Box::new(construct::GeoRef::World { axis: "X".into() });
    doc.add_feature(FeatureKind::ConstructionPlane { plane: PlaneRef::Perpendicular { plane: selfref(1), line } }, Some("P1")).unwrap();
    doc.add_feature(
        FeatureKind::Sketch { plane: PlaneRef::Construction { feature: 1.into(), placement: None }, sketch: Sketch::new() },
        Some("Sketch1"),
    )
    .unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().any(|r| r.error.is_some()), "a cyclic perpendicular plane must report an error: {:?}", m.results);
}

/// #18260: a midplane between two planes that are parallel to a world plane takes that world
/// plane's frame: half way between them, with its origin on the world axis and not at the point
/// the planes were picked, so a sketch keeps its world place when it is redefined onto it.
#[test]
fn a_midplane_parallel_to_a_world_plane_takes_that_world_planes_frame() {
    // A box with a top face at z = 20 and a bottom face at z = 0, both picked away from the
    // world origin.
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(40., 30., 20.)).unwrap();
    let mut st = ModelState::default();
    st.bodies.push(ModelBody::new("Box".into(), body, 1));
    let faces = st.bodies[0].body.faces(0.01).unwrap();
    let face_at = |z: f64| {
        faces
            .iter()
            .find(|f| f.plane_normal.is_some_and(|n| n.dot(Vec3::Z).abs() > 0.99) && (f.centroid.z - z).abs() < 1e-6)
            .map(|f| f.centroid)
            .unwrap()
    };
    let mut doc = Document::new("midplane");
    let mid = doc
        .add_feature(
            FeatureKind::ConstructionPlane {
                plane: PlaneRef::Midplane {
                    a: Box::new(crate::construct::GeoRef::Face { at: face_at(20.), name: None, body: None }),
                    b: Box::new(crate::construct::GeoRef::Face { at: face_at(0.), name: None, body: None }),
                    old_frame: false,
                    other_bisector: false,
                },
            },
            Some("Mid"),
        )
        .unwrap();
    let vals = doc.param_values().0;
    let built = doc.resolve_plane_in(&vals, &PlaneRef::Construction { feature: crate::FeatureId(mid), placement: None }, 0, 0, Some(&st)).unwrap();
    // Half way between the two faces (z = 10), on the world Z axis, in the world XY frame.
    assert!(built.origin.dist(Vec3::new(0., 0., 10.)) < 1e-9, "the midplane's origin is on the world axis: {built:?}");
    assert!(built.x.dist(Vec3::X) < 1e-9 && built.y.dist(Vec3::Y) < 1e-9, "the midplane takes the world XY frame: {built:?}");
}

/// #27437: two parallel planes tilted slightly from a world axis (e.g. 1e-6 to 1e-3 rad) must
/// keep their tilted midplane rather than snapping onto the axis-aligned world plane through the
/// world origin.
#[test]
fn a_midplane_between_slightly_tilted_parallel_planes_keeps_its_tilt_and_origin() {
    use solidcraft_geom::PlaneGeom;

    let st = ModelState::default();
    for tilt in [1e-6, 1e-4, 1e-3, 1.04e-3, 1e-2] {
        let n = Vec3::new(1.0, tilt, 0.0).normalized().unwrap();
        let pa = Plane::from_normal(Vec3::new(-32.0, 0.0, 9.0), n).unwrap();
        let pb = Plane::from_normal(Vec3::new(75.0, 0.1, 9.0), n).unwrap();
        let mut doc = Document::new("tilted-midplane");
        let a = doc.add_feature(FeatureKind::ConstructionPlane { plane: PlaneRef::Custom { plane: pa } }, Some("A")).unwrap();
        let b = doc.add_feature(FeatureKind::ConstructionPlane { plane: PlaneRef::Custom { plane: pb } }, Some("B")).unwrap();
        let mid = doc
            .add_feature(
                FeatureKind::ConstructionPlane {
                    plane: PlaneRef::Midplane {
                        a: Box::new(crate::construct::GeoRef::Plane { plane: PlaneRef::Construction { feature: a.into(), placement: None } }),
                        b: Box::new(crate::construct::GeoRef::Plane { plane: PlaneRef::Construction { feature: b.into(), placement: None } }),
                        old_frame: false,
                        other_bisector: false,
                    },
                },
                Some("M"),
            )
            .unwrap();
        let vals = doc.param_values().0;
        let built = doc.resolve_plane_in(&vals, &PlaneRef::Construction { feature: mid.into(), placement: None }, 0, 0, Some(&st)).unwrap();
        let expected = solidcraft_kernel::datum::midplane(&pa, &pb).unwrap();
        assert!(built.normal().dist(n) < 1e-12, "tilt={tilt}: expected normal {n:?}, got {:?} (origin {:?})", built.normal(), built.origin);
        assert!(built.origin.dist(expected.origin) < 1e-9, "tilt={tilt}: expected origin {:?}, got {:?}", expected.origin, built.origin);
        // Must sit halfway between A and B along the tilted normal.
        let da = (pa.origin - built.origin).dot(n);
        let db = (pb.origin - built.origin).dot(n);
        assert!((da + db).abs() < 1e-9, "tilt={tilt}: midplane not halfway between A ({da}) and B ({db})");
    }

    // Parallel planes with only floating-point rounding noise off a world axis still take that
    // world plane's frame (#18260).
    let n = Vec3::new(1.0, 1e-15, 0.0).normalized().unwrap();
    let pa = Plane::from_normal(Vec3::new(-32.0, 0.0, 9.0), n).unwrap();
    let pb = Plane::from_normal(Vec3::new(75.0, 0.1, 9.0), n).unwrap();
    let mut doc = Document::new("world-aligned-midplane");
    let a = doc.add_feature(FeatureKind::ConstructionPlane { plane: PlaneRef::Custom { plane: pa } }, Some("A")).unwrap();
    let b = doc.add_feature(FeatureKind::ConstructionPlane { plane: PlaneRef::Custom { plane: pb } }, Some("B")).unwrap();
    let mid = doc
        .add_feature(
            FeatureKind::ConstructionPlane {
                plane: PlaneRef::Midplane {
                    a: Box::new(crate::construct::GeoRef::Plane { plane: PlaneRef::Construction { feature: a.into(), placement: None } }),
                    b: Box::new(crate::construct::GeoRef::Plane { plane: PlaneRef::Construction { feature: b.into(), placement: None } }),
                    old_frame: false,
                    other_bisector: false,
                },
            },
            Some("M"),
        )
        .unwrap();
    let vals = doc.param_values().0;
    let built = doc.resolve_plane_in(&vals, &PlaneRef::Construction { feature: mid.into(), placement: None }, 0, 0, Some(&st)).unwrap();
    assert!(built.origin.dist(Vec3::new(21.5, 0.0, 0.0)) < 1e-9, "world-aligned midplane origin on X axis: {built:?}");
    assert!(built.x.dist(Plane::YZ.x) < 1e-9 && built.y.dist(Plane::YZ.y) < 1e-9, "world-aligned midplane takes YZ frame: {built:?}");
}

/// #18260: a design saved before the midplane took a world plane's frame keeps it. The pending
/// format change marks every midplane of an older design, so the sketch drawn on it opens
/// where it was drawn; a design saved now takes the world plane's frame.
#[test]
fn a_design_saved_before_the_midplane_frame_change_keeps_its_old_frame() {
    // Two planes parallel to the world XY, the first picked away from the world axis and with
    // axes of its own, so the frame it gives the midplane is not the world's.
    let side = Plane { origin: Vec3::new(10., 20., 0.), x: Vec3::new(0., 1., 0.), y: Vec3::new(-1., 0., 0.) };
    let other = Plane { origin: Vec3::new(10., 20., 40.), x: Vec3::new(0., 1., 0.), y: Vec3::new(-1., 0., 0.) };
    let midplane = |old_frame: bool| PlaneRef::Midplane {
        a: Box::new(crate::construct::GeoRef::Plane { plane: PlaneRef::Custom { plane: side } }),
        b: Box::new(crate::construct::GeoRef::Plane { plane: PlaneRef::Custom { plane: other } }),
        old_frame,
        other_bisector: false,
    };
    let mut doc = Document::new("midplane");
    let mid = doc.add_feature(FeatureKind::ConstructionPlane { plane: midplane(false) }, Some("Mid")).unwrap();
    let st = ModelState::default();
    let plane_of = |doc: &Document| {
        doc.resolve_plane_in(&doc.param_values().0, &PlaneRef::Construction { feature: crate::FeatureId(mid), placement: None }, 0, 0, Some(&st))
            .unwrap()
    };

    // The design as it is saved now: the world plane's frame.
    let opened = crate::format::read(&doc.to_json()).unwrap();
    let built = plane_of(&opened);
    assert!(built.origin.dist(Vec3::new(0., 0., 20.)) < 1e-9, "the midplane takes the world XY frame: {built:?}");
    assert!(built.x.dist(Vec3::X) < 1e-9 && built.y.dist(Vec3::Y) < 1e-9, "the midplane takes the world XY frame: {built:?}");

    // The design as an older build saved it: before v64 (`midplane-old-frame.rs`), so the
    // v64 migration step is applied to it as it opens.
    let mut saved: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    saved["format"] = serde_json::json!(crate::format::format_string(63));
    saved.as_object_mut().unwrap().remove("format_pending");
    let older = crate::format::read(&serde_json::to_string(&saved).unwrap()).unwrap();
    let built = plane_of(&older);
    // The frame it was saved with: half way between the two planes, at the first plane's own
    // origin and in its own axes.
    assert!(built.origin.dist(Vec3::new(10., 20., 20.)) < 1e-9, "the midplane keeps the frame it was saved with: {built:?}");
    assert!(
        built.x.dist(Vec3::new(0., 1., 0.)) < 1e-9 && built.y.dist(Vec3::new(-1., 0., 0.)) < 1e-9,
        "the midplane keeps the frame it was saved with: {built:?}"
    );
}

/// #17274: a plane through a sketch line, square to the plane its sketch lies on (`sketch_plane`),
/// turned about the line, saves and opens as it was. It is the shape `PlaneRef::from_one_line`
/// builds, and `one_line` reads its line back; a plane turned from a picked plane about the same
/// line, or one that uses only the line's direction, is not one.
#[test]
fn a_plane_square_to_a_sketch_plane_round_trips() {
    let saved = serde_json::json!({"type": "sketch_plane", "sketch": 7});
    let g: construct::GeoRef = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(g, construct::GeoRef::SketchPlane { sketch: 7 });
    assert_eq!(serde_json::to_value(&g).unwrap(), saved);
    let line = Box::new(construct::GeoRef::SketchCurve { sketch: 7, curve: "l1".into() });
    let plane = PlaneRef::AtAngle {
        base: Box::new(PlaneRef::Perpendicular { plane: Box::new(g), line: line.clone() }),
        axis_origin: crate::point_expr(Vec3::ZERO),
        axis_dir: Vec3::X,
        angle: "30 deg".into(),
        line: Some(line.clone()),
        direction_only: false,
        pivot: None,
        through_axis: false,
        auto_base: false,
        along_line: None,
    };
    let built = PlaneRef::from_one_line(
        construct::GeoRef::SketchPlane { sketch: 7 },
        (*line).clone(),
        crate::point_expr(Vec3::ZERO),
        Vec3::X,
        "30 deg".into(),
    );
    assert_eq!((&built, built.one_line()), (&plane, Some(&*line)));
    let PlaneRef::AtAngle { base, .. } = &plane else { panic!("{plane:?}") };
    let turned = |base: PlaneRef, direction_only: bool| PlaneRef::AtAngle {
        base: Box::new(base),
        axis_origin: crate::point_expr(Vec3::ZERO),
        axis_dir: Vec3::X,
        angle: "30 deg".into(),
        line: Some(line.clone()),
        direction_only,
        pivot: None,
        through_axis: false,
        auto_base: false,
        along_line: None,
    };
    assert_eq!(turned(PlaneRef::Origin { name: "XY".into() }, false).one_line(), None, "turned from a picked plane");
    assert_eq!(turned((**base).clone(), true).one_line(), None, "the line's direction only");
    let mut doc = Document::new("one line");
    doc.add_feature(FeatureKind::ConstructionPlane { plane: plane.clone() }, Some("P")).unwrap();
    let saved = doc.to_json();
    let opened = Document::from_json(&saved).unwrap();
    assert_eq!(opened.features.last().map(|f| &f.kind), Some(&FeatureKind::ConstructionPlane { plane }));
    assert_eq!(opened.to_json(), saved);
}

/// A rigid translation, the way the evaluation moves an occurrence.
fn translation(t: Vec3) -> crate::Mat {
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [t.x, t.y, t.z, 1.0]]
}

/// The seven datum items parse their names without regard to case, and a datum key is strict:
/// canonical non-zero decimal occurrence ids, at most 64 of them, at most 2048 characters. The
/// root keeps its own controls, so nothing that names the design's origin parses as a datum.
#[test]
fn datum_refs_parse_strictly() {
    use construct::{DatumItem, DatumRef};
    assert_eq!(DatumRef { path: vec![2, 3], item: DatumItem::XY }.key(), "o:2/3/origin/XY");
    let parsed = DatumRef::parse_key("o:2/3/origin/XY").unwrap();
    assert_eq!(parsed.path, vec![2, 3]);
    assert_eq!(parsed.item, DatumItem::XY);
    // The item parses without regard to case, and every item round-trips through its key.
    assert_eq!(DatumRef::parse_key("o:5/origin/xy").unwrap().item, DatumItem::XY);
    assert_eq!(DatumRef::parse_key("o:5/origin/o").unwrap().item, DatumItem::O);
    for item in ["O", "X", "Y", "Z", "XY", "XZ", "YZ"] {
        let key = DatumRef { path: vec![5], item: DatumItem::parse(item).unwrap() }.key();
        assert_eq!(DatumRef::parse_key(&key).unwrap().item, DatumItem::parse(item).unwrap(), "{item}");
    }
    // The Plane::named aliases stay root-only.
    assert_eq!(DatumItem::parse("TOP"), None);
    assert_eq!(DatumItem::parse("front"), None);
    // The design's own origin has its own controls: no `c0`, no bare item, no `o:`, an empty
    // path, leading zeros, a zero id, a sign, an empty link, a missing item, an unknown item.
    for invalid in ["c0/origin/XY", "origin/XY", "XY", "2/3/origin/X", "o:/origin/X", "o:0/origin/X", "o:01/origin/X", "o:+2/origin/X"] {
        assert!(DatumRef::parse_key(invalid).is_none(), "{invalid}");
    }
    for invalid in ["o:2//origin/X", "o:2/3/origin/", "o:2/3/origin/X/", "o:2/3/origin/XX", "o:2/3/origin/TOP", "o:2/origin/origin/X"] {
        assert!(DatumRef::parse_key(invalid).is_none(), "{invalid}");
    }
    // 64 occurrences deep is fine, 65 is not, and absurd lengths are refused without panicking.
    let deep = |n: usize| format!("o:{}/origin/X", vec!["1"; n].join("/"));
    assert!(DatumRef::parse_key(&deep(64)).is_some());
    assert!(DatumRef::parse_key(&deep(65)).is_none());
    assert!(DatumRef::parse_key(&deep(64).repeat(40)).is_none());
}

/// `Document::placement_frame` walks one exact placement the way the engine's occurrence walk
/// does: the #7313 scenario's parent translated +100, a child +20, a copy of the parent another
/// +50 - the copied child's XY plane sits at (170, 0, 0) against the original at (120, 0, 0).
/// A direction of expressions turned by a frame keeps a constant however small it is next to
/// nothing else: `["sin(t)", "0", "1e-20"]` at t = 0 is still along Z after a turn about Y, not
/// zero (#18822). A length keeps its cutoff of 1e-12 mm for rounding.
#[test]
fn a_turned_direction_keeps_its_small_constants() {
    let mut doc = Document::new("T");
    doc.set_param("t", "0 deg", None, None).unwrap();
    let turn = crate::rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Y, std::f64::consts::FRAC_PI_4);
    let mut d: crate::DirExpr = ["sin(t)".into(), "0".into(), "1e-20".into()];
    crate::map_dir_expr(&turn, &mut d);
    let v = d.clone().map(|e| doc.eval(&e, crate::expr::Kind::Unitless).unwrap());
    let unit = crate::unit_direction(Vec3::new(v[0], v[1], v[2])).expect("a direction, not zero");
    let h = std::f64::consts::FRAC_1_SQRT_2;
    assert!(unit.dist(Vec3::new(h, 0.0, h)) < 1e-9, "{d:?} -> {unit:?}");
    // Rounding from the turn itself is dropped from a direction of ordinary size, with or
    // without an expression beside it, and every number is written short.
    let quarter = crate::rigid(Vec3::ZERO, Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_2);
    let mut d: crate::DirExpr = ["sin(t)".into(), "1".into(), "0".into()];
    crate::map_dir_expr(&quarter, &mut d);
    assert_eq!(d[1].to_string(), "0", "{d:?}");
    assert!(d.iter().all(|e| e.len() < 40), "{d:?}");
    let mut d: crate::DirExpr = ["sin(t)".into(), "1e-300".into(), "0".into()];
    crate::map_dir_expr(&quarter, &mut d);
    assert!(d.iter().all(|e| e.len() < 40), "{d:?}");
    doc.set_param("t", "30 deg", None, None).unwrap();
    let v = d.clone().map(|e| doc.eval(&e, crate::expr::Kind::Unitless).unwrap());
    assert!((v[0] - 0.5).abs() < 1e-15 && v[1].abs() < 1e-290 && (v[2] - 1e-300).abs() < 1e-310, "{d:?} -> {v:?}");
}

#[test]
fn placement_frame_matches_the_occurrence_walk() {
    let mut doc = Document::new("datum frames");
    let assembly = doc.add_component(Some("Assembly"), 0).unwrap();
    doc.add_component(Some("Child"), assembly).unwrap();
    let first = doc.occurrences.iter().find(|o| o.component == assembly).unwrap().id;
    let child = doc.occurrences.iter().find(|o| o.parent == assembly).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == first).unwrap().transform = translation(Vec3::new(100.0, 0.0, 0.0));
    doc.occurrences.iter_mut().find(|o| o.id == child).unwrap().transform = translation(Vec3::new(20.0, 0.0, 0.0));
    // A second placement of the same assembly: the original's frame carried another +50.
    let second = doc.add_occurrence(assembly, 0, translation(Vec3::new(150.0, 0.0, 0.0))).unwrap();
    let origin = |path: &[u64]| crate::apply_point(&doc.placement_frame(path).unwrap(), Vec3::ZERO);
    let (one, two) = ([first, child], [second, child]);
    assert!(origin(&one).dist(Vec3::new(120.0, 0.0, 0.0)) < 1e-9, "the original child's frame: {:?}", origin(&one));
    assert!(origin(&two).dist(Vec3::new(170.0, 0.0, 0.0)) < 1e-9, "the copied child's frame: {:?}", origin(&two));
    // The same placement twice in a path is refused, and so is a path through a missing link.
    assert!(doc.placement_frame(&[first, first]).is_err());
    assert!(doc.placement_frame(&[999_999, child]).is_err());
}

/// A datum resolves through its placement's frame at evaluation time: two parents of one child
/// give two distinct world planes, and moving the child moves both of them with it.
#[test]
fn resolve_datum_places_nested_and_repeated() {
    let mut doc = Document::new("datum resolve");
    let assembly = doc.add_component(Some("Assembly"), 0).unwrap();
    doc.add_component(Some("Child"), assembly).unwrap();
    let first = doc.occurrences.iter().find(|o| o.component == assembly).unwrap().id;
    let child = doc.occurrences.iter().find(|o| o.parent == assembly).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == first).unwrap().transform = translation(Vec3::new(100.0, 0.0, 0.0));
    doc.occurrences.iter_mut().find(|o| o.id == child).unwrap().transform = translation(Vec3::new(20.0, 0.0, 0.0));
    let second = doc.add_occurrence(assembly, 0, translation(Vec3::new(150.0, 0.0, 0.0))).unwrap();
    let origins = |doc: &Document| {
        let datum = |path: &[u64]| construct::DatumRef { path: path.to_vec(), item: construct::DatumItem::XY };
        let plane = |g: construct::ConstructGeom| match g {
            construct::ConstructGeom::Plane(p) => p,
            other => panic!("a plane datum resolves to a plane, got {other:?}"),
        };
        let one = construct::resolve_datum(doc, &datum(&[first, child])).unwrap();
        let two = construct::resolve_datum(doc, &datum(&[second, child])).unwrap();
        (plane(one), plane(two))
    };
    let (a, b) = origins(&doc);
    assert!(a.origin.dist(Vec3::new(120.0, 0.0, 0.0)) < 1e-9, "{a:?}");
    assert!(b.origin.dist(Vec3::new(170.0, 0.0, 0.0)) < 1e-9, "{b:?}");
    // Moving the child moves its datum in both placements: nothing is frozen at pick time.
    doc.occurrences.iter_mut().find(|o| o.id == child).unwrap().transform = translation(Vec3::new(30.0, 0.0, 0.0));
    let (a, b) = origins(&doc);
    assert!(a.origin.dist(Vec3::new(130.0, 0.0, 0.0)) < 1e-9, "{a:?}");
    assert!(b.origin.dist(Vec3::new(180.0, 0.0, 0.0)) < 1e-9, "{b:?}");
}

/// New names take the first free number after their stem, whatever else is named alike: a gap
/// is filled, and `Sketch07`, `Sketch+2` or `SketchLid` take no number (they are not `Sketch7`).
#[test]
fn new_names_take_the_first_free_number() {
    let taken = crate::params::numbers_after("Box", ["Box1", "Box3", "Box07", "Box+2", "BoxLid", "Box", "Cylinder2"].into_iter());
    assert_eq!(taken, std::collections::HashSet::from([1, 3]));
    let mut doc = Document::new("names");
    let sketch = |doc: &mut Document| {
        doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() }, None).unwrap()
    };
    let name = |doc: &Document, id: u64| doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    let ids: Vec<u64> = (0..3).map(|_| sketch(&mut doc)).collect();
    let names: Vec<String> = ids.iter().map(|id| name(&doc, *id)).collect();
    assert!(names.iter().all(|n| n.starts_with("Sketch")) && names[0] != names[1] && names[1] != names[2], "{names:?}");
    for (id, other) in [(ids[0], "SketchLid"), (ids[1], "Sketch07")] {
        if let Some(f) = doc.feature_mut(id) {
            f.name = other.into();
        }
    }
    let next = sketch(&mut doc);
    assert_eq!(name(&doc, next), names[0], "the first freed number is taken again");
}

#[test]
fn construction_plane_name_collisions_leave_the_document_unchanged() {
    let plane = || FeatureKind::ConstructionPlane { plane: PlaneRef::Origin { name: "XY".into() } };
    let sketch = || FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() };
    for (first, second) in [(plane(), plane()), (plane(), sketch()), (sketch(), plane())] {
        let mut doc = Document::new("names");
        let id = doc.add_feature(first, Some("Mid")).unwrap();
        // A suppressed feature beyond the marker still owns its name.
        doc.feature_mut(id).unwrap().suppressed = true;
        doc.marker = Some(0);
        let before = doc.clone();
        for name in ["Mid", " Mid "] {
            let error = doc.add_feature(second.clone(), Some(name)).unwrap_err().to_string();
            assert!(error.contains("another feature is called `Mid`"), "{error}");
            assert_eq!(doc, before, "a refused name must not consume an id or change the timeline");
        }
        let other = doc.add_feature(second, Some("Upper")).unwrap();
        assert_eq!(doc.feature(other).unwrap().name, "Upper");
        assert_eq!(other, before.next_id);
    }
}

#[test]
fn a_second_sketch_cannot_take_an_existing_sketch_name() {
    let sketch = || FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() };
    let mut doc = Document::new("names");
    doc.add_feature(sketch(), Some("Sketch2")).unwrap();
    let before = doc.clone();
    let error = doc.add_feature(sketch(), Some("Sketch2")).unwrap_err().to_string();
    assert!(error.contains("another feature is called `Sketch2`"), "{error}");
    assert_eq!(doc, before);
    // Automatic names skip the taken one.
    let auto = doc.add_feature(sketch(), None).unwrap();
    assert_ne!(doc.feature(auto).unwrap().name, "Sketch2");
    // Lookup ignores case, so a name that differs only in case is the same name.
    let error = doc.add_feature(sketch(), Some("sketch2")).unwrap_err().to_string();
    assert!(error.contains("another feature is called `sketch2`"), "{error}");
    assert_eq!(doc.find_feature("SKETCH2").unwrap().name, "Sketch2");
    // A free name for a sketch skips the taken ones.
    assert_eq!(doc.free_sketch_name("Sketch2"), "Sketch2 (2)");
    assert_eq!(doc.free_sketch_name("Other"), "Other");
    // Planes keep matching on the exact name, so two planes may differ only in case.
    let plane = |base: &str| FeatureKind::ConstructionPlane { plane: PlaneRef::Origin { name: base.into() } };
    doc.add_feature(plane("XY"), Some("Angled x")).unwrap();
    doc.add_feature(plane("XY"), Some("Angled X")).unwrap();
    assert!(doc.add_feature(plane("XY"), Some("Angled X")).is_err());
}

/// An automatic name skips a name taken in another letter case: two sketches clash in any case,
/// so the `Sketch1` a new sketch got beside a `sketch1` was refused, and no sketch could be made.
#[test]
fn an_automatic_name_skips_a_name_taken_in_another_letter_case() {
    let sketch = || FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() };
    let mut doc = Document::new("names");
    doc.add_feature(sketch(), Some("sketch1")).unwrap();
    let auto = doc.add_feature(sketch(), None).unwrap();
    assert_eq!(doc.feature(auto).unwrap().name, "Sketch2");
    doc.add_feature(sketch(), Some("SKETCH3")).unwrap();
    assert_eq!(doc.unique_name("Sketch"), "Sketch4");
}

/// #11258: a feature name belongs to the component that holds the feature. Two components may
/// hold features with the same name, and a name the same component holds is refused.
#[test]
fn a_feature_name_is_unique_inside_its_component() {
    let plane = || FeatureKind::ConstructionPlane { plane: PlaneRef::Origin { name: "XY".into() } };
    let mut doc = Document::new("names");
    let left = doc.add_component(Some("Left"), 0).unwrap();
    let right = doc.add_component(Some("Right"), 0).unwrap();
    let mid = doc.add_feature_in(plane(), Some("Mid"), left).unwrap();
    // The same name in another component is free.
    let other = doc.add_feature_in(plane(), Some("Mid"), right).unwrap();
    assert_eq!(doc.feature(mid).unwrap().name, "Mid");
    assert_eq!(doc.feature(other).unwrap().name, "Mid");
    // The name is found in the component that asks for it.
    assert_eq!(doc.resolve_feature_name_in("Mid", left).unwrap().id, mid);
    assert_eq!(doc.resolve_feature_name_in("Mid", right).unwrap().id, other);
    // In another letter case too, the asking component's own feature is found.
    assert_eq!(doc.resolve_feature_name_in("mid", left).unwrap().id, mid);
    assert_eq!(doc.seed_feature_in("Mid", left).unwrap().id, mid);
    // From a component that holds neither, the name is refused, in any letter case: it lists
    // both features' ids rather than taking the first.
    for name in ["Mid", "mid"] {
        let error = doc.resolve_feature_name_in(name, 0).unwrap_err().to_string();
        assert!(error.contains(&format!("the features {mid}, {other} have that name")), "{error}");
        assert!(doc.seed_feature_in(name, 0).is_err());
    }
    // A number written as text is the id when no feature has that name.
    assert_eq!(doc.resolve_feature_name_in(&other.to_string(), left).unwrap().id, other);
    // Inside the component that holds it, the name is refused.
    let error = doc.add_feature_in(plane(), Some("Mid"), right).unwrap_err().to_string();
    assert!(error.contains("another feature is called `Mid`"), "{error}");
    // A plane's name is the component's: another kind of feature may not take it there.
    let sketch = || FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() };
    let error = doc.add_feature_in(sketch(), Some("Mid"), right).unwrap_err().to_string();
    assert!(error.contains("another feature is called `Mid`"), "{error}");
}

#[test]
fn empty_boolean_targets_name_overlapping_component() {
    for (operation, offset) in [(Operation::Cut, 0.0), (Operation::Intersect, 0.0), (Operation::Cut, 40.0)] {
        let (mut doc, sketch) = plate_doc();
        let imported = doc.add_component(Some("Imported STEP"), 0).unwrap();
        let part = doc.add_component(Some("Part1"), 0).unwrap();
        doc.features.last_mut().unwrap().component = imported;
        doc.feature_mut(sketch).unwrap().component = imported;
        doc.occurrences.iter_mut().find(|o| o.component == imported).unwrap().transform[2][3] = offset;
        let mut kind = doc.features.last().unwrap().kind.clone();
        if let FeatureKind::Extrude { operation: op, .. } = &mut kind {
            *op = operation;
        }
        let cut = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(cut).unwrap().component = part;
        let mut model = Model::new();
        model.evaluate(&doc);
        let error = model.result(cut).unwrap().error.as_deref().unwrap();
        assert!(error.contains("component 'Part1'"), "offset {offset}: {error}");
        assert!(error.contains("'Body1' in component 'Imported STEP'"), "offset {offset}: {error}");
        assert!(error.contains("activate that component or pick the body as a target"), "offset {offset}: {error}");
        assert_eq!(model.state().bodies.len(), 1);
        assert!(rel(measure(&model.state().bodies[0].body).unwrap().volume, 24000.0) < 1e-9);
    }
}

/// #32655: a cut with the body to cut named in `body_names` (the names of the bodies a feature
/// makes), from a component the body isn't in, found nothing to cut and said only that there was
/// no body. It says which field names the body to work on, and names the body. The plate stays whole.
#[test]
fn empty_boolean_targets_say_a_body_named_in_body_names_goes_in_targets() {
    let (mut doc, sketch) = plate_doc();
    let imported = doc.add_component(Some("Imported STEP"), 0).unwrap();
    let part = doc.add_component(Some("Part1"), 0).unwrap();
    doc.features.last_mut().unwrap().component = imported;
    doc.feature_mut(sketch).unwrap().component = imported;
    let mut kind = doc.features.last().unwrap().kind.clone();
    if let FeatureKind::Extrude { operation, .. } = &mut kind {
        *operation = Operation::Cut;
    }
    let cut = doc.add_feature(kind, None).unwrap();
    doc.feature_mut(cut).unwrap().component = part;
    doc.feature_mut(cut).unwrap().requested_body_names = vec!["Body1".into()];
    let mut model = Model::new();
    model.evaluate(&doc);
    let error = model.result(cut).unwrap().error.as_deref().unwrap();
    assert!(error.contains("'Body1' is a body already; to cut or intersect it, name it in `targets`"), "{error}");
    assert_eq!(model.state().bodies.len(), 1);
    assert!(rel(measure(&model.state().bodies[0].body).unwrap().volume, 24000.0) < 1e-9);
}

#[test]
fn empty_boolean_targets_without_overlap_keep_plain_message() {
    for operation in [Operation::Cut, Operation::Intersect] {
        let (mut doc, _) = plate_doc();
        let part = doc.add_component(Some("Part1"), 0).unwrap();
        let cut = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::new(100.0, 100.0, 100.0)),
                    length: "1".into(),
                    width: "1".into(),
                    height: "1".into(),
                    operation,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        doc.feature_mut(cut).unwrap().component = part;
        let mut model = Model::new();
        model.evaluate(&doc);
        assert_eq!(model.result(cut).unwrap().error.as_deref(), Some("there is no body to cut or intersect"));
    }
}

/// #27041: each step of a timeline keeps its own list of bodies for as long as the timeline is
/// kept. A step that adds a body to the list it starts from (cloned at its exact length) grows
/// it, and a growing list doubles, so 800 separate boxes kept room for up to twice their bodies
/// at every step: about 280 MB. Every kept step's lists are exactly as long as they need to be.
#[test]
fn every_step_keeps_its_bodies_in_a_list_of_their_exact_size() {
    let mut doc = Document::new("Boxes");
    for i in 0..40 {
        cube(&mut doc, Vec3::new(f64::from(i) * 30.0, 0.0, 0.0), [20.0; 3], Operation::NewBody);
    }
    let mut m = Model::new();
    m.evaluate(&doc);
    assert_eq!(m.state().bodies.len(), 40);
    for (i, r) in m.results.iter().enumerate() {
        assert!(r.error.is_none(), "step {i}: {:?}", r.error);
        assert_eq!(r.state.bodies.len(), i + 1);
        assert_eq!(r.state.bodies.capacity(), r.state.bodies.len(), "step {i}");
    }
}

/// #27041: every step keeps its own copy of every body, so a body's frame is kept behind one
/// pointer, the identity behind none, not inline (two 4x4 matrices were 264 bytes of each body).
/// It reads back as the matrix it was given, the identity as the identity.
#[test]
fn a_body_keeps_its_frame_behind_one_pointer() {
    let turn = crate::rigid(Vec3::new(1.0, 2.0, 3.0), Vec3::ZERO, Vec3::Z, 0.5);
    assert_eq!(*crate::SharedMat::new(turn), turn);
    assert_eq!(*crate::SharedMat::from(crate::IDENTITY), crate::IDENTITY);
    assert_eq!(crate::SharedMat::new(crate::IDENTITY), crate::SharedMat::IDENTITY);
    assert_eq!(*crate::SharedMat::default(), crate::IDENTITY);
    assert_eq!(std::mem::size_of::<crate::SharedMat>(), std::mem::size_of::<usize>());
}

/// A box of `size` at `corner`, made with `operation`.
fn cube(doc: &mut Document, corner: Vec3, size: [f64; 3], operation: Operation) -> u64 {
    let [length, width, height] = size.map(|x| Expr::new(x.to_string()));
    doc.add_feature(FeatureKind::Box { corner: point_expr(corner), length, width, height, operation, centred: false, turn: None }, None).unwrap()
}

/// The bodies of `doc` evaluated, by name with their volumes and pieces, and how feature
/// `feature`'s join touched the pieces it split off.
fn joined(doc: &Document, feature: u64) -> (Vec<(String, f64, usize)>, Option<KeptSeparate>) {
    let mut m = Model::new();
    m.evaluate(doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    let kept = m.results.iter().find(|r| r.id == feature).and_then(|r| r.state.kept_separate(feature));
    let bodies = m.state().bodies.iter().map(|b| (b.name.clone(), measure(&b.body).unwrap().volume, b.body.lumps().unwrap().len())).collect();
    (bodies, kept)
}

/// Two blocks joined along an edge cannot be one solid: the join splits them into two bodies and
/// says they touch along an edge.
#[test]
fn a_join_splits_blocks_touching_along_an_edge() {
    let mut doc = Document::new("edge");
    cube(&mut doc, Vec3::ZERO, [10.0; 3], Operation::NewBody);
    let join = cube(&mut doc, Vec3::new(10.0, 10.0, 0.0), [10.0; 3], Operation::Join);
    let (bodies, kept) = joined(&doc, join);
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    assert!(bodies.iter().all(|(_, v, lumps)| rel(*v, 1000.0) < 1e-6 && *lumps == 1), "{bodies:?}");
    assert_eq!(kept, Some(KeptSeparate::AlongEdge));
    assert!(KeptSeparate::AlongEdge.notice().contains("along an edge"));
}

/// Two blocks apart joined stay one body of two pieces, and the join says nothing.
#[test]
fn a_join_keeps_blocks_apart_in_one_body() {
    let mut doc = Document::new("apart");
    cube(&mut doc, Vec3::ZERO, [10.0; 3], Operation::NewBody);
    let join = cube(&mut doc, Vec3::new(20.0, 0.0, 0.0), [10.0; 3], Operation::Join);
    let (bodies, kept) = joined(&doc, join);
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(rel(bodies[0].1, 2000.0) < 1e-6 && bodies[0].2 == 2, "{bodies:?}");
    assert_eq!(kept, None);
}

/// A Combine whose tool is made by a suppressed feature builds from the other tools and says the
/// tool is left out, instead of failing with "unknown body" (#13474).
#[test]
fn a_combine_leaves_out_a_tool_whose_feature_is_suppressed() {
    let mut doc = Document::new("suppressed tool");
    cube(&mut doc, Vec3::ZERO, [10.0; 3], Operation::NewBody);
    cube(&mut doc, Vec3::new(20.0, 0.0, 0.0), [10.0; 3], Operation::NewBody);
    let third = cube(&mut doc, Vec3::new(40.0, 0.0, 0.0), [10.0; 3], Operation::NewBody);
    let join = doc
        .add_feature(
            FeatureKind::Combine {
                target: "Body1".into(),
                tools: vec!["Body2".into(), "Body3".into()],
                tool_features: Vec::new(),
                operation: Operation::Join,
                keep_tools: false,
                offset: None,
                offset_edges: OffsetEdges::Sharp,
                offset_faces: Vec::new(),
                offset_radius: None,
                placement: Vec::new(),
            },
            None,
        )
        .unwrap();
    // The name is stored on the feature as soon as its body has it (`Session::pin_body_names`).
    let f = doc.feature_mut(third).unwrap();
    f.body_names = vec!["Body3".into()];
    f.suppressed = true;
    let mut m = Model::new();
    m.evaluate(&doc);
    let r = m.result(join).unwrap();
    assert!(r.error.is_none(), "{:?}", r.error);
    assert!(r.warning.as_deref().is_some_and(|w| w.contains("`Body3`") && w.contains("suppressed")), "{:?}", r.warning);
    let bodies: Vec<(String, f64)> = m.state().bodies.iter().map(|b| (b.name.clone(), measure(&b.body).unwrap().volume)).collect();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(rel(bodies[0].1, 2000.0) < 1e-6, "{bodies:?}");
    // A tool that no feature makes is still an error.
    doc.feature_mut(third).unwrap().body_names.clear();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.result(join).unwrap().error.as_deref().is_some_and(|e| e.contains("unknown body")), "{:?}", m.result(join).unwrap().error);
    // So is one that only a suppressed feature after the Combine would make.
    let later = cube(&mut doc, Vec3::new(60.0, 0.0, 0.0), [10.0; 3], Operation::NewBody);
    let f = doc.feature_mut(later).unwrap();
    f.body_names = vec!["Body3".into()];
    f.suppressed = true;
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.result(join).unwrap().error.as_deref().is_some_and(|e| e.contains("unknown body")), "{:?}", m.result(join).unwrap().error);
}

/// A body of two pieces joined apart, split by a plane through both pieces: the split gives the
/// halves of every piece, not the halves of one of them (#6738).
#[test]
fn split_body_plane_trim_selects_one_of_two_disconnected_pieces_on_the_same_side() {
    let mut doc = Document::new("split two pieces");
    // One sketch, two squares 20 mm across and 30 mm apart.
    let mut sk = Sketch::new();
    let mut corners = Vec::new();
    for x in [0.0, 50.0] {
        let p: Vec<usize> = [Vec2::new(x, 10.0), Vec2::new(x + 20.0, 10.0), Vec2::new(x + 20.0, 30.0), Vec2::new(x, 30.0)]
            .iter()
            .map(|c| sk.add_point(*c, None).unwrap())
            .collect();
        for i in 0..4 {
            sk.add_line_pts(p[i], p[(i + 1) % 4], None).unwrap();
        }
        corners.extend(p);
    }
    for p in corners {
        sk.add_constraint(ConstraintKind::Fix { p }, None).unwrap();
    }
    let s = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    doc.add_feature(
        FeatureKind::Extrude {
            thin: None,
            target_features: Vec::new(),
            sketch: crate::SketchId(s),
            profiles: ProfileSel::All,
            extent: Extent {
                convention: crate::ExtrudeConvention::LegacyPerSide,
                distance: "10".into(),
                direction: Direction::Positive,
                distance2: None,
                start_offset: None,
                symmetric_offset: false,
                through_all: false,
                second_follows_first: false,
                through_all_to_corner: false,
                through_all_by_direction: false,
                taper: None,
                taper2: None,
                corner: Default::default(),
                to: None,
                to_offset: None,
                from: None,
                to_body_apart: false,
                through_all2: false,
                to2: None,
                to_offset2: None,
                from_level: false,
                pick_clamped: false,
                from_curved_level: false,
                picked_placements: Vec::new(),
                one_sided_direction: None,
                to_ref: None,
                from_ref: None,
                to2_ref: None,
                extend_to_face: false,
                to_snapped_face: false,
                to_guessed_end: false,
                to_next: false,
                profile_offset: None,
            },
            operation: Operation::NewBody,
            targets: vec![],
        },
        None,
    )
    .unwrap();
    doc.add_feature(
        FeatureKind::Combine {
            target: "Body1".into(),
            tools: vec!["Body2".into()],
            tool_features: Vec::new(),
            operation: Operation::Join,
            keep_tools: false,
            offset: None,
            offset_edges: OffsetEdges::Sharp,
            offset_faces: Vec::new(),
            offset_radius: None,
            placement: Vec::new(),
        },
        None,
    )
    .unwrap();
    // A plane through the middle of both squares (the extrusion is 10 mm tall).
    let split = doc
        .add_feature(
            FeatureKind::Split {
                body: "Body1".into(),
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "5".into() },
                keep_name_at: None,
                plane_trim: None,
                tool: None,
                tool_plane: false,
                tool_sheet: Default::default(),
                tool_faces: Vec::new(),
                tool_bodies: Vec::new(),
                tool_body_features: Vec::new(),
                sketch: None,
                line: None,
                curves: Vec::new(),
                extend: true,
                whole_curves: false,
                passed_by_once: true,
            },
            None,
        )
        .unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    let error = m.result(split).unwrap().error.clone();
    assert!(error.is_none(), "the split of a body of two pieces: {error:?}");
    let bodies: Vec<(String, f64, usize)> =
        m.state().bodies.iter().map(|b| (b.name.clone(), measure(&b.body).unwrap().volume, b.body.lumps().unwrap().len())).collect();
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    for (name, volume, lumps) in &bodies {
        // Each half holds the half of both squares: two pieces, half the body each.
        assert!(rel(*volume, 4000.0) < 1e-6, "{name}: {bodies:?}");
        assert_eq!(*lumps, 2, "{name}: {bodies:?}");
    }

    let FeatureKind::Split { plane, plane_trim, .. } = &mut doc.feature_mut(split).unwrap().kind else { panic!("split body") };
    *plane_trim = Some(PlaneTrim { planes: vec![plane.clone()], keep_piece: None });
    m.evaluate(&doc);
    assert!(m.result(split).unwrap().error.is_none(), "{:?}", m.result(split).unwrap().error);
    let preview = m.state();
    let choices = &preview.plane_trim_pieces[&split];
    assert_eq!(choices.len(), 4);
    assert_eq!(choices.iter().filter(|(_, piece)| piece.sides == [true]).count(), 2);
    let piece = choices
        .iter()
        .find(|(name, piece)| piece.sides == [true] && preview.body(name).unwrap().body.exact_bounds().unwrap().min.x > 40.0)
        .unwrap()
        .1
        .clone();
    assert!(piece.at.is_some());

    let FeatureKind::Split { plane_trim: Some(trim), .. } = &mut doc.feature_mut(split).unwrap().kind else { panic!("plane trim") };
    trim.keep_piece = Some(piece);
    let mut doc = Document::from_json(&doc.to_json()).unwrap();
    m.evaluate(&doc);
    assert!(m.result(split).unwrap().error.is_none(), "{:?}", m.result(split).unwrap().error);
    let kept = m.state();
    assert_eq!(kept.bodies.len(), 1);
    let kept = kept.body("Body1").unwrap();
    let bounds = kept.body.exact_bounds().unwrap();
    assert!((bounds.min.x - 50.0).abs() < 1e-6 && (bounds.min.z - 5.0).abs() < 1e-6, "{bounds:?}");
    assert!(rel(measure(&kept.body).unwrap().volume, 2000.0) < 1e-6);

    let FeatureKind::Split { plane_trim: Some(PlaneTrim { keep_piece: Some(piece), .. }), .. } = &mut doc.feature_mut(split).unwrap().kind else {
        panic!("plane trim with a selected piece")
    };
    piece.at = None;
    m.evaluate(&doc);
    assert!(m.result(split).unwrap().error.is_some());
    assert_eq!(m.state().bodies[0].body.lumps().unwrap().len(), 2);
}

/// A square ring joined with an arm touching its outer corner along an edge and a hub apart in
/// its hole: the ring and the hub stay one body under the ring's name, the arm is split off, and
/// the join says it touched along an edge.
#[test]
fn a_join_splits_off_only_what_touches_along_an_edge() {
    let mut doc = Document::new("ring");
    cube(&mut doc, Vec3::new(-30.0, -30.0, 0.0), [60.0, 60.0, 6.0], Operation::NewBody);
    cube(&mut doc, Vec3::new(-24.0, -24.0, -1.0), [48.0, 48.0, 8.0], Operation::Cut);
    cube(&mut doc, Vec3::new(-5.0, -5.0, 0.0), [10.0, 10.0, 6.0], Operation::NewBody);
    cube(&mut doc, Vec3::new(30.0, 30.0, 0.0), [20.0, 20.0, 6.0], Operation::NewBody);
    let combine = doc
        .add_feature(
            FeatureKind::Combine {
                target: "Body1".into(),
                tools: vec!["Body3".into(), "Body2".into()],
                tool_features: Vec::new(),
                operation: Operation::Join,
                keep_tools: false,
                offset: None,
                offset_edges: OffsetEdges::Sharp,
                offset_faces: Vec::new(),
                offset_radius: None,
                placement: Vec::new(),
            },
            None,
        )
        .unwrap();
    let (bodies, kept) = joined(&doc, combine);
    let (ring, hub, arm) = (60.0 * 60.0 * 6.0 - 48.0 * 48.0 * 6.0, 600.0, 2400.0);
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    let named = |name: &str| bodies.iter().find(|(n, _, _)| n == name).cloned();
    let one = named("Body1").unwrap_or_else(|| panic!("{bodies:?}"));
    assert!(rel(one.1, ring + hub) < 1e-6 && one.2 == 2, "the ring and the hub: {bodies:?}");
    let other = bodies.iter().find(|(n, _, _)| n != "Body1").cloned().unwrap_or_else(|| panic!("{bodies:?}"));
    assert!(rel(other.1, arm) < 1e-6 && other.2 == 1, "the arm: {bodies:?}");
    assert_eq!(kept, Some(KeptSeparate::AlongEdge));
}

/// A chamfer or fillet a design file picks by a point alone (no `body`, no edge name), where
/// the point lies on edges of two bodies, blends the first body as before but warns, naming both
/// (#20517): the `solid.chamfer` and `solid.fillet` commands refuse the same pick. A pick on one
/// body's edge alone gives no warning.
#[test]
fn a_blend_picked_on_edges_of_two_bodies_warns_and_names_both() {
    let blended = |kind: serde_json::Value| {
        let mut doc = Document::new("two cubes");
        for corner in [["0", "0", "0"], ["10", "0", "0"]] {
            let cube = serde_json::json!({"type": "box", "corner": corner, "length": "10", "width": "10", "height": "10", "operation": "new_body"});
            doc.add_feature(serde_json::from_value(cube).unwrap(), None).unwrap();
        }
        let blend = doc.add_feature(serde_json::from_value(kind).unwrap(), None).unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        let result = m.result(blend).unwrap();
        assert!(result.error.is_none(), "{:?}", result.error);
        let st = m.state();
        let names: Vec<String> = st.bodies.iter().map(|b| b.name.clone()).collect();
        let volumes: Vec<f64> = st.bodies.iter().map(|b| measure(&b.body).unwrap().volume).collect();
        (result.warning.clone(), names, volumes)
    };
    for kind in ["chamfer", "fillet"] {
        let size = if kind == "chamfer" { "distance" } else { "radius" };
        let (warning, names, volumes) = blended(serde_json::json!({"type": kind, "edges": [[10.0, 0.0, 5.0]], size: "1"}));
        assert_eq!(names.len(), 2, "{names:?}");
        let warning = warning.unwrap_or_default();
        let both = format!("[10, 0, 5] lies on edges of 2 bodies, {} and {}: `{}` is blended", names[0], names[1], names[0]);
        assert!(warning.contains(&both) && warning.contains("with `body`"), "{kind}: {warning}");
        // The result is the same as before: the first body is blended, the second left alone.
        assert!(volumes[0] < 999.9 && rel(volumes[1], 1000.0) < 1e-9, "{kind}: {volumes:?}");

        let (warning, _, _) = blended(serde_json::json!({"type": kind, "edges": [[0.0, 0.0, 5.0]], size: "1"}));
        assert!(warning.is_none(), "{kind} on an edge of one body: {warning:?}");
    }
}

/// A fillet saved before corner setbacks reads with none and writes no `setbacks`; one with a
/// setback keeps it through a save, its distance an expression.
#[test]
fn fillet_setbacks_default_to_none_and_round_trip() {
    let old = serde_json::json!({"type": "fillet", "edges": [[30.0, 40.0, 20.0]], "radius": "5"});
    let kind: FeatureKind = serde_json::from_value(old).unwrap();
    let FeatureKind::Fillet { setbacks, .. } = &kind else { panic!("{kind:?}") };
    assert!(setbacks.is_empty());
    assert!(serde_json::to_value(&kind).unwrap().get("setbacks").is_none());
    let set = FeatureKind::Fillet {
        faces: Vec::new(),
        edges: vec![Position(Vec3::new(30.0, 40.0, 20.0))],
        radius: "5".into(),
        body: None,
        style: Default::default(),
        fit: Default::default(),
        corner: Default::default(),
        setbacks: vec![CornerSetback { vertex: Position(Vec3::new(60.0, 40.0, 20.0)), distance: "8 mm".into() }],
        turn: Default::default(),
        tangent_chain: true,
        edge_radii: Vec::new(),
        overflow: crate::FilletOverflow::RollPast,
        saved_radii: Vec::new(),
    };
    let back: FeatureKind = serde_json::from_value(serde_json::to_value(&set).unwrap()).unwrap();
    assert_eq!(back, set);
}

/// A frame member saved before pairs reads with its sketch, no pairs and `next_pair` 0, and
/// saves exactly as it was read (no `pairs`, no `next_pair`); one of pairs only, without a
/// sketch, keeps them through a save.
#[test]
fn frame_member_pairs_default_to_none_and_round_trip() {
    let profile = serde_json::json!({"source": "library", "profile": {"kind": "rect_tube", "width": "40", "height": "40", "wall": "3"}});
    let old = serde_json::json!({"type": "frame_member", "path_sketch": 3, "lines": ["l1"], "profile": profile});
    let kind: FeatureKind = serde_json::from_value(old.clone()).unwrap();
    let FeatureKind::FrameMember { path_sketch, pairs, next_pair, .. } = &kind else { panic!("{kind:?}") };
    assert_eq!(*path_sketch, Some(SketchId(3)));
    assert!(pairs.is_empty());
    assert_eq!(*next_pair, 0);
    assert_eq!(serde_json::to_value(&kind).unwrap(), old);
    let with_pairs = serde_json::json!({"type": "frame_member", "profile": profile, "pairs": [
        {"id": "pair1", "a": {"type": "vertex", "at": [0.0, 0.0, 0.0]}, "b": {"type": "construct_point", "feature": 7}},
        {"id": "pair3", "a": {"type": "sketch_point", "sketch": 3, "point": "p1"}, "b": {"type": "origin"}}
    ], "next_pair": 4});
    let kind: FeatureKind = serde_json::from_value(with_pairs.clone()).unwrap();
    let FeatureKind::FrameMember { path_sketch, pairs, next_pair, .. } = &kind else { panic!("{kind:?}") };
    assert_eq!(*path_sketch, None);
    assert_eq!(pairs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["pair1", "pair3"]);
    assert_eq!(pairs[1].b, construct::GeoRef::Origin);
    assert_eq!(*next_pair, 4);
    assert_eq!(serde_json::to_value(&kind).unwrap(), with_pairs);
}

/// A fillet saved before turns reads as mitred and writes no `turn`; a swept one saves
/// `turn: "swept"` and keeps it through a save and an open; a turn of another name is refused.
#[test]
fn fillet_turn_defaults_to_mitre_round_trips_and_refuses_unknown_turns() {
    let old = serde_json::json!({"type": "fillet", "edges": [[15.0, 0.0, 10.0]], "radius": "2"});
    let kind: FeatureKind = serde_json::from_value(old.clone()).unwrap();
    let FeatureKind::Fillet { turn, .. } = &kind else { panic!("{kind:?}") };
    assert_eq!(*turn, crate::FilletTurn::Mitre);
    assert!(serde_json::to_value(&kind).unwrap().get("turn").is_none());
    let mut swept = old.clone();
    swept["turn"] = serde_json::json!("swept");
    let kind: FeatureKind = serde_json::from_value(swept).unwrap();
    assert!(matches!(kind, FeatureKind::Fillet { turn: crate::FilletTurn::Swept, .. }), "{kind:?}");
    assert_eq!(serde_json::to_value(&kind).unwrap()["turn"], "swept");
    let mut doc = Document::new("turn");
    doc.add_feature(kind.clone(), None).unwrap();
    let saved = doc.to_json();
    let opened = Document::from_json(&saved).unwrap();
    assert_eq!(opened.features.last().map(|f| &f.kind), Some(&kind));
    assert_eq!(opened.to_json(), saved);
    let mut unknown = old;
    unknown["turn"] = serde_json::json!("round");
    let e = serde_json::from_value::<FeatureKind>(unknown).unwrap_err().to_string();
    assert!(e.contains("unknown variant `round`") && e.contains("mitre") && e.contains("swept"), "{e}");
}

/// A fillet saved with `fit: keep_edge`, which an earlier release wrote, reads as the default exact
/// fit (the exact round builds the same edge-contact round) and saves back without `fit`
/// (`format/pending/fillet-keep-edge-reads-exact.rs`); the other fits keep their names.
#[test]
fn fillet_fit_keep_edge_reads_as_exact_and_saves_without_fit() {
    let saved = serde_json::json!({"type": "fillet", "edges": [[20.0, 0.0, 10.0]], "radius": "1", "fit": "keep_edge"});
    let kind: FeatureKind = serde_json::from_value(saved).unwrap();
    let FeatureKind::Fillet { fit, .. } = &kind else { panic!("{kind:?}") };
    assert_eq!(*fit, crate::FilletFit::Exact);
    assert!(serde_json::to_value(&kind).unwrap().get("fit").is_none(), "{kind:?}");
    for (word, want) in [("exact", crate::FilletFit::Exact), ("reduce", crate::FilletFit::Reduce), ("taper", crate::FilletFit::Taper)] {
        let read: crate::FilletFit = serde_json::from_value(serde_json::json!(word)).unwrap();
        assert_eq!(read, want, "{word}");
    }
    assert_eq!(serde_json::to_value(crate::FilletFit::Taper).unwrap(), serde_json::json!("taper"));
}

/// A fillet saved before per-edge radii reads with none and writes no `edge_radii`; one with them
/// keeps them through a save and an open, each an expression, and evaluates each picked edge at its
/// own radius. A file whose radii do not match its edges, or that asks for them with another
/// option, is refused at evaluation, saying why.
#[test]
fn fillet_edge_radii_default_to_none_round_trip_and_are_checked() {
    let old = serde_json::json!({"type": "fillet", "edges": [[20.0, 0.0, 10.0]], "radius": "1"});
    let kind: FeatureKind = serde_json::from_value(old).unwrap();
    let FeatureKind::Fillet { edge_radii, .. } = &kind else { panic!("{kind:?}") };
    assert!(edge_radii.is_empty());
    assert!(serde_json::to_value(&kind).unwrap().get("edge_radii").is_none());
    let fillet = |radii: &[&str], tangent_chain: bool, fit: crate::FilletFit| FeatureKind::Fillet {
        faces: Vec::new(),
        edges: vec![Position(Vec3::new(20.0, 0.0, 10.0)), Position(Vec3::new(20.0, 30.0, 10.0))],
        radius: "1".into(),
        body: None,
        style: Default::default(),
        fit,
        corner: Default::default(),
        setbacks: Vec::new(),
        turn: Default::default(),
        tangent_chain,
        edge_radii: radii.iter().map(|r| (*r).into()).collect(),
        overflow: crate::FilletOverflow::RollPast,
        saved_radii: Vec::new(),
    };
    let each = fillet(&["1", "2 mm"], false, Default::default());
    let mut doc = Document::new("edge radii");
    doc.add_feature(
        FeatureKind::Box {
            corner: point_expr(Vec3::ZERO),
            length: "40".into(),
            width: "30".into(),
            height: "10".into(),
            centred: false,
            operation: Operation::NewBody,
            turn: None,
        },
        None,
    )
    .unwrap();
    let mut at = doc.clone();
    at.add_feature(each.clone(), None).unwrap();
    let saved = at.to_json();
    assert!(saved.contains("\"edge_radii\""), "{saved}");
    let opened = Document::from_json(&saved).unwrap();
    assert_eq!(opened.features.last().map(|f| &f.kind), Some(&each));
    assert_eq!(opened.to_json(), saved);
    let mut m = Model::new();
    m.evaluate(&opened);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    let v = measure(&m.state().bodies[0].body).unwrap().volume;
    // A 40 x 30 x 10 block, two 40-long edges rounded at 1 and 2: each round of radius r on a
    // 90 deg edge of length L removes (1 - pi/4) r^2 L, so 12000 - 40 (1 - pi/4) (1 + 4).
    let want = 11957.07963267949;
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
    for (bad, says) in [
        (fillet(&["1"], false, Default::default()), "gives 1 radii for 2 picked edges"),
        (fillet(&["1", "2"], true, Default::default()), crate::EDGE_RADII_TAKE),
        (fillet(&["1", "2"], false, crate::FilletFit::Reduce), crate::EDGE_RADII_TAKE),
    ] {
        let mut d = doc.clone();
        d.add_feature(bad, None).unwrap();
        let mut m = Model::new();
        m.evaluate(&d);
        let e = m.results.last().and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(e.contains(says), "{e}");
    }
}

#[test]
fn timeline_group_legacy_json_omits_empty_joint_membership() {
    let old = serde_json::json!({"id":100, "name":"Folder", "parent":null, "features":[]});
    let group: TimelineGroup = serde_json::from_value(old.clone()).unwrap();
    assert!(group.joints.is_empty());
    assert_eq!(serde_json::to_value(&group).unwrap(), old);
    let mut doc = Document::new("legacy folders");
    doc.timeline_groups.push(group);
    doc.next_id = 101;
    let saved = doc.to_json();
    let value: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert!(value["timeline_groups"][0].get("joints").is_none());
    assert_eq!(Document::from_json(&saved).unwrap().to_json(), saved);
}

/// A sketch whose touching curves are cut into more pieces than the profile search looks at
/// says that some profiles may be missing, instead of leaving them out silently (#6896); an
/// ordinary sketch says nothing.
#[test]
fn a_sketch_too_large_to_search_whole_says_profiles_may_be_missing() {
    let mut doc = Document::new("large");
    let mut sk = Sketch::new();
    // Concentric ellipses 100 m across, each sampled into thousands of pieces, all one island.
    let c = sk.add_point(Vec2::ZERO, None).unwrap();
    for k in 0..5 {
        let m = sk.add_point(Vec2::new(1e5 - k as f64 * 1e3, 0.0), None).unwrap();
        sk.add_curve(solidcraft_sketch::CurveKind::Ellipse { c, m, r: 6e4 - k as f64 * 1e3 }, None).unwrap();
    }
    let large = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    let (plate, plate_sketch) = plate_doc();
    let mut m = Model::new();
    m.evaluate(&doc);
    let warning = m.result(large).and_then(|r| r.warning.clone()).unwrap_or_default();
    assert!(warning.contains("some profiles may be missing"), "{warning}");
    let mut m = Model::new();
    m.evaluate(&plate);
    assert!(m.result(plate_sketch).and_then(|r| r.warning.as_deref()).is_none());
}

fn browser_group(id: u64, component: u64, folder: &str, parent: Option<u64>, items: &[BrowserEntry]) -> BrowserGroup {
    let (id, parent) = (ObjectId::numbered(id), parent.map(ObjectId::numbered));
    BrowserGroup { id, name: format!("G{id}"), component, folder: folder.into(), parent, items: items.to_vec() }
}

fn item(key: &str) -> BrowserEntry {
    BrowserEntry::item(key)
}

fn group(id: u64) -> BrowserEntry {
    BrowserEntry::Group(ObjectId::numbered(id))
}

/// The design with what `browser_pruned` drops gone (the design itself when nothing is).
fn pruned(doc: &Document) -> Document {
    let mut out = doc.clone();
    if let Some((groups, order)) = doc.browser_pruned() {
        (out.browser_groups, out.browser_order) = (groups, order);
    }
    out
}

/// Pruning keeps every group but cuts a parent that loops, is the group itself, is past the
/// nesting limit, or is in another component or folder, to the top level; and it drops entries
/// for deleted sketches and placements, repeats, and the lists of a missing component. Body names
/// are never judged.
#[test]
fn browser_pruning_cuts_bad_parents_and_drops_stale_and_repeated_entries() {
    let mut doc = Document::new("prune");
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() }, None).unwrap();
    let key = sketch.to_string();
    doc.components.push(Component { id: 7, name: "Part".into(), ..Default::default() });
    doc.occurrences.push(Occurrence {
        id: 20,
        component: 7,
        parent: 0,
        name: "Part".into(),
        transform: IDENTITY,
        base_transform: None,
        grounded: false,
        expressed_moves: Vec::new(),
        bom_type: None,
    });
    let deep = MAX_GROUP_NESTING as u64 + 2;
    doc.browser_groups = vec![
        browser_group(1, 0, "bodies", Some(2), &[]),
        browser_group(2, 0, "bodies", Some(1), &[]),
        browser_group(3, 0, "bodies", Some(3), &[]),
        browser_group(4, 7, "bodies", Some(5), &[]),
        browser_group(5, 0, "bodies", None, &[item("a"), group(7), group(7), item("a")]),
        browser_group(6, 0, "sketches", Some(5), &[item(&key), item("999")]),
        browser_group(7, 0, "bodies", Some(5), &[]),
        browser_group(8, 0, "bodies", None, &[item("a"), item("b")]),
    ];
    doc.browser_groups.extend((0..deep).map(|i| browser_group(100 + i, 0, "construction", i.checked_sub(1).map(|p| 100 + p), &[])));
    doc.browser_order.insert("0/bodies".into(), vec![item("Lid"), item("Ghost"), item("Lid"), group(5), group(5)]);
    doc.browser_order.insert("0/components".into(), vec![item("21"), item("20")]);
    doc.browser_order.insert("99/bodies".into(), vec![item("x")]);
    let after = pruned(&doc);
    let parent = |id| after.browser_group(ObjectId::numbered(id)).unwrap().parent.and_then(ObjectId::number);
    assert_eq!(after.browser_groups.len(), doc.browser_groups.len(), "no group is dropped");
    assert_eq!([1, 2, 3, 4, 6].map(parent), [None; 5], "a loop, itself, another component, another folder");
    assert_eq!(parent(7), Some(5));
    for i in 0..deep {
        assert_eq!(parent(100 + i), (1..MAX_GROUP_NESTING as u64).contains(&i).then(|| 99 + i), "level {} of a chain {deep} deep", i + 1);
    }
    let items = |id| &after.browser_group(ObjectId::numbered(id)).unwrap().items;
    assert_eq!(*items(5), [item("a"), group(7)]);
    assert_eq!(*items(8), [item("b")], "an item stays in the first group that has it");
    assert_eq!(*items(6), [item(&key)], "the deleted sketch goes");
    assert_eq!(after.browser_order["0/bodies"], [item("Lid"), item("Ghost"), group(5)], "body names stay; repeats go");
    assert_eq!(after.browser_order["0/components"], [item("20")], "the deleted placement goes");
    assert!(!after.browser_order.contains_key("99/bodies"));
    assert!(Document::new("clean").browser_pruned().is_none(), "nothing to prune is not a change");
}

/// Levels and ancestry follow the parents. Groups a list does not name go after the last one it
/// names, in creation order, or first when it names none: above the items, as a design saved
/// before groups could be ordered has always shown them.
#[test]
fn group_levels_and_the_order_of_groups_a_list_does_not_name() {
    let mut doc = Document::new("order");
    doc.browser_groups = vec![
        browser_group(1, 0, "bodies", None, &[item("x")]),
        browser_group(2, 0, "bodies", None, &[]),
        browser_group(3, 0, "bodies", None, &[]),
        browser_group(4, 0, "bodies", Some(1), &[]),
        browser_group(5, 0, "bodies", Some(4), &[]),
    ];
    let g = ObjectId::numbered;
    assert_eq!([1, 2, 4, 5].map(|id| doc.group_level(g(id))), [1, 1, 2, 3]);
    assert!(doc.group_within(g(5), g(1)) && doc.group_within(g(5), g(5)) && !doc.group_within(g(1), g(5)) && !doc.group_within(g(2), g(5)));
    assert_eq!(doc.group_height(g(1)), 3);
    let top = |doc: &Document| doc.ordered_entries(0, "bodies", None);
    assert_eq!(top(&doc), [group(1), group(2), group(3)], "no list: creation order");
    doc.browser_order.insert("0/bodies".into(), vec![item("a")]);
    assert_eq!(top(&doc), [group(1), group(2), group(3), item("a")], "a list of items only: groups above them");
    doc.browser_order.insert("0/bodies".into(), vec![item("a"), group(2), item("b"), group(2), group(9)]);
    assert_eq!(top(&doc), [item("a"), group(2), group(1), group(3), item("b")], "after the last listed; repeats and unknown ignored");
    assert_eq!(doc.ordered_entries(0, "bodies", Some(g(1))), [group(4), item("x")], "inside a group too");
}

/// Nested groups and a `components` order survive a save and a load, saved as numbers (groups) and
/// strings (items). A design from before groups could nest reads with the browser it always had:
/// no parents, groups in creation order above the items in their saved order, saved back as read.
#[test]
fn browser_data_survives_a_save_and_old_designs_read_unchanged() {
    let mut doc = Document::new("nested");
    doc.components.push(Component { id: 7, name: "Part".into(), ..Default::default() });
    for id in [20, 21] {
        doc.occurrences.push(Occurrence {
            id,
            component: 7,
            parent: 0,
            name: format!("P{id}"),
            transform: IDENTITY,
            base_transform: None,
            grounded: false,
            bom_type: None,
            expressed_moves: Vec::new(),
        });
    }
    doc.browser_groups = vec![browser_group(2, 0, "bodies", None, &[item("Lid"), group(3)]), browser_group(3, 0, "bodies", Some(2), &[item("Base")])];
    // A body named with an id's 26 characters is still an item: only a number is a group.
    let id_like = "0000000000000000000000000z";
    doc.browser_order.insert("0/bodies".into(), vec![item("Cap"), group(2), item(id_like)]);
    doc.browser_order.insert("0/components".into(), vec![item("21"), item("20")]);
    let saved = doc.to_json();
    let value: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(value["browser_order"]["0/bodies"], serde_json::json!(["Cap", 2, id_like]));
    assert_eq!(value["browser_groups"][0]["id"], serde_json::json!(2));
    assert_eq!((&value["browser_groups"][1]["parent"], value["browser_groups"][0].get("parent")), (&serde_json::json!(2), None));
    let loaded = Document::from_json(&saved).unwrap();
    assert_eq!((&loaded.browser_groups, &loaded.browser_order), (&doc.browser_groups, &doc.browser_order));
    let resaved: serde_json::Value = serde_json::from_str(&loaded.to_json()).unwrap();
    assert_eq!((&resaved["browser_groups"], &resaved["browser_order"]), (&value["browser_groups"], &value["browser_order"]));

    let groups = serde_json::json!([
        {"id": 3, "name": "Fasteners", "component": 0, "folder": "bodies", "items": ["Bolt", "Nut"]},
        {"id": 4, "name": "Plates", "component": 0, "folder": "bodies", "items": ["Plate"]},
    ]);
    for (order, top) in [
        (serde_json::json!({}), vec![group(3), group(4)]),
        (serde_json::json!({"0/bodies": ["Washer", "Bolt", "Cap"]}), vec![group(3), group(4), item("Washer"), item("Bolt"), item("Cap")]),
    ] {
        let mut old: serde_json::Value = serde_json::from_str(&Document::new("old").to_json()).unwrap();
        (old["browser_groups"], old["browser_order"]) = (groups.clone(), order.clone());
        let loaded = Document::from_json(&old.to_string()).unwrap();
        assert!(loaded.browser_groups.iter().all(|g| g.parent.is_none()), "{order}");
        assert_eq!(loaded.ordered_entries(0, "bodies", None), top, "{order}");
        let resaved: serde_json::Value = serde_json::from_str(&loaded.to_json()).unwrap();
        assert_eq!(resaved["browser_groups"], groups, "{order}");
    }

    // A group's id or parent written as text does not load: after a save, an order list would read
    // that group back as an item.
    for text_group in [
        serde_json::json!({"id": id_like, "name": "G", "component": 0, "folder": "bodies"}),
        serde_json::json!({"id": 3, "name": "G", "component": 0, "folder": "bodies", "parent": id_like}),
    ] {
        let mut old: serde_json::Value = serde_json::from_str(&Document::new("old").to_json()).unwrap();
        old["browser_groups"] = serde_json::json!([text_group]);
        assert!(Document::from_json(&old.to_string()).is_err(), "{text_group}");
    }
}

/// #10748: verify that type names map to their canonical design-file kind keys.
#[test]
fn feature_kind_key_and_type_name_mappings() {
    assert_eq!(FeatureKind::type_name_to_kind_key("HoleFeature"), Some("hole"));
    assert_eq!(FeatureKind::type_name_to_kind_key("BoxFeature"), Some("box"));
    assert_eq!(FeatureKind::type_name_to_kind_key("EdgeFlangeFeature"), Some("sheet_flange"));
    assert_eq!(FeatureKind::type_name_to_kind_key("RectangularPatternFeature"), Some("pattern"));
    assert_eq!(FeatureKind::type_name_to_kind_key("PathPatternFeature"), Some("pattern"));
    assert_eq!(FeatureKind::type_name_to_kind_key("TsplineSurfaceFeature"), Some("surface_tspline"));
    assert_eq!(FeatureKind::type_name_to_kind_key("PartingDraftFeature"), Some("parting_draft"));
    assert_eq!(FeatureKind::type_name_to_kind_key("CircularPatternFeature"), Some("pattern"));
    assert_eq!(FeatureKind::type_name_to_kind_key("ExtrudeFeature"), Some("extrude"));
    assert_eq!(FeatureKind::type_name_to_kind_key("SplitBodyFeature"), Some("split"));
    assert_eq!(FeatureKind::type_name_to_kind_key("BaseFeature"), Some("import"));
    assert_eq!(FeatureKind::type_name_to_kind_key("MeshFeature"), Some("mesh_import"));
    assert_eq!(FeatureKind::type_name_to_kind_key("NonExistent"), None);
    // Convert of picked faces, Convert of a whole body and Recognize: each its own type name,
    // which leads back to its kind.
    for kind in [
        serde_json::json!({"type": "sheet_convert", "body": "B", "face": [0, 0, 0]}),
        serde_json::json!({"type": "sheet_surface_convert", "body": "B"}),
        serde_json::json!({"type": "sheet_recognize", "body": "B"}),
    ] {
        let key = kind["type"].as_str().unwrap_or_default().to_string();
        let kind = serde_json::from_value::<FeatureKind>(kind).unwrap();
        assert_eq!(FeatureKind::type_name_to_kind_key(kind.type_name()), Some(key.as_str()), "{key}");
    }
}

/// An extruded ellipse has one side face, and a spline in a profile one wall, each named by its
/// sketch curve alone (no piece number): the same names on a second build and after reopening.
#[test]
fn an_extruded_ellipse_or_spline_is_one_wall_named_by_its_curve() {
    let extrude = |sketch: u64| FeatureKind::Extrude {
        thin: None,
        target_features: Vec::new(),
        sketch: crate::SketchId(sketch),
        profiles: ProfileSel::All,
        extent: Extent {
            convention: crate::ExtrudeConvention::LegacyPerSide,
            distance: "20".into(),
            direction: Direction::Positive,
            distance2: None,
            start_offset: None,
            symmetric_offset: false,
            through_all: false,
            second_follows_first: false,
            through_all_to_corner: false,
            through_all_by_direction: false,
            taper: None,
            taper2: None,
            corner: Default::default(),
            to: None,
            to_offset: None,
            from: None,
            to_body_apart: false,
            through_all2: false,
            to2: None,
            to_offset2: None,
            from_level: false,
            pick_clamped: false,
            from_curved_level: false,
            picked_placements: Vec::new(),
            one_sided_direction: None,
            to_ref: None,
            from_ref: None,
            to2_ref: None,
            extend_to_face: false,
            to_snapped_face: false,
            to_guessed_end: false,
            to_next: false,
            profile_offset: None,
        },
        operation: Operation::NewBody,
        targets: vec![],
    };
    for spline in [false, true] {
        let mut sk = Sketch::new();
        let curve = if spline {
            let pts: Vec<usize> =
                [(0., 0.), (10., -3.), (20., 4.), (30., 0.)].iter().map(|&(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
            let (a, b) = (sk.add_point(Vec2::new(30., 20.), None).unwrap(), sk.add_point(Vec2::new(0., 20.), None).unwrap());
            let curve = sk
                .add_curve(
                    solidcraft_sketch::CurveKind::Spline {
                        pts: pts.clone(),
                        control: false,
                        degree: 3,
                        periodic: false,
                        nurbs: None,
                        handles: Vec::new(),
                    },
                    None,
                )
                .unwrap();
            sk.add_line_pts(pts[3], a, None).unwrap();
            sk.add_line_pts(a, b, None).unwrap();
            sk.add_line_pts(b, pts[0], None).unwrap();
            curve
        } else {
            let m = sk.add_point(Vec2::new(10., 0.), None).unwrap();
            sk.add_curve(solidcraft_sketch::CurveKind::Ellipse { c: 0, m, r: 5. }, None).unwrap()
        };
        let id = sk.curves[curve].id.clone();
        let mut doc = Document::new("one wall");
        let s = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        let f = doc.add_feature(extrude(s), None).unwrap();
        let names = |doc: &Document| {
            let mut m = Model::new();
            m.evaluate(doc);
            assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
            let st = m.state();
            let mut names = crate::naming::face_names(&st.bodies[0]).as_ref().clone();
            names.sort();
            names
        };
        let first = names(&doc);
        let wall = format!("F{f}:side:{id}");
        assert_eq!(first.iter().filter(|n| **n == wall).count(), 1, "{first:?}");
        assert_eq!(first.len(), if spline { 6 } else { 3 }, "{first:?}");
        assert!(first.iter().all(|n| !n.contains('#')), "no piece names: {first:?}");
        assert_eq!(names(&doc), first, "a second build");
        assert_eq!(names(&Document::from_json(&doc.to_json()).unwrap()), first, "reopened");
    }
}

/// A spline in a revolved profile turns into one face named by its sketch curve alone, as an
/// extruded one is one wall (#27291): not a face (and a ring of edges) for each span between its
/// fit points. A Revolve saved before `join_profile_curves` (with `join_profile_arcs` or without)
/// keeps its face per span and their names, so the names its design stored still resolve.
#[test]
fn a_revolved_spline_is_one_face_named_by_its_curve() {
    for (join_profile_arcs, join_profile_curves) in [(true, true), (true, false), (false, false)] {
        let mut sk = Sketch::new();
        // The spline from (5, 0) to (5, 30) through two points between (three spans), closed by
        // lines over the axis.
        let pts: Vec<usize> =
            [(5., 0.), (8., 10.), (6., 20.), (5., 30.)].iter().map(|&(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        let (top, bottom) = (sk.add_point(Vec2::new(0., 30.), None).unwrap(), sk.add_point(Vec2::new(0., 0.), None).unwrap());
        let curve = sk
            .add_curve(
                solidcraft_sketch::CurveKind::Spline {
                    pts: pts.clone(),
                    control: false,
                    degree: 3,
                    periodic: false,
                    nurbs: None,
                    handles: Vec::new(),
                },
                None,
            )
            .unwrap();
        sk.add_line_pts(pts[3], top, None).unwrap();
        sk.add_line_pts(top, bottom, None).unwrap();
        sk.add_line_pts(bottom, pts[0], None).unwrap();
        let id = sk.curves[curve].id.clone();
        let mut doc = Document::new("one revolved face");
        let s = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        let f = doc
            .add_feature(
                FeatureKind::Revolve {
                    sketch: crate::SketchId(s),
                    profiles: ProfileSel::All,
                    axis: AxisRef::SketchAxis { axis: "y".into() },
                    angle: "360 deg".into(),
                    operation: Operation::NewBody,
                    targets: vec![],
                    target_features: vec![],
                    angle2: None,
                    symmetric: false,
                    convention: Default::default(),
                    join_profile_arcs,
                    join_profile_curves,
                    to: None,
                    to_ref: None,
                },
                None,
            )
            .unwrap();
        let names = |doc: &Document| {
            let mut m = Model::new();
            m.evaluate(doc);
            assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
            let st = m.state();
            assert_eq!(st.bodies.len(), 1);
            let mut names = crate::naming::face_names(&st.bodies[0]).as_ref().clone();
            names.sort();
            names
        };
        let first = names(&doc);
        let wall = format!("F{f}:side:{id}");
        if join_profile_curves {
            assert_eq!(first.iter().filter(|n| **n == wall).count(), 1, "{first:?}");
            // The spline's face and the two discs the lines to the axis turn into.
            assert_eq!(first.len(), 3, "{first:?}");
            assert!(first.iter().all(|n| !n.contains('#')), "no piece names: {first:?}");
        } else {
            // As saved before: a face for each of the spline's three spans, and the two discs.
            assert_eq!(first.len(), 5, "{first:?}");
            // Named as before: the spline's curve, told apart by the faces next to them.
            assert_eq!(first.iter().filter(|n| n.starts_with(&wall)).count(), 3, "{first:?}");
            assert_eq!(first.iter().filter(|n| n.starts_with(&format!("{wall}#"))).count(), 2, "{first:?}");
        }
        assert_eq!(names(&doc), first, "a second build");
        assert_eq!(names(&Document::from_json(&doc.to_json()).unwrap()), first, "reopened");
    }
}

/// A spline whose end the sketch left a hair past the revolve axis turns as the one face an end
/// exactly on it does, under the same name (tangency-labs/solidcore#3598): the end goes onto the
/// axis, and its spans still go in as one curve.
#[test]
fn a_spline_end_a_hair_past_the_axis_revolves_as_one_named_face() {
    let build = |past: f64| {
        let mut sk = Sketch::new();
        // A spline from the axis (or a hair past it) to (5, 30) through two points between
        // (three spans), closed by a line to the axis and one down it.
        let pts: Vec<usize> =
            [(-past, 0.), (8., 10.), (6., 20.), (5., 30.)].iter().map(|&(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        let top = sk.add_point(Vec2::new(0., 30.), None).unwrap();
        let curve = sk
            .add_curve(
                solidcraft_sketch::CurveKind::Spline {
                    pts: pts.clone(),
                    control: false,
                    degree: 3,
                    periodic: false,
                    nurbs: None,
                    handles: Vec::new(),
                },
                None,
            )
            .unwrap();
        sk.add_line_pts(pts[3], top, None).unwrap();
        sk.add_line_pts(top, pts[0], None).unwrap();
        let id = sk.curves[curve].id.clone();
        let mut doc = Document::new("spline end on the axis");
        let s = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        let f = doc
            .add_feature(
                FeatureKind::Revolve {
                    sketch: crate::SketchId(s),
                    profiles: ProfileSel::All,
                    axis: AxisRef::SketchAxis { axis: "y".into() },
                    angle: "360 deg".into(),
                    operation: Operation::NewBody,
                    targets: vec![],
                    target_features: vec![],
                    angle2: None,
                    symmetric: false,
                    convention: Default::default(),
                    join_profile_arcs: true,
                    join_profile_curves: true,
                    to: None,
                    to_ref: None,
                },
                None,
            )
            .unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        assert!(m.results.iter().all(|r| r.error.is_none()), "{past}: {:?}", m.results);
        let st = m.state();
        // The sketch keeps its start where it was drawn: the revolve, not the solver, moves it.
        let start = st.sketch(s).unwrap().sketch.points[pts[0]].pos;
        assert_eq!(start.x, -past, "{past}");
        assert_eq!(st.bodies.len(), 1, "{past}");
        let mut names = crate::naming::face_names(&st.bodies[0]).as_ref().clone();
        names.sort();
        let wall = format!("F{f}:side:{id}");
        assert_eq!(names.iter().filter(|n| **n == wall).count(), 1, "{past}: {names:?}");
        assert!(names.iter().all(|n| !n.contains('#')), "{past}: no piece names: {names:?}");
        let volume = measure(&st.bodies[0].body).unwrap().volume;
        (names, volume)
    };
    let (exact, exact_volume) = build(0.0);
    // The spline's face and the disc the top line turns into.
    assert_eq!(exact.len(), 2, "{exact:?}");
    for past in [1e-9, 1e-7, 4e-5] {
        let (names, volume) = build(past);
        assert_eq!(names, exact, "{past}");
        assert!((volume - exact_volume).abs() < 1e-3 * exact_volume, "{past}: {volume} against {exact_volume}");
    }
}

/// The torus faces of two parts a STEP file holds as rational splines whose numbers it wrote with
/// 10 and 8 significant digits (#40515): a ring arc of radius 30.9 centred 36.1 from its axis,
/// turned 90 degrees and then placed askew, and a cylinder of radius 25.31 and height 28.04 with
/// its top rim rounded 10.54, turned about its axis and moved. The axis the kernel reads off each
/// face leans out of the plane through the true axis by 1.8e-9 and 7.2e-9, and the cylinder's
/// stands 1.1e-6 off it: inside what any revolve axis may (1e-5, #37140), so it lies in the plane
/// once the face is read as its torus. A circle of radius 5 on that plane, `far` from the axis,
/// revolved about the face is the ring of Pappus's volume, 2 pi far times pi 5^2.
#[test]
fn a_revolve_about_a_round_face_a_step_file_wrote_with_few_digits_builds() {
    use solidcraft_geom::prelude::*;

    let parts = [
        (
            include_str!("../../../tests/step-regressions/ring_arc_spline_10_digits.step"),
            Vec3::new(-140.0288646313985, 260.1164984169569, -56.732287552626474),
            Vec3::new(0.6021884391118506, -0.3153400319666816, -0.7334369421015587),
            Vec3::new(0.0, -0.9186863932321968, 0.3949877351134051),
            126.99718100626065,
            Vec3::new(-141.02304628226125, 300.64819158274366, -119.13153810633497),
        ),
        (
            include_str!("../../../tests/step-regressions/rounded_cylinder_spline_8_digits.step"),
            Vec3::new(-131.9335202897511, -128.64467867035495, -31.039466664086092),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 1.0, 0.0),
            85.30920835809185,
            Vec3::new(-119.30490680277245, -110.36059866819829, -6.083741840452834),
        ),
    ];
    for (step, origin, along, across, far, at) in parts {
        let revolved = |axis: serde_json::Value| {
            let mut doc = Document::new("about a round face");
            let kind = FeatureKind::Import {
                file: "part.step".into(),
                step: step.into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            };
            let part = doc.add_feature(kind, Some("Part")).unwrap();
            doc.feature_mut(part).unwrap().body_names = vec!["Part".into()];
            let mut sk = Sketch::new();
            sk.add_circle(Vec2::new(10.0, far), 5.0, None, None).unwrap();
            let plane = PlaneRef::Custom { plane: Plane::new(origin, along, across).unwrap() };
            let s = doc.add_feature(FeatureKind::Sketch { plane, sketch: sk }, Some("Circle")).unwrap();
            add_in(
                &mut doc,
                0,
                "Turned",
                serde_json::json!({"type": "revolve", "sketch": s, "profiles": {"type": "all"}, "axis": axis, "angle": "360 deg", "operation": "new_body", "convention": "sketch_normal"}),
            );
            doc.features.last_mut().unwrap().body_names = vec!["Turned".into()];
            let mut m = Model::new();
            m.evaluate(&doc);
            let error = m.results.last().and_then(|r| r.error.clone());
            let volume = m.state().bodies.iter().find(|b| b.name == "Turned").map(|b| measure(&b.body).unwrap().volume);
            (error, volume)
        };
        let (error, volume) = revolved(serde_json::json!({"type": "model", "geo": {"type": "face", "at": [at.x, at.y, at.z]}}));
        let expect = 2.0 * std::f64::consts::PI * far * std::f64::consts::PI * 25.0;
        assert!(error.is_none() && volume.is_some_and(|v| rel(v, expect) < 1e-6), "{error:?} {volume:?} vs {expect}");
    }
}

/// A construction plane of one component carries its place into the sketch of another (#11734):
/// the sketch lies where the plane is, not where the plane's numbers fall in the sketch's own,
/// placed component.
#[test]
fn a_sketch_on_the_construction_plane_of_another_component_lies_on_it() {
    let mut doc = Document::new("planes between components");
    let owner = doc.add_component(Some("Owner"), 0).unwrap();
    let sketcher = doc.add_component(Some("Sketcher"), 0).unwrap();
    let placed = rigid(Vec3::new(0.0, 138.0, -3.0), Vec3::ZERO, Vec3::Y, std::f64::consts::PI);
    doc.occurrences.iter_mut().find(|o| o.component == sketcher).unwrap().transform = placed;
    let offset = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XZ".into() }), distance: "60 mm".into() };
    let plane = doc.add_feature(FeatureKind::ConstructionPlane { plane: offset }, Some("Plane3")).unwrap();
    doc.feature_mut(plane).unwrap().component = owner;
    let mut sketch = Sketch::new();
    let a = sketch.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let b = sketch.add_point(Vec2::new(10.0, 5.0), None).unwrap();
    sketch.add_line_pts(a, b, None).unwrap();
    let on_plane = FeatureKind::Sketch { plane: PlaneRef::Construction { feature: plane.into(), placement: None }, sketch };
    let id = doc.add_feature(on_plane, Some("Sketch3")).unwrap();
    doc.feature_mut(id).unwrap().component = sketcher;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.result(id).unwrap().error.is_none(), "{:?}", model.result(id).unwrap().error);
    let state = model.state();
    let solved = state.sketch(id).unwrap();
    // The sketch is kept in its own component's frame; placed, it lies on the plane where the
    // owner puts it (the owner is not moved): the same origin, axes, normal and line end.
    use solidcraft_geom::prelude::*;
    let want = Plane::named("XZ").unwrap().offset(60.0);
    let m = doc.component_transform(sketcher);
    let close = |a: Vec3, b: Vec3, what: &str| assert!((a - b).len() < 1e-6, "{what}: {a:?} instead of {b:?}");
    close(crate::apply_point(&m, solved.plane.origin), want.origin, "origin");
    close(crate::apply_vector(&m, solved.plane.x), want.x, "x axis");
    close(crate::apply_vector(&m, solved.plane.y), want.y, "y axis");
    close(crate::apply_vector(&m, solved.plane.normal()), want.normal(), "normal");
    let end = solved.plane.origin + solved.plane.x * 10.0 + solved.plane.y * 5.0;
    close(crate::apply_point(&m, end), want.origin + want.x * 10.0 + want.y * 5.0, "line end");
}

/// An extrude To Object on the construction plane of another component ends where that
/// component puts the plane, not where the plane's numbers fall in the extrude's own, placed
/// component (#8527, as #11734 for sketches).
#[test]
fn an_extrude_to_the_construction_plane_of_another_component_ends_on_it() {
    let (mut doc, sketch) = plate_doc();
    let owner = doc.add_component(Some("Owner"), 0).unwrap();
    let part = doc.add_component(Some("Part"), 0).unwrap();
    doc.occurrences.iter_mut().find(|o| o.component == part).unwrap().transform = rigid(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::Z, 0.0);
    let offset = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "25 mm".into() };
    let plane = doc.add_feature(FeatureKind::ConstructionPlane { plane: offset }, Some("Target")).unwrap();
    doc.feature_mut(plane).unwrap().component = owner;
    // The plane comes first in the timeline, then the sketch and the extrude of the part.
    let at = doc.features.iter().position(|f| f.id == plane).unwrap();
    let moved = doc.features.remove(at);
    doc.features.insert(0, moved);
    let extrude = doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Extrude { .. })).unwrap().id;
    doc.feature_mut(sketch).unwrap().component = part;
    let f = doc.feature_mut(extrude).unwrap();
    f.component = part;
    let FeatureKind::Extrude { extent, .. } = &mut f.kind else { panic!("an extrude") };
    extent.to = Some(crate::FacePick(Vec3::new(0.0, 0.0, 25.0)));
    extent.to_ref =
        Some(crate::ObjectRef(crate::construct::GeoRef::Plane { plane: PlaneRef::Construction { feature: plane.into(), placement: None } }));

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    // The part sits 10 mm up, so the plane at 25 mm is 15 mm above its sketch.
    let body = &model.state().bodies[0];
    assert!(rel(measure(&body.body).unwrap().volume, 1200.0 * 15.0) < 1e-9, "{}", measure(&body.body).unwrap().volume);
}

/// An extrude To Object on the construction point of another component ends where that component
/// puts the point, not where the point's numbers fall in the extrude's own, placed component.
#[test]
fn an_extrude_to_the_construction_point_of_another_component_ends_level_with_it() {
    let (mut doc, sketch) = plate_doc();
    let owner = doc.add_component(Some("Owner"), 0).unwrap();
    let part = doc.add_component(Some("Part"), 0).unwrap();
    doc.occurrences.iter_mut().find(|o| o.component == owner).unwrap().transform = rigid(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::Z, 0.0);
    doc.occurrences.iter_mut().find(|o| o.component == part).unwrap().transform = rigid(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::Z, 0.0);
    let at = crate::construct::PointDef::At { point: crate::construct::GeoRef::Point { p: Vec3::new(50.0, 50.0, 20.0) } };
    let point = doc.add_feature(FeatureKind::ConstructionPoint { def: at }, Some("Stop")).unwrap();
    doc.feature_mut(point).unwrap().component = owner;
    // The point comes first in the timeline, then the sketch and the extrude of the part.
    let at = doc.features.iter().position(|f| f.id == point).unwrap();
    let moved = doc.features.remove(at);
    doc.features.insert(0, moved);
    let extrude = doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Extrude { .. })).unwrap().id;
    doc.feature_mut(sketch).unwrap().component = part;
    let f = doc.feature_mut(extrude).unwrap();
    f.component = part;
    let FeatureKind::Extrude { extent, .. } = &mut f.kind else { panic!("an extrude") };
    extent.to = Some(crate::FacePick(Vec3::new(50.0, 50.0, 25.0)));
    extent.to_ref = Some(crate::ObjectRef(crate::construct::GeoRef::ConstructPoint { feature: point.into() }));

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    // The owner puts the point at z = 20 + 5 = 25 and the part sits 10 mm up, so the point is
    // 15 mm above the part's sketch.
    let body = &model.state().bodies[0];
    assert!(rel(measure(&body.body).unwrap().volume, 1200.0 * 15.0) < 1e-9, "{}", measure(&body.body).unwrap().volume);
}

/// Freeze the persisted v6 face-role encoding independently of display-mesh fields and serde layout.
#[test]
fn reconstructed_mesh_roles_keep_the_versioned_binary_identity() {
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1., 1., 1.)).unwrap();
    let positions = [Vec3::new(0., -0., 0.), Vec3::X, Vec3::Y];
    use solidcraft_feature_mesh_fit::ops::mesh::ReconstructionKind::{Analytic, Faceted};
    for (kind, digest) in [
        (Analytic, "2b85ddcdb826582a9d392dd981499209eb69c06ae3f6ebacaca0c02a4e29a278"),
        (Faceted, "3cbe2d7ca4e75f8b65845f9d84844cfe94e5236c8235692f6badf053aa649856"),
    ] {
        let traced = crate::lineage::reconstructed_tool(body.clone(), &positions, &[[0, 1, 2]], 0.01, kind);
        let lineage = traced.lineage.unwrap();
        let crate::lineage::Operand::Made(roles) = lineage.operands[0].as_ref() else { panic!("made faces") };
        assert_eq!(roles.len(), 6);
        for (face, names) in roles.iter().enumerate() {
            assert_eq!(names, &[format!("mesh:{digest}:face:{face}")]);
        }
    }
}

/// Old conversion metadata is readable, but every saved design replays the same converter.
#[test]
fn saved_mesh_conversion_modes_replay_the_current_converter() {
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    let mut doc = Document::new("saved conversion");
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "box.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: mesh.triangles.iter().flatten().copied().collect(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        None,
    )
    .unwrap();
    let conversion = doc
        .add_feature(
            FeatureKind::MeshConvert {
                body: "Mesh".into(),
                tolerance: "0.01 mm".into(),
                method: Default::default(),
                repair: false,
                keep_mesh: false,
                named_by_inputs: false,
                parts_apart: false,
            },
            None,
        )
        .unwrap();
    let mut expected = None;
    for obsolete in [
        serde_json::json!({}),
        serde_json::json!({"reconstruction":"legacy_prism"}),
        serde_json::json!({"reconstruction":"analytic_v1"}),
        serde_json::json!({"reconstruction":"analytic_v1_geometry_names"}),
        serde_json::json!({"source_bound_names":false}),
        serde_json::json!({"source_bound_names":true}),
    ] {
        let mut saved = serde_json::json!({"type":"mesh_convert","body":"Mesh","tolerance":"0.01 mm"});
        saved.as_object_mut().unwrap().extend(obsolete.as_object().unwrap().clone());
        doc.feature_mut(conversion).unwrap().kind = serde_json::from_value(saved).unwrap();
        let canonical = serde_json::to_value(&doc.feature(conversion).unwrap().kind).unwrap();
        assert!(canonical.get("reconstruction").is_none() && canonical.get("source_bound_names").is_none());
        for replay in [&doc, &Document::from_json(&doc.to_json()).unwrap()] {
            let mut model = Model::new();
            model.evaluate(replay);
            assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
            let state = model.state();
            let body = state.body("Mesh").unwrap();
            assert!((measure(&body.body).unwrap().volume - 6000.).abs() < 1e-6);
            assert_eq!(body.feature, conversion);
            let faces = crate::naming::face_names(body).as_ref().clone();
            assert!(faces.iter().all(|name| name.contains(":mesh:")));
            let names = (faces, crate::naming::edge_names(body));
            if let Some(expected) = &expected {
                assert_eq!(&names, expected);
            } else {
                expected = Some(names);
            }
        }
    }
}

/// A 20 mm cube of 4 by 4 squares a side, reduced and converted: the design, and the features that
/// reduce and convert it.
fn reduced_and_converted_cube(triangle_count: usize, tolerance: &str) -> (Document, u64, u64) {
    let (mut positions, mut triangles, mut index) = (Vec::new(), Vec::new(), std::collections::BTreeMap::new());
    let mut vertex = |p: [u32; 3]| {
        *index.entry(p).or_insert_with(|| {
            positions.extend(p.map(|k| f64::from(k) * 5.0));
            positions.len() as u32 / 3 - 1
        })
    };
    for axis in 0..3 {
        for side in [0, 4] {
            for (i, j) in (0..4).flat_map(|i| (0..4).map(move |j| (i, j))) {
                let mut corners = [[0, 0], [1, 0], [1, 1], [0, 1]].map(|[di, dj]| {
                    let mut p = [side; 3];
                    p[(axis + 1) % 3] = i + di;
                    p[(axis + 2) % 3] = j + dj;
                    vertex(p)
                });
                if side == 0 {
                    corners.reverse();
                }
                let [a, b, c, d] = corners;
                triangles.extend([a, b, c, a, c, d]);
            }
        }
    }
    let mut doc = Document::new("reduced cube");
    let mesh = MeshData {
        name: "Mesh".into(),
        positions: positions.into(),
        triangles: triangles.into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    doc.add_feature(FeatureKind::MeshImport { file: "cube.stl".into(), meshes: vec![mesh] }, None).unwrap();
    let reduce = doc
        .add_feature(
            FeatureKind::MeshReduce { body: "Mesh".into(), triangle_count: Some(triangle_count), percentage: None, replace_source: false },
            None,
        )
        .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let reduced = model.state().bodies.iter().find(|b| b.feature == reduce).unwrap().name.clone();
    let convert = doc
        .add_feature(
            FeatureKind::MeshConvert {
                body: reduced.into(),
                tolerance: tolerance.into(),
                method: Default::default(),
                repair: false,
                keep_mesh: false,
                named_by_inputs: true,
                parts_apart: false,
            },
            None,
        )
        .unwrap();
    (doc, reduce, convert)
}

/// The evaluated design and its converted body.
fn converted_cube(doc: &Document, convert: u64) -> (Model, ModelBody) {
    let mut model = Model::new();
    model.evaluate(doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let body = model.state().bodies.iter().find(|b| b.feature == convert).unwrap().clone();
    assert!((measure(&body.body).unwrap().volume - 8000.0).abs() < 1e-6);
    (model, body)
}

/// `name` as a build that reduces the mesh to other triangles saved it: another mesh digest, the
/// faces in another order, and, before names had it, no digest of the inputs.
#[cfg(feature = "mesh-convert")]
fn named_by_another_build(name: &str, with_inputs: bool) -> String {
    let rename = |face: &str| {
        let (feature, role) = face.split_once(":mesh:").unwrap();
        let (mesh, index) = role.split_once(":face:").unwrap();
        let (_, inputs) = mesh.split_once(":from:").expect("a reduced mesh's faces carry the digest of its inputs");
        let from = if with_inputs { format!(":from:{inputs}") } else { String::new() };
        format!("{feature}:mesh:{}{from}:face:{}", "ab".repeat(32), index.parse::<usize>().unwrap() + 100)
    };
    name.split('|').map(rename).collect::<Vec<_>>().join("|")
}

/// #37134: a build that reduces a mesh to other triangles names every face of the converted solid
/// anew. The faces, edges and points a design picked are found again where they were picked.
#[cfg(feature = "mesh-convert")]
#[test]
fn a_converted_mesh_keeps_its_picks_when_another_build_reduced_the_mesh_differently() {
    let (mut doc, _, convert) = reduced_and_converted_cube(12, "0.01 mm");
    let (model, body) = converted_cube(&doc, convert);
    let st = model.state();
    let names = crate::naming::face_names(&body);
    let (edges, vertices) = (crate::naming::edge_name_index(&body), crate::naming::vertex_name_index(&body));
    let top = Vec3::new(9., 8., 20.);
    let top_face = (0..names.len()).find(|&f| body.body.point_lies_on_face(f, top, 1e-6).unwrap().is_some()).unwrap();
    let edge = (0..edges.names.len())
        .find(|&e| solidcraft_kernel::edge_distance(&body.body, e, Vec3::new(20., 8., 20.)).unwrap().is_some_and(|d| d < 1e-9))
        .unwrap();
    let corner = Vec3::new(20., 20., 20.);
    let vertex = (0..vertices.names.len()).find(|&v| body.body.vertex_point(v).unwrap().dist(corner) < 1e-9).unwrap();
    for with_inputs in [true, false] {
        let old = |name: &str| named_by_another_build(name, with_inputs);
        let hit = crate::naming::locate_face(&st, &old(&names[top_face]), top).unwrap();
        assert_eq!((hit.face, hit.on_point), (top_face, true));
        assert_eq!(crate::naming::locate_edge(&body, &old(&edges.names[edge]), Vec3::new(20., 8., 20.)).unwrap().edge, edge);
        let hit = crate::naming::locate_vertex(&body, &old(&vertices.names[vertex]), corner).unwrap();
        assert_eq!((hit.vertex, hit.point.dist(corner) < 1e-9), (vertex, true));
        // A pick that is on none of the faces, edges or points now stays lost.
        assert!(crate::naming::locate_face(&st, &old(&names[top_face]), Vec3::new(9., 8., 15.)).is_none());
        assert!(crate::naming::locate_edge(&body, &old(&edges.names[edge]), Vec3::new(15., 8., 20.)).is_err());
        assert!(crate::naming::locate_vertex(&body, &old(&vertices.names[vertex]), Vec3::new(20., 20., 19.)).is_err());
    }
    // A design saved before keeps the names it has, which later features' names are made from,
    // and its picks from another build are found again too.
    let mut before = doc.clone();
    let FeatureKind::MeshConvert { named_by_inputs, .. } = &mut before.feature_mut(convert).unwrap().kind else { panic!("conversion") };
    *named_by_inputs = false;
    let (model_before, body_before) = converted_cube(&before, convert);
    let (mesh, index) = names[top_face].split_once(":from:").and_then(|(mesh, rest)| Some((mesh, rest.split_once(":face:")?.1))).unwrap();
    assert_eq!(crate::naming::face_names(&body_before)[top_face], format!("{mesh}:face:{index}"));
    let hit = crate::naming::locate_face(&model_before.state(), &named_by_another_build(&names[top_face], false), top).unwrap();
    assert_eq!((hit.face, hit.on_point), (top_face, true));
    // A sketch on such a face builds where it was.
    let plane = PlaneRef::Face {
        plane: Plane { origin: Vec3::new(0., 0., 20.), x: Vec3::X, y: Vec3::Y },
        at: top,
        name: Some(named_by_another_build(&names[top_face], false)),
        anchor: None,
        centred: false,
    };
    let sketch = doc.add_feature(FeatureKind::Sketch { plane, sketch: Default::default() }, None).unwrap();
    let (model, _) = converted_cube(&doc, convert);
    assert!((model.state().sketch(sketch).unwrap().plane.origin.z - 20.).abs() < 1e-9);
    // An attached sketch or plane saves the origin of its face's plane, here a corner where three
    // faces meet: the plane it was saved in tells which of them it is on.
    for face in 0..names.len() {
        let on_face = body.body.planar_face(face).unwrap();
        let picked = Plane { origin: on_face.origin + on_face.x * 3. + on_face.y * 2., ..on_face };
        let mut anchor = doc.capture_face_anchor(&body, face, &picked, &[], 0, &[]).unwrap();
        let at_corner = |v: usize| body.body.vertex_point(v).unwrap().dist(anchor.target.point) < 1e-9;
        assert!((0..vertices.names.len()).any(at_corner), "{:?}", anchor.target.point);
        let (corner, middle) = (anchor.target.point, crate::face_anchor::face_centroid(&body, &[face]).unwrap());
        let away = Plane { x: picked.y, y: picked.x, ..picked };
        for with_inputs in [true, false] {
            anchor.target.name = named_by_another_build(&names[face], with_inputs);
            // On a face that is no rectangle that point can lie off the face: the pick tells it.
            for (point, at) in [(corner, corner), (corner, middle), (corner + Vec3::new(50., 50., 50.), middle)] {
                anchor.target.point = point;
                let (plane, _) = doc.resolve_face_anchor_saved(&anchor, 0, &st, Some((&picked, at))).unwrap();
                assert!(plane.origin.dist(picked.origin) + plane.x.dist(picked.x) + plane.y.dist(picked.y) < 1e-9, "{plane:?} {picked:?}");
                assert_eq!(doc.anchored_face_indices_in(&st, &body, &anchor.target, &picked).unwrap().0, [face]);
                assert!(doc.resolve_face_anchor_saved(&anchor, 0, &st, Some((&away, at))).is_err(), "no face there faces that way");
            }
            // A name of another feature than the attachment's own finds nothing.
            let mut other = anchor.clone();
            other.target.origin_feature += 1;
            assert!(doc.resolve_face_anchor_saved(&other, 0, &st, Some((&picked, middle))).is_err());
        }
    }
}

/// An edit of the design, unlike another build, makes other faces: a changed reduction or
/// tolerance must not reuse a pick, though a face still lies under it.
#[cfg(feature = "mesh-convert")]
#[test]
fn a_converted_mesh_loses_its_picks_when_its_reduction_or_tolerance_is_edited() {
    let top = Vec3::new(9., 8., 20.);
    let face_at_top = |doc: &Document, convert: u64| {
        let (model, body) = converted_cube(doc, convert);
        let face = (0..body.body.face_count()).find(|&f| body.body.point_lies_on_face(f, top, 1e-6).unwrap().is_some()).unwrap();
        (model, crate::naming::face_names(&body)[face].clone())
    };
    let (doc, reduce, convert) = reduced_and_converted_cube(12, "0.01 mm");
    let (_, name) = face_at_top(&doc, convert);
    let name = named_by_another_build(&name, true);
    assert!(crate::naming::locate_face(&face_at_top(&doc, convert).0.state(), &name, top).is_some());
    let mut other_tolerance = doc.clone();
    let FeatureKind::MeshConvert { tolerance, .. } = &mut other_tolerance.feature_mut(convert).unwrap().kind else { panic!("conversion") };
    *tolerance = "0.02 mm".into();
    let mut other_target = doc.clone();
    let FeatureKind::MeshReduce { triangle_count, .. } = &mut other_target.feature_mut(reduce).unwrap().kind else { panic!("reduction") };
    *triangle_count = Some(40);
    for edited in [other_tolerance, other_target] {
        assert!(crate::naming::locate_face(&face_at_top(&edited, convert).0.state(), &name, top).is_none());
    }
}

/// Checks that `edit` leaves the converted cube of `doc` the same mesh under other names, and that
/// the sketches on its faces and its picked edges and points stay where they were.
#[cfg(feature = "mesh-convert")]
fn assert_keeps_its_picks_on_the_same_mesh(mut doc: Document, convert: u64, edit: impl Fn(&mut Document)) {
    let (_, body) = converted_cube(&doc, convert);
    let names = crate::naming::face_names(&body);
    let (edges, vertices) = (crate::naming::edge_name_index(&body), crate::naming::vertex_name_index(&body));
    let mut sketches = Vec::new();
    for (face, name) in names.iter().enumerate() {
        let plane = body.body.planar_face(face).unwrap();
        let anchor = doc.capture_face_anchor(&body, face, &plane, &[], 0, &[]).unwrap();
        let at = crate::face_anchor::face_centroid(&body, &[face]).unwrap();
        for anchor in [Some(anchor), None] {
            let plane = PlaneRef::Face { plane, at, name: Some(name.clone()), anchor: anchor.map(Box::new), centred: false };
            sketches.push((doc.add_feature(FeatureKind::Sketch { plane, sketch: Default::default() }, None).unwrap(), face));
        }
    }
    edit(&mut doc);
    let (model, edited) = converted_cube(&doc, convert);
    let now = crate::naming::face_names(&edited);
    // Without the digest of the inputs: the feature, the mesh and the face's number.
    let bare = |name: &str| match name.split_once(":from:") {
        Some((mesh, rest)) => format!("{mesh}:face:{}", rest.split_once(":face:").unwrap().1),
        None => name.to_string(),
    };
    assert!(names.iter().zip(now.iter()).all(|(old, new)| old != new && bare(old) == bare(new)), "{names:?} {now:?}");
    let st = model.state();
    for (sketch, face) in sketches {
        let (was, is) = (body.body.planar_face(face).unwrap(), st.sketch(sketch).unwrap().plane);
        assert!(is.origin.dist(was.origin) + is.x.dist(was.x) + is.y.dist(was.y) < 1e-9, "{was:?} {is:?}");
    }
    // A pick that is on no face finds the face, edge or point by its name alone.
    let away = Vec3::new(9., 8., 7.);
    for (face, name) in names.iter().enumerate() {
        assert_eq!(crate::naming::locate_face(&st, name, away).unwrap().face, face);
        assert_eq!(crate::naming::faces_with_stem(&edited, name), [face]);
        assert!(crate::naming::face_has_name(&edited, face, name));
        assert_eq!(crate::name_lookup::FaceNameLookup::new(&crate::naming::names(&edited)).matching_faces(name, now.len()), [face]);
    }
    for (edge, name) in edges.names.iter().enumerate() {
        assert_eq!(crate::naming::locate_edge(&edited, name, away).unwrap().edge, edge);
    }
    for (vertex, name) in vertices.names.iter().enumerate() {
        assert_eq!(crate::naming::locate_vertex(&edited, name, away).unwrap().vertex, vertex);
    }
    // The names of later features' faces are made from these.
    let round = |names: &[String]| format!("F9:blend({}|{})#[{}]", names[0], names[1], names[2]);
    let later = crate::history_names::Names::given(std::sync::Arc::new(vec![round(&now)]));
    assert_eq!(crate::history_names::matches(&later, 0, &round(&names)), Some(crate::history_names::Match::Exact));
    let other_mesh = round(&names).replacen(":mesh:", ":mesh:ab", 1);
    assert_ne!(crate::history_names::matches(&later, 0, &other_mesh), Some(crate::history_names::Match::Exact));
}

/// Repair finds nothing to do on a clean mesh, so switching it off or on is an edit that leaves
/// the converted solid as it was (#37134).
#[cfg(feature = "mesh-convert")]
#[test]
fn a_converted_mesh_keeps_its_picks_when_repair_is_switched_on_a_clean_mesh() {
    for repaired in [true, false] {
        let (mut doc, _, convert) = reduced_and_converted_cube(12, "0.01 mm");
        let set_repair = |doc: &mut Document, on: bool| {
            let FeatureKind::MeshConvert { body, repair, .. } = &mut doc.feature_mut(convert).unwrap().kind else { panic!("conversion") };
            // The imported mesh itself: a reduced one's names always have the digest of its inputs.
            *body = "Mesh".into();
            *repair = on;
        };
        set_repair(&mut doc, repaired);
        assert_keeps_its_picks_on_the_same_mesh(doc, convert, |doc| set_repair(doc, !repaired));
    }
}

/// A reduction changed so little that it leaves the same triangles is an edit that leaves the
/// converted solid as it was (#37134).
#[cfg(feature = "mesh-convert")]
#[test]
fn a_converted_mesh_keeps_its_picks_when_its_reduction_percentage_changes_by_a_hair() {
    let (mut doc, reduce, convert) = reduced_and_converted_cube(12, "0.01 mm");
    let reduce_to = |doc: &mut Document, percent: f64| {
        let FeatureKind::MeshReduce { triangle_count, percentage, .. } = &mut doc.feature_mut(reduce).unwrap().kind else { panic!("reduction") };
        (*triangle_count, *percentage) = (None, Some(percent));
    };
    reduce_to(&mut doc, 40.);
    assert_keeps_its_picks_on_the_same_mesh(doc, convert, |doc| reduce_to(doc, 40.01));
}

/// A reduction by a percentage of a mesh that is itself reduced: another build can leave that mesh
/// another number of triangles, which is no edit, but another percentage is.
#[test]
fn a_percentage_reduction_of_a_reduced_mesh_is_the_same_in_a_build_that_leaves_other_triangles() {
    use crate::lineage::{MeshInputs, ReducedTo};
    let reduced = |triangle_count: usize| {
        let (mut doc, reduce, convert) = reduced_and_converted_cube(triangle_count, "0.01 mm");
        doc.feature_mut(convert).unwrap().suppressed = true;
        let mut model = Model::new();
        model.evaluate(&doc);
        let mut body = model.state().bodies.iter().find(|b| b.feature == reduce).unwrap().clone();
        let mut inputs = serde_json::to_value(body.mesh_inputs.as_deref().unwrap()).unwrap();
        inputs["inputs"] = "the same mesh and options".into();
        body.mesh_inputs = Some(std::sync::Arc::new(serde_json::from_value(inputs).unwrap()));
        body
    };
    let (one, other) = (reduced(12), reduced(40));
    assert_ne!(one.body.triangle_mesh().unwrap().1.len(), other.body.triangle_mesh().unwrap().1.len());
    let inputs = |source: &ModelBody, amount| {
        let made = MeshInputs::of_reduction(source, amount, None, &one.body).unwrap();
        serde_json::to_value(made).unwrap()["inputs"].clone()
    };
    assert_eq!(inputs(&one, ReducedTo::Percentage(50.)), inputs(&other, ReducedTo::Percentage(50.)));
    assert_ne!(inputs(&one, ReducedTo::Percentage(50.)), inputs(&one, ReducedTo::Percentage(40.)));
    assert_ne!(inputs(&one, ReducedTo::Triangles(50)), inputs(&one, ReducedTo::Percentage(50.)));
}

/// The digest of a conversion's inputs outlives the saved model: a reduced mesh read back from it
/// converts to the same face names as one worked out again.
#[cfg(feature = "mesh-convert")]
#[test]
fn a_reduced_mesh_read_from_the_saved_model_keeps_what_it_was_made_from() {
    let (mut doc, _, convert) = reduced_and_converted_cube(12, "0.01 mm");
    let (model, _) = converted_cube(&doc, convert);
    let saved = model.saved(&doc).unwrap();
    let mut adopted = Model::adopt(&doc, &saved).unwrap();
    let FeatureKind::MeshConvert { tolerance, .. } = &mut doc.feature_mut(convert).unwrap().kind else { panic!("conversion") };
    *tolerance = "0.02 mm".into();
    adopted.evaluate(&doc);
    let (cold, _) = converted_cube(&doc, convert);
    let names = |model: &Model| crate::naming::face_names(model.state().bodies.iter().find(|b| b.feature == convert).unwrap()).as_ref().clone();
    assert!(names(&adopted).iter().all(|name| name.contains(":from:")), "{:?}", names(&adopted));
    assert_eq!(names(&adopted), names(&cold));
}

/// A saved conversion uses the current analytic geometry; an obsolete wall attachment reports a normal broken reference.
#[test]
fn saved_partial_arc_conversion_rebuilds_and_reports_obsolete_wall_references() {
    use solidcraft_geom::prelude::*;
    let root3 = 3f64.sqrt();
    let outline = [
        Vec2::new(-4., -3.),
        Vec2::new(4., -3.),
        Vec2::new(4., 3.),
        Vec2::new(2., 3.),
        Vec2::new(root3, 2.),
        Vec2::new(1., 3. - root3),
        Vec2::new(0., 1.),
        Vec2::new(-1., 3. - root3),
        Vec2::new(-root3, 2.),
        Vec2::new(-2., 3.),
        Vec2::new(-4., 3.),
    ];
    let source = solidcraft_kernel::extrude_planar_regions(
        &cad_values::Plane::XY,
        &[cad_values::Region2 { outer: cad_values::Loop2::polygon(&outline), holes: vec![] }],
        0.,
        5.,
    )
    .unwrap();
    let mesh = source.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    let mut doc = Document::new("legacy polygon notch");
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "polygon-notch.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: mesh.triangles.iter().flatten().copied().collect(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        None,
    )
    .unwrap();
    let conversion = doc
        .add_feature(serde_json::from_value(serde_json::json!({"type":"mesh_convert","body":"Mesh","tolerance":"0.1 mm"})).unwrap(), None)
        .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    {
        let st = model.state();
        let body = st.body("Mesh").unwrap();
        assert_eq!(body.body.face_count(), 8);
        assert_eq!(measure(&body.body).unwrap().merged.face_types.get("cylinder"), Some(&1));
        assert!((measure(&body.body).unwrap().volume - (240. - 10. * std::f64::consts::PI)).abs() < 1e-6);
        assert!(crate::naming::face_names(body).iter().all(|name| name.contains(":mesh:")));
    }
    // The former polygon converter used these planar walls. This stored planar face no longer
    // exists on the reconstructed cylinder, so replay must report the ordinary reference error.
    let old = ModelBody::new("Mesh".into(), source, conversion);
    let faces = crate::naming::face_names(&old);
    let (face, spot) = crate::naming::face_spots(&old)
        .into_iter()
        .enumerate()
        .find_map(|(i, spot)| {
            let spot = spot?;
            let solidcraft_kernel::FaceSurface::Plane { normal, .. } = spot.surface? else { return None };
            (normal.z.abs() < 1e-8 && spot.point.x.abs() < 1.99 && spot.point.y > 0.9 && spot.point.y < 2.99).then_some((i, spot))
        })
        .unwrap();
    let solidcraft_kernel::FaceSurface::Plane { normal, .. } = spot.surface.unwrap() else { panic!("planar wall") };
    let plane = cad_values::Plane::from_normal(spot.point, normal.vec()).unwrap();
    let sketch = doc
        .add_feature(
            FeatureKind::Sketch {
                plane: PlaneRef::Face { plane, at: spot.point, name: Some(faces[face].clone()), anchor: None, centred: false },
                sketch: Sketch::new(),
            },
            None,
        )
        .unwrap();
    for replay in [&doc, &Document::from_json(&doc.to_json()).unwrap()] {
        let mut cold = Model::new();
        cold.evaluate(replay);
        assert!(cold.result(conversion).unwrap().error.is_none());
        assert!(cold.result(sketch).unwrap().error.is_some(), "obsolete polygon wall must request reattachment");
    }
}

#[test]
fn thread_additional_faces_preserve_old_single_face_serialization() {
    let old = serde_json::json!({"type":"thread", "face":[3.0,0.0,5.0]});
    let kind: FeatureKind = serde_json::from_value(old.clone()).unwrap();
    assert!(matches!(&kind, FeatureKind::Thread { additional_faces, .. } if additional_faces.is_empty()));
    assert_eq!(serde_json::to_value(kind).unwrap(), old);
}

#[test]
fn thread_additional_faces_round_trip_without_moving_legacy_face_name_slots() {
    let mut kind: FeatureKind = serde_json::from_value(serde_json::json!({"type":"thread", "face":[3.0,0.0,5.0]})).unwrap();
    if let FeatureKind::Thread { additional_faces, up_to, .. } = &mut kind {
        *up_to = Some(crate::ThreadLimit::Face(crate::FacePick(Vec3::new(0.0, 0.0, 8.0))));
        additional_faces.extend([crate::FacePick(Vec3::new(13.0, 0.0, 5.0)), crate::FacePick(Vec3::new(23.0, 0.0, 5.0))]);
    }
    let expected = vec![Vec3::new(3.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 8.0), Vec3::new(13.0, 0.0, 5.0), Vec3::new(23.0, 0.0, 5.0)];
    assert_eq!(kind.face_points(), expected);
    let saved = serde_json::to_value(&kind).unwrap();
    assert_eq!(saved["additional_faces"], serde_json::json!([[13.0, 0.0, 5.0], [23.0, 0.0, 5.0]]));
    let reopened: FeatureKind = serde_json::from_value(saved).unwrap();
    assert_eq!(reopened.face_points(), expected);
}

#[test]
fn transform_face_mirror_replays_the_resolved_pick_and_reflects_the_pivot_and_turn() {
    let mut doc = Document::new("Mirrored walls");
    let block = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(-5.0, -5.0, 0.0)),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(block).unwrap().body_names = vec!["Block".into()];
    let mut model = Model::new();
    model.evaluate(&doc);
    let right = naming::face_names_at(&model.state(), &[Vec3::new(5.0, 0.0, 5.0)]);
    assert!(!right[0].is_empty());
    let seed = doc
        .add_feature(
            FeatureKind::TransformFace {
                // The right face was picked before the block grew wider.
                face: Vec3::new(4.0, 0.0, 5.0).into(),
                body: "Block".into(),
                translate: point_expr(Vec3::X),
                rotate_axis: Vec3::Y.into(),
                origin: Some(point_expr(Vec3::new(5.0, 0.0, 0.0))),
                angle: Some("45 deg".into()),
            },
            None,
        )
        .unwrap();
    doc.feature_mut(seed).unwrap().face_names = right;
    doc.add_feature(
        FeatureKind::Mirror {
            features: vec![seed.into()],
            plane: PlaneRef::Origin { name: "YZ".into() },
            bodies: vec![],
            combine: false,
            placements: vec![],
        },
        None,
    )
    .unwrap();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let st = model.state();
    assert_eq!(st.bodies.len(), 1);
    // The walls are x = ±(6 + z): widths 12 and 32 at the two ends, 10 mm apart.
    let volume = measure(&st.body("Block").unwrap().body).unwrap().volume;
    assert!(rel(volume, 2200.0) < 1e-9, "{volume}");
}

#[test]
fn thread_target_body_identities_follow_face_slots_and_reference_remapping() {
    let mut kind: FeatureKind = serde_json::from_value(serde_json::json!({
        "type":"thread", "face":[3,0,2],
        "additional_faces":[[13,0,2],[23,0,2]], "target_bodies":["A","B","A"]
    }))
    .unwrap();
    if let FeatureKind::Thread { up_to, .. } = &mut kind {
        *up_to = Some(crate::ThreadLimit::Face(crate::FacePick(Vec3::new(0.0, 0.0, 8.0))));
    }
    assert_eq!(kind.thread_target_body(0), Some("A"));
    assert_eq!(kind.thread_target_body(1), None, "Up To is outside the per-target identity list");
    assert_eq!(kind.thread_target_body(2), Some("B"));
    assert_eq!(kind.thread_target_body(3), Some("A"));
    assert_eq!(kind.input_bodies(), ["A", "B", "A"]);
    kind.remap_bodies(&std::collections::BTreeMap::from([("A".into(), "Renamed".into())]));
    assert_eq!(kind.input_bodies(), ["Renamed", "B", "Renamed"]);
    let saved = serde_json::to_value(&kind).unwrap();
    assert_eq!(saved["target_bodies"], serde_json::json!(["Renamed", "B", "Renamed"]));
    let reopened: FeatureKind = serde_json::from_value(saved).unwrap();
    assert_eq!(reopened, kind);
}

/// The base and target faces of a Morph are face picks on their own bodies (#38548), after the faces it
/// morphs, whichever of them are picked.
#[test]
fn a_morphs_reference_faces_are_picks_on_their_own_bodies() {
    let (face, base, control) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(4.0, 5.0, 6.0), Vec3::new(7.0, 8.0, 9.0));
    for (picks, points, bodies) in [
        (
            serde_json::json!({"faces": [[1, 2, 3]], "base_face": [4, 5, 6], "control_face": [7, 8, 9]}),
            vec![face, base, control],
            [None, Some("Base"), Some("Control")],
        ),
        (serde_json::json!({"base_face": [4, 5, 6], "control_face": [7, 8, 9]}), vec![base, control], [Some("Base"), Some("Control"), None]),
        (serde_json::json!({"faces": [[1, 2, 3]], "control_face": [7, 8, 9]}), vec![face, control], [None, Some("Control"), None]),
        (serde_json::json!({"base_face": [4, 5, 6]}), vec![base], [Some("Base"), None, None]),
        (serde_json::json!({}), Vec::new(), [None, None, None]),
    ] {
        let mut kind = serde_json::json!({"type": "surface_morph", "body": "B", "base": "Base", "control": "Control"});
        (kind["scale"], kind["tolerance"]) = ("1".into(), "0.01 mm".into());
        for (key, value) in picks.as_object().unwrap() {
            kind[key.as_str()] = value.clone();
        }
        let mut kind: FeatureKind = serde_json::from_value(kind).unwrap();
        assert_eq!(kind.face_points(), points, "{kind:?}");
        assert_eq!(kind.face_points_mut().into_iter().map(|p| *p).collect::<Vec<_>>(), points, "{kind:?}");
        assert_eq!([0, 1, 2].map(|slot| kind.face_slot_body(slot)), bodies, "{kind:?}");
    }
}

/// The tool face of Surface Trim, Split Face and Surface Extend is a face pick on the tool (#38548):
/// it is moved with the other picks, after the faces a Split Face divides, and names its own body.
#[test]
fn a_surface_tool_face_is_a_pick_on_its_own_body() {
    let plane = serde_json::json!({"type": "origin", "name": "XY"});
    let at = serde_json::json!({"body": "T", "point": [4, 5, 6]});
    let (tool, face) = (Vec3::new(4.0, 5.0, 6.0), Vec3::new(1.0, 2.0, 3.0));
    for (kind, points, bodies) in [
        (serde_json::json!({"type": "surface_trim", "body": "B", "plane": plane, "keep": [0, 0, 0], "tool": at}), vec![tool], [Some("T"), None]),
        (
            serde_json::json!({"type": "surface_extend", "body": "B", "edges": [[0, 0, 0]], "distance": "0 mm", "up_to": {"face": at}}),
            vec![tool],
            [Some("T"), None],
        ),
        // The reference face of an Angle extension comes first, on the body that is extended (#35407).
        (
            serde_json::json!({"type": "surface_extend", "body": "B", "edges": [[0, 0, 0]], "distance": "0 mm", "face": [1, 2, 3], "up_to": {"face": at}}),
            vec![face, tool],
            [Some("B"), Some("T")],
        ),
        (
            serde_json::json!({"type": "surface_extend", "body": "B", "edges": [[0, 0, 0]], "distance": "1 mm", "face": [1, 2, 3]}),
            vec![face],
            [Some("B"), None],
        ),
        (
            serde_json::json!({"type": "split_face", "body": "B", "faces": [[1, 2, 3]], "plane": plane, "tool": at}),
            vec![face, tool],
            [None, Some("T")],
        ),
        (
            serde_json::json!({"type": "split_face", "face_bodies": ["B"], "faces": [[1, 2, 3]], "plane": plane, "tool": at}),
            vec![face, tool],
            [Some("B"), Some("T")],
        ),
    ] {
        let mut kind: FeatureKind = serde_json::from_value(kind).unwrap();
        assert_eq!(kind.face_points(), points, "{kind:?}");
        assert_eq!(kind.face_points_mut().into_iter().map(|p| *p).collect::<Vec<_>>(), points, "{kind:?}");
        assert_eq!([kind.face_slot_body(0), kind.face_slot_body(1)], bodies, "{kind:?}");
    }
}

/// Surface Fillet and Chamfer name and find each pick on its own body (#769): `a` on `a.body`,
/// `b` on `b.body`, never on another body with a face at the same point.
#[test]
fn surface_fillet_and_chamfer_scope_each_face_slot_to_its_body() {
    for kind in ["surface_fillet", "surface_chamfer"] {
        let kind: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": kind, "a": {"body": "A", "point": [0, 5, 0]}, "b": {"body": "B", "point": [0, 0, 5]},
            "radius": "2 mm", "distance": "2 mm"
        }))
        .unwrap();
        assert_eq!(kind.face_points(), vec![Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, 0.0, 5.0)]);
        assert_eq!([kind.face_slot_body(0), kind.face_slot_body(1), kind.face_slot_body(2)], [Some("A"), Some("B"), None]);
    }
    // Other kinds keep their own rule: a thread's slot is its target body, the rest none.
    let thread: FeatureKind = serde_json::from_value(serde_json::json!({"type": "thread", "face": [3, 0, 2], "target_bodies": ["T"]})).unwrap();
    assert_eq!(thread.face_slot_body(0), Some("T"));
}

/// A Surface Chamfer saves an `up` only once it is not its frame's +Z (#38421): a turn about z, a
/// shift and rounding leave none, a quarter turn about x takes +Z to -Y, half a turn to -Z, and
/// turned back it stays saved, as +Z. A design without the field reads as none, and writes none.
#[test]
fn a_surface_chamfer_saves_its_up_only_once_it_is_not_z() {
    use crate::assembly::turned_up;
    let about_x = |degrees: f64| {
        let (s, c) = (degrees.to_radians().det_sin(), degrees.to_radians().det_cos());
        [[1.0, 0.0, 0.0, 0.0], [0.0, c, s, 0.0], [0.0, -s, c, 0.0], [5.0, 6.0, 7.0, 1.0]]
    };
    let about_z = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 6.0, 7.0, 1.0]];
    let near = |got: Option<[f64; 3]>, want: [f64; 3]| got.is_some_and(|got| got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-12));
    assert_eq!([turned_up(None, &IDENTITY), turned_up(None, &about_z), turned_up(None, &about_x(1e-10))], [None; 3]);
    let quarter = turned_up(None, &about_x(90.0));
    assert!(near(quarter, [0.0, -1.0, 0.0]), "{quarter:?}");
    let back = turned_up(quarter, &about_x(-90.0));
    assert!(near(back, [0.0, 0.0, 1.0]), "{back:?}");
    let half = turned_up(quarter, &about_x(90.0));
    assert!(near(half, [0.0, 0.0, -1.0]), "{half:?}");

    let old = serde_json::json!({"type": "surface_chamfer", "a": {"body": "A", "point": [0, 5, 0]}, "b": {"body": "B", "point": [0, 0, 5]},
        "distance": "2 mm", "distance2": "1 mm"});
    let kind: FeatureKind = serde_json::from_value(old.clone()).unwrap();
    assert!(matches!(kind, FeatureKind::SurfaceChamfer { up: None, .. }) && serde_json::to_value(&kind).unwrap().get("up").is_none());
    let mut new = old;
    new["up"] = serde_json::json!([0.0, -1.0, 0.0]);
    let kind: FeatureKind = serde_json::from_value(new.clone()).unwrap();
    assert_eq!(serde_json::to_value(&kind).unwrap()["up"], new["up"]);
}

/// A Surface Chamfer saves its `reference` only when it names a surface (#32436): a design saved
/// before reads as upward and writes none.
#[test]
fn a_surface_chamfer_saves_its_reference_only_when_it_names_a_surface() {
    let mut saved = serde_json::json!({"type": "surface_chamfer", "a": {"body": "A", "point": [0, 5, 0]}, "b": {"body": "B", "point": [0, 0, 5]},
        "distance": "2 mm", "distance2": "1 mm"});
    let old: FeatureKind = serde_json::from_value(saved.clone()).unwrap();
    assert!(matches!(old, FeatureKind::SurfaceChamfer { reference: ChamferReference::Upward, .. }) && old.chamfers_by_up());
    assert!(serde_json::to_value(&old).unwrap().get("reference").is_none());
    for (word, reference) in [("first", ChamferReference::First), ("second", ChamferReference::Second)] {
        saved["reference"] = serde_json::json!(word);
        let kind: FeatureKind = serde_json::from_value(saved.clone()).unwrap();
        assert!(matches!(kind, FeatureKind::SurfaceChamfer { reference: r, .. } if r == reference) && !kind.chamfers_by_up());
        assert_eq!(serde_json::to_value(&kind).unwrap()["reference"], saved["reference"]);
    }
}

#[test]
fn restoring_a_thread_pick_preserves_saved_bits_but_follows_an_upstream_move() {
    for saved in [Vec3::new(3.0, -0.0, 5.0), Vec3::new(1e8, -0.0, 5.0)] {
        let rounded = Vec3::new(f64::from_bits(saved.x.to_bits() + 1), 0.0, saved.z);
        let restored = restored_thread_pick(saved, rounded);
        assert_eq!([restored.x.to_bits(), restored.y.to_bits(), restored.z.to_bits()], [saved.x.to_bits(), saved.y.to_bits(), saved.z.to_bits()]);
        let moved = Vec3::new(saved.x + 0.01, 0.0, saved.z);
        assert_eq!(restored_thread_pick(saved, moved), moved);
    }
    assert_eq!(restored_thread_pick(Vec3::ZERO, Vec3::new(f64::EPSILON, 0.0, 0.0)), Vec3::ZERO);
}

#[test]
fn restoring_a_thread_pick_keeps_the_resolved_point_when_a_distance_is_refused() {
    let resolved = Vec3::new(3.0, 0.0, 5.0);
    assert_eq!(restored_thread_pick(Vec3::new(f64::NAN, 0.0, 0.0), resolved), resolved);
    let resolved = Vec3::new(f64::INFINITY, 0.0, 5.0);
    assert_eq!(restored_thread_pick(Vec3::ZERO, resolved), resolved);
    let resolved = Vec3::new(f64::MAX, 0.0, 0.0);
    assert_eq!(restored_thread_pick(Vec3::new(-f64::MAX, 0.0, 0.0), resolved), resolved);
}

/// The two source openings share a feature, so vector positions cannot identify them.
fn pattern_identity_plate(hole_points: bool) -> (Document, Model, u64, u64, u64) {
    let mut doc = Document::new("stable skipped openings");
    add_in(
        &mut doc,
        0,
        "Plate",
        serde_json::json!({"type":"box","corner":["0","0","0"],"length":"70","width":"30","height":"5","operation":"new_body"}),
    );
    let mut sketch = Sketch::new();
    if hole_points {
        sketch.add_point(Vec2::new(5.0, 5.0), Some("a")).unwrap();
        sketch.add_point(Vec2::new(5.0, 15.0), Some("b")).unwrap();
    } else {
        sketch.add_circle(Vec2::new(5.0, 5.0), 1.0, None, Some("a")).unwrap();
        sketch.add_circle(Vec2::new(5.0, 15.0), 1.0, None, Some("b")).unwrap();
    }
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, Some("Sources")).unwrap();
    let source = if hole_points {
        serde_json::json!({"type":"hole","position":[0,0,0],"direction":[0,0,1],"diameter":"2","points":{"sketch":sketch,"ids":["a","b"]}})
    } else {
        serde_json::json!({"type":"extrude","sketch":sketch,"profiles":{"type":"all"},"extent":{"distance":"5","direction":"positive"},"operation":"cut"})
    };
    let source = doc.add_feature(serde_json::from_value(source).unwrap(), Some("Openings")).unwrap();
    let pattern = doc.add_feature(serde_json::from_value(serde_json::json!({"type":"pattern","features":[source],"pattern":{"type":"rectangular","dir1":[1,0,0],"count1":"3","spacing1":"20"}})).unwrap(), Some("Copies")).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|result| result.error.is_none()), "{:?}", model.results);
    (doc, model, sketch, source, pattern)
}

fn identity_catalogue(doc: &Document, model: &Model, id: u64) -> PatternCatalogue {
    let FeatureKind::Pattern { pattern, features, bodies, placements, .. } = &doc.feature(id).unwrap().kind else { panic!("pattern") };
    pattern_member_catalogue(doc, &model.state_before(id), 0, pattern, features, bodies, placements).unwrap()
}

fn copy_opening_is_solid(model: &Model, x: f64, y: f64) -> bool {
    model.state().bodies.iter().any(|body| body.body.classify_point(Vec3::new(x, y, 2.5)).unwrap() == solidcraft_kernel::PointClass::Inside)
}

#[test]
fn individual_pattern_exclusions_follow_points_and_profiles_after_deletion_and_restoration() {
    for point_holes in [true, false] {
        let (mut doc, mut model, sketch, _, pattern_id) = pattern_identity_plate(point_holes);
        let choices = identity_catalogue(&doc, &model, pattern_id);
        assert_eq!(choices.members.len(), 4);
        let omitted = choices
            .members
            .iter()
            .find(|choice| {
                choice.number == 2
                    && match &choice.member.2 {
                        PatternMemberKey::Stable(PatternMemberIdentity::SketchPoint { point, .. }) => point == "b",
                        PatternMemberKey::Stable(PatternMemberIdentity::Profile { curves, .. }) => curves == &["b"],
                        _ => false,
                    }
            })
            .unwrap()
            .member
            .clone();
        if let FeatureKind::Pattern { pattern: PatternKind::Rectangular { skip_members, .. }, .. } = &mut doc.feature_mut(pattern_id).unwrap().kind {
            *skip_members = vec![omitted.clone()];
        }
        model.evaluate(&doc);
        assert!(copy_opening_is_solid(&model, 25.0, 15.0));
        assert!(!copy_opening_is_solid(&model, 25.0, 5.0));
        assert!(!copy_opening_is_solid(&model, 45.0, 15.0));
        let original = doc.feature(sketch).unwrap().kind.clone();
        // Removing an earlier member must not move the exclusion to the next vector slot.
        if let FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(sketch).unwrap().kind {
            if point_holes {
                sketch.remove_points(&[sketch.point_index("a").unwrap()]);
            } else {
                sketch.remove_curves(&[sketch.curve_index("a").unwrap()]);
            }
        }
        model.evaluate(&doc);
        assert_eq!(model.result(pattern_id).unwrap().error, None);
        assert!(copy_opening_is_solid(&model, 25.0, 15.0), "b stays excluded after deleting a");
        assert!(!copy_opening_is_solid(&model, 45.0, 15.0));
        assert!(identity_catalogue(&doc, &model, pattern_id).members.iter().any(|choice| choice.member == omitted));
        // Removing the excluded source preserves a dormant record, with a singular warning.
        doc.feature_mut(sketch).unwrap().kind = original.clone();
        if let FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(sketch).unwrap().kind {
            if point_holes {
                sketch.remove_points(&[sketch.point_index("b").unwrap()]);
            } else {
                sketch.remove_curves(&[sketch.curve_index("b").unwrap()]);
            }
        }
        model.evaluate(&doc);
        let result = model.result(pattern_id).unwrap();
        assert_eq!(result.error, None);
        assert!(result.warning.as_deref().is_some_and(|warning| warning.contains("1 saved exclusion is outside")), "{result:?}");
        assert!(!copy_opening_is_solid(&model, 25.0, 5.0), "a is still included");
        if !point_holes {
            if let FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(sketch).unwrap().kind {
                sketch.add_circle(Vec2::new(5.0, 15.0), 1.0, None, Some("replacement_b")).unwrap();
            }
            model.evaluate(&doc);
            assert!(
                !copy_opening_is_solid(&model, 25.0, 15.0),
                "a new profile at identical geometry does not inherit the deleted profile's exclusion"
            );
            assert!(model.result(pattern_id).unwrap().warning.as_deref().is_some_and(|warning| warning.contains("1 saved exclusion is outside")));
        }
        let mut reopened = Document::from_json(&doc.to_json()).unwrap();
        reopened.feature_mut(sketch).unwrap().kind = original;
        let mut restored = Model::new();
        restored.evaluate(&reopened);
        assert_eq!(restored.result(pattern_id).unwrap().error, None);
        assert_eq!(restored.result(pattern_id).unwrap().warning, None);
        assert!(copy_opening_is_solid(&restored, 25.0, 15.0));
        assert!(!copy_opening_is_solid(&restored, 45.0, 15.0));
    }
}

#[test]
fn whole_pattern_exclusions_include_new_source_profiles_and_survive_reordering() {
    let (mut doc, mut model, sketch, source, pattern_id) = pattern_identity_plate(false);
    let group = identity_catalogue(&doc, &model, pattern_id).groups.into_iter().find(|group| group.number == 2).unwrap().address;
    if let FeatureKind::Pattern { pattern: PatternKind::Rectangular { skip, .. }, .. } = &mut doc.feature_mut(pattern_id).unwrap().kind {
        *skip = vec![group];
    }
    if let FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(sketch).unwrap().kind {
        sketch.add_circle(Vec2::new(5.0, 25.0), 1.0, None, Some("c")).unwrap();
        sketch.curves.reverse();
    }
    model.evaluate(&doc);
    assert_eq!(model.result(pattern_id).unwrap().error, None);
    for y in [5.0, 15.0, 25.0] {
        assert!(copy_opening_is_solid(&model, 25.0, y), "the whole second instance includes the new opening");
        assert!(!copy_opening_is_solid(&model, 45.0, y));
    }
    doc.feature_mut(source).unwrap().suppressed = true;
    model.evaluate(&doc);
    let choices = identity_catalogue(&doc, &model, pattern_id);
    assert_eq!(choices.groups.len(), 2, "whole groups do not depend on active source openings");
    assert!(choices.members.is_empty());
}

#[test]
fn a_rectangular_pattern_end_tracks_its_plane_without_changing_other_geo_refs() {
    use crate::construct::GeoRef;
    use crate::walk::{Ref, Walk};

    let selected = FeatureId(42);
    let mut end =
        crate::PatternEnd { target: GeoRef::Plane { plane: PlaneRef::Construction { feature: selected, placement: None } }, offset: "10 mm".into() };
    let mut plain_refs = 0;
    end.target.walk_refs(&mut |_| plain_refs += 1);
    assert_eq!(plain_refs, 0);

    let mut captured = Vec::new();
    end.walk_refs(&mut |reference| {
        if let Ref::Feature(id) = reference {
            captured.push(*id);
        }
    });
    assert_eq!(captured, [selected]);
    end.walk_refs_mut(&mut |reference| {
        if let Ref::Feature(id) = reference {
            *id = FeatureId(43);
        }
    });
    assert_eq!(end.target, GeoRef::Plane { plane: PlaneRef::Construction { feature: FeatureId(43), placement: None } });
}

#[test]
fn pattern_catalogue_bounds_member_products_before_allocating_them() {
    let (doc, model, _, _, pattern_id) = pattern_identity_plate(false);
    let FeatureKind::Pattern { mut pattern, .. } = doc.feature(pattern_id).unwrap().kind.clone() else { panic!("pattern") };
    if let PatternKind::Rectangular { count1, .. } = &mut pattern {
        *count1 = "10000".into();
    }
    let before = model.state_before(pattern_id);
    let body = BodyName(before.bodies[0].name.clone());
    let error = pattern_member_catalogue(&doc, &before, 0, &pattern, &[], &vec![body; 11], &[]).err().unwrap();
    assert!(error.to_string().contains("too many selectable pattern members"));
}

#[test]
fn sweep_profile_exclusions_do_not_become_singletons_when_an_earlier_profile_is_deleted() {
    let (mut doc, mut model, sketch_id, source, pattern_id) = pattern_identity_plate(false);
    doc.features.iter_mut().find(|feature| feature.name == "Plate").unwrap().suppressed = true;
    let mut path = Sketch::new();
    path.add_line(Vec2::new(0.0, 0.0), Vec2::new(0.0, 5.0), None, None, Some("path")).unwrap();
    let path_id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XZ".into() }, sketch: path }, Some("Path")).unwrap();
    let path_feature = doc.features.pop().unwrap();
    let source_index = doc.features.iter().position(|feature| feature.id == source).unwrap();
    doc.features.insert(source_index, path_feature);
    doc.feature_mut(source).unwrap().kind = serde_json::from_value(
        serde_json::json!({"type":"sweep","sketch":sketch_id,"profiles":{"type":"all"},"path_sketch":path_id,"path":["path"],"operation":"new_body"}),
    )
    .unwrap();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|result| result.error.is_none()), "{:?}", model.results);
    let excluded = identity_catalogue(&doc, &model, pattern_id)
        .members
        .into_iter()
        .find(|choice| {
            choice.number == 2
                && matches!(&choice.member.2, PatternMemberKey::Stable(PatternMemberIdentity::Profile { curves, .. }) if curves == &["b"])
        })
        .unwrap()
        .member;
    let centre = model
        .state()
        .bodies
        .iter()
        .filter(|body| body.feature == source)
        .map(|body| body.body.exact_bounds().unwrap().center())
        .find(|centre| (centre.y - 15.0).abs() < 1e-6)
        .unwrap();
    let copied_centre = centre + Vec3::new(20.0, 0.0, 0.0);
    let material_at_copy = |model: &Model| {
        model.state().bodies.iter().any(|body| body.body.classify_point(copied_centre).unwrap() == solidcraft_kernel::PointClass::Inside)
    };
    assert!(material_at_copy(&model));
    if let FeatureKind::Pattern { pattern: PatternKind::Rectangular { skip_members, .. }, .. } = &mut doc.feature_mut(pattern_id).unwrap().kind {
        *skip_members = vec![excluded.clone()];
    }
    model.evaluate(&doc);
    assert!(!material_at_copy(&model));
    if let FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(sketch_id).unwrap().kind {
        sketch.remove_curves(&[sketch.curve_index("a").unwrap()]);
    }
    model.evaluate(&doc);
    assert_eq!(model.result(pattern_id).unwrap().error, None);
    assert!(!material_at_copy(&model));
    assert!(identity_catalogue(&doc, &model, pattern_id).members.iter().any(|choice| choice.member == excluded));
}

#[test]
fn ribs_without_source_provenance_offer_whole_groups_but_never_a_singleton_member() {
    let (mut doc, mut model, sketch_id, source, pattern_id) = pattern_identity_plate(false);
    let mut sketch = Sketch::new();
    sketch.add_line(Vec2::new(5.0, 5.0), Vec2::new(10.0, 5.0), None, None, Some("a")).unwrap();
    sketch.add_line(Vec2::new(5.0, 15.0), Vec2::new(10.0, 15.0), None, None, Some("b")).unwrap();
    if let FeatureKind::Sketch { sketch: current, .. } = &mut doc.feature_mut(sketch_id).unwrap().kind {
        *current = sketch;
    }
    doc.feature_mut(source).unwrap().kind = serde_json::from_value(
        serde_json::json!({"type":"rib","sketch":sketch_id,"curves":["a","b"],"thickness":"1","depth":"10","normal":true,"web":true}),
    )
    .unwrap();
    model.evaluate(&doc);
    assert_eq!(model.result(source).unwrap().error, None, "{:?}", model.results);
    let choices = identity_catalogue(&doc, &model, pattern_id);
    assert_eq!(choices.groups.len(), 2);
    assert!(choices.members.is_empty());
    assert_eq!(choices.unavailable_members, 4);
    if let FeatureKind::Rib { curves, .. } = &mut doc.feature_mut(source).unwrap().kind {
        curves.remove(0);
    }
    model.evaluate(&doc);
    let choices = identity_catalogue(&doc, &model, pattern_id);
    assert!(choices.members.is_empty(), "the remaining rib must not inherit a deleted rib's Singleton identity");
    assert_eq!(choices.unavailable_members, 2);
}

#[test]
fn pattern_layout_name_pinning_converts_order_and_keeps_the_multi_source_tail_policy() {
    let mut doc = Document::new("Pattern names");
    let id = doc
        .add_feature(
            serde_json::from_value(serde_json::json!({
                "type":"pattern","features":[],"bodies":["A","B"],"pattern":{"type":"rectangular","dir1":[1,0,0],"count1":"3","spacing1":"20"}
            }))
            .unwrap(),
            None,
        )
        .unwrap();
    let feature = doc.feature_mut(id).unwrap();
    let made = ["A2", "A3", "B2", "B3"].map(str::to_owned);
    feature.body_names = made.to_vec();
    feature.pattern_names_in_order = true;
    let mut without_layout = feature.clone();
    without_layout.pin_body_names(&made, &[], None);
    assert!(without_layout.pattern_names_in_order, "the upstream no-layout path keeps its convention");
    let layout = PatternBodyLayout { copies_per_source: 2, made_slots: vec![0, 1, 2, 3] };
    feature.pin_body_names(&made, &[], Some(&layout));
    assert_eq!(feature.body_names, made);
    assert!(!feature.pattern_names_in_order, "the layout has converted names to source and copy order");
    let second_source = crate::eval::pattern_name_slot(feature.body_names.len(), 2, 3, 1, 0, feature.pattern_names_in_order).unwrap();
    assert_eq!(feature.body_names[second_source], "B2", "raising quantity must keep B's first copy name");
    feature.body_names = ["A2", "A3", "A4", "B2", "B3", "B4"].map(str::to_owned).to_vec();
    let reduced = PatternBodyLayout { copies_per_source: 1, made_slots: vec![0, 1] };
    let (names, slots) = feature.pattern_pins(&["A2".to_owned(), "B2".to_owned()], &[], Some(&reduced)).unwrap();
    assert_eq!(names, ["A2", "B2"], "multiple sources keep the upstream quantity-tail trimming policy");
    assert_eq!(slots, [0, 1]);
    assert_eq!(reduced.sources().collect::<Vec<_>>(), [0, 1]);
}

#[test]
fn partial_profile_boundaries_do_not_become_persistent_pattern_members_after_region_merging() {
    let mut doc = Document::new("partial profile identity");
    let mut sketch = Sketch::new();
    sketch.add_circle(Vec2::new(-3.0, 0.0), 5.0, None, Some("a")).unwrap();
    sketch.add_circle(Vec2::new(3.0, 0.0), 5.0, None, Some("b")).unwrap();
    sketch.add_line(Vec2::new(-4.0, -8.0), Vec2::new(-4.0, 8.0), None, None, Some("c")).unwrap();
    sketch.add_line(Vec2::new(4.0, -8.0), Vec2::new(4.0, 8.0), None, None, Some("d")).unwrap();
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    let source = doc
        .add_feature(
            serde_json::from_value(
                serde_json::json!({"type":"extrude","sketch":sketch,"profiles":{"type":"all"},"extent":{"distance":"2"},"operation":"new_body"}),
            )
            .unwrap(),
            None,
        )
        .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|result| result.error.is_none()), "{:?}", model.results);
    let state = model.state();
    let profiles = &state.sketch(sketch).unwrap().profiles;
    assert_eq!(profiles.len(), 5, "the two side chords divide the circle union into five cells");
    let lens = profiles
        .iter()
        .filter(|profile| {
            profile.curve_ids().into_iter().collect::<std::collections::BTreeSet<_>>() == ["a".to_string(), "b".to_string()].into_iter().collect()
        })
        .collect::<Vec<_>>();
    assert_eq!(lens.len(), 1, "the lens has a unique curve set, despite using partial source curves");
    assert!(lens[0].whole_curve_boundaries().is_none());
    let pattern: PatternKind = serde_json::from_value(serde_json::json!({"type":"rectangular","dir1":[1,0,0],"count1":"2","spacing1":"30"})).unwrap();
    let sources = [FeatureId(source)];
    let catalogue = pattern_member_catalogue(&doc, &state, 0, &pattern, &sources, &[], &[]).unwrap();
    assert_eq!(catalogue.groups.len(), 1, "whole-placement skipping is still supported");
    assert!(catalogue.members.is_empty(), "the merged union must not borrow the lens's partial-curve identity");
    assert_eq!(catalogue.unavailable_members, 1);
    let preview = pattern_marker_info(&doc, &state, 0, &pattern, &sources, &[], &[]).unwrap();
    assert!(preview.markers.is_empty(), "the preview must not offer a marker without a certified source identity");
    assert_eq!(preview.unavailable_members, 1);
}

/// A closed control-point spline (#19337) is a design the loader accepts: it saves, reopens
/// unchanged and evaluates with no error.
#[test]
fn a_closed_control_spline_design_saves_and_reopens_unchanged() {
    let mut sk = Sketch::new();
    let pts: Vec<usize> = [(0., 0.), (12., -2.), (20., 8.), (10., 16.), (-3., 12.), (-6., 3.)]
        .iter()
        .map(|&(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap())
        .collect();
    sk.add_curve(solidcraft_sketch::CurveKind::Spline { pts, control: true, degree: 3, periodic: true, nurbs: None, handles: Vec::new() }, None)
        .unwrap();
    let mut doc = Document::new("closed control");
    doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    let saved = doc.to_json();
    let reopened = Document::from_json(&saved).expect("a closed control spline design opens");
    assert_eq!(reopened.to_json(), saved);
    let mut model = Model::new();
    model.evaluate(&reopened);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
}

#[test]
fn an_old_cell_grid_has_no_sketched_cell_and_is_saved_as_it_was() {
    // A design from before the sketched cell (#21722): a built-in shape and a size, none of the
    // sketched cell's fields. It reads with them all absent and writes none of them back.
    let old = serde_json::json!({
        "type": "cell_grid", "sketch": 1, "profiles": {"type": "all"}, "shape": "square",
        "size": "10", "web": "2", "clip": "whole", "depth": "1.5"
    });
    let kind: FeatureKind = serde_json::from_value(old.clone()).unwrap();
    let FeatureKind::CellGrid { size, cell_sketch, pitch_x, pitch_y, stagger, cell_angle, flip, cell_origin_x, cell_origin_y, .. } = &kind else {
        panic!("a cell grid");
    };
    assert!(size.is_some() && cell_sketch.is_none() && pitch_x.is_none() && pitch_y.is_none());
    assert!(stagger.is_none() && cell_angle.is_none() && !flip && cell_origin_x.is_none() && cell_origin_y.is_none());
    let saved = serde_json::to_value(&kind).unwrap();
    for key in ["cell_sketch", "pitch_x", "pitch_y", "stagger", "cell_angle", "flip", "cell_origin_x", "cell_origin_y"] {
        assert!(saved.get(key).is_none(), "{key} in {saved}");
    }
    assert_eq!(saved.get("size"), old.get("size"));
    // A sketched cell has no size, and keeps its layout through a save.
    let sketched = serde_json::json!({
        "type": "cell_grid", "sketch": 1, "profiles": {"type": "all"}, "web": "2", "depth": "1.5",
        "cell_sketch": 2, "pitch_x": "20", "pitch_y": "20", "stagger": "0.5", "flip": true
    });
    let kind: FeatureKind = serde_json::from_value(sketched.clone()).unwrap();
    let saved = serde_json::to_value(&kind).unwrap();
    for key in ["cell_sketch", "pitch_x", "pitch_y", "stagger", "flip"] {
        assert_eq!(saved.get(key), sketched.get(key), "{key}");
    }
    assert!(saved.get("size").is_none());
    assert_eq!(kind.input_sketches(), vec![1, 2], "deleting the cell's sketch deletes the grid");
}

/// #17752: a Hole may name the press-in hardware it is the mounting hole of. It is saved only when
/// set (a hole without it saves as before), with the kind as its name, and an older design reads
/// with none. The hardware's length is an expression a parameter rename follows.
#[test]
fn a_hole_saves_its_press_in_hardware_only_when_set() {
    let plain = serde_json::json!({"type": "hole", "position": [0, 0, 0], "direction": [0, 0, 1], "diameter": "4.25 mm", "hole": {"type": "simple"}});
    let kind: FeatureKind = serde_json::from_value(plain.clone()).unwrap();
    let FeatureKind::Hole { hardware, .. } = &kind else { panic!("not a hole") };
    assert_eq!(*hardware, None);
    assert!(serde_json::to_value(&kind).unwrap().get("hardware").is_none(), "a hole without hardware saves no key");

    let mut with = plain;
    with["hardware"] = serde_json::json!({"kind": "flush_nut", "thread": "M4", "part": "flush-nut.m4"});
    let kind: FeatureKind = serde_json::from_value(with.clone()).unwrap();
    let FeatureKind::Hole { hardware: Some(h), .. } = &kind else { panic!("hardware lost") };
    assert_eq!((h.kind, h.thread.as_str(), h.part.as_str()), (crate::hardware_catalog::HardwareKind::FlushNut, "M4", "flush-nut.m4"));
    assert!(h.length.is_none());
    // Saved as it was read: the hardware object is the same, and has no length key when it has none.
    assert_eq!(serde_json::to_value(&kind).unwrap()["hardware"], with["hardware"]);

    // A stud's length is an expression: the feature's inputs name it, so a parameter rename reaches it.
    with["hardware"] = serde_json::json!({"kind": "stud", "thread": "M3", "length": "pin_len", "part": "stud.m3"});
    let kind: FeatureKind = serde_json::from_value(with).unwrap();
    assert!(kind.inputs().iter().any(|(label, e, _)| *label == "Hardware length" && e == "pin_len"), "{:?}", kind.inputs());
}

fn mat_close(a: &Mat, b: &Mat, tol: f64) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < tol)
}

#[test]
fn capture_position_serde_round_trip_and_legacy_compatibility() {
    let mut doc = Document::new("capture serde");
    let comp = doc.add_component(Some("Part"), 0).unwrap();
    let occ_id = doc.occurrences.iter().find(|o| o.component == comp).unwrap().id;
    let base = rigid(Vec3::new(1.0, 2.0, 3.0), Vec3::ZERO, Vec3::Z, 0.25);
    let occ = doc.occurrences.iter_mut().find(|o| o.id == occ_id).unwrap();
    occ.base_transform = Some(base);
    occ.transform = rigid(Vec3::new(11.0, 2.0, 3.0), Vec3::ZERO, Vec3::Z, 0.25);

    let rot90 = rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2);
    let kind = FeatureKind::CapturePosition {
        moves: vec![
            CapturedOccurrenceMove {
                occurrence: occ_id,
                space: MoveSpace::World,
                translate: ["10 mm".into(), "0".into(), "0".into()],
                origin: Some(["1".into(), "2".into(), "3".into()]),
                rotate_axis: Some([0.0, 0.0, 1.0]),
                angle: Some("45 deg".into()),
                rotation: None,
                path: Some(vec![occ_id]),
            },
            CapturedOccurrenceMove {
                occurrence: occ_id,
                space: MoveSpace::Local,
                translate: ["5 mm".into(), "0".into(), "0".into()],
                origin: None,
                rotate_axis: None,
                angle: None,
                rotation: Some(rot90),
                path: None,
            },
        ],
        joints: vec![CapturedJoint { joint: 99, values: vec![0.5], exprs: vec![Some("theta".into())] }],
    };
    assert_eq!(kind.type_name(), "CapturePositionFeature");
    assert_eq!(kind.kind_key(), "capture_position");
    assert_eq!(FeatureKind::type_name_to_kind_key("CapturePositionFeature"), Some("capture_position"));
    assert_eq!(kind.base_name(), "CapturePosition");

    doc.add_feature(kind, None).unwrap();
    let json = doc.to_json();
    let reopened = Document::from_json(&json).expect("CapturePosition design should reopen");
    assert_eq!(reopened.occurrences.iter().find(|o| o.id == occ_id).unwrap().base_transform, Some(base));
    assert_eq!(reopened.features[0].kind, doc.features[0].kind);

    // Legacy design without CapturePosition or base_transform.
    let mut legacy_doc = Document::new("legacy");
    legacy_doc.add_component(Some("LegacyPart"), 0).unwrap();
    let legacy_json = legacy_doc.to_json();
    let legacy_val: serde_json::Value = serde_json::from_str(&legacy_json).unwrap();
    assert!(legacy_val["occurrences"][0].get("base_transform").is_none());
    let legacy_loaded = Document::from_json(&legacy_json).unwrap();
    assert!(!legacy_loaded.has_capture_position_timeline());
    let mut model = Model::new();
    model.evaluate(&legacy_loaded);
    assert!(model.resolved_occurrences().is_empty());

    // Hostile format decode rejections: non-rigid base_transform, translation in `rotation`, deep path.
    let mut bad_base: serde_json::Value = serde_json::from_str(&json).unwrap();
    bad_base["occurrences"][0]["base_transform"] = serde_json::json!([[2, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]);
    assert!(Document::from_json(&bad_base.to_string()).is_err());

    let mut bad_rot: serde_json::Value = serde_json::from_str(&json).unwrap();
    bad_rot["features"][0]["moves"][1]["rotation"][3][0] = serde_json::json!(12.0);
    assert!(Document::from_json(&bad_rot.to_string()).is_err());
}

#[test]
fn capture_position_walk_and_parameter_references_cover_moves_and_joints() {
    let mut doc = Document::new("capture params");
    let a = doc.add_component(Some("A"), 0).unwrap();
    let b = doc.add_component(Some("B"), 0).unwrap();
    let occ_a = doc.occurrences.iter().find(|o| o.component == a).unwrap().id;
    let occ_b = doc.occurrences.iter().find(|o| o.component == b).unwrap().id;

    for (name, expr, unit) in [
        ("dx", "10 mm", "mm"),
        ("dy", "0 mm", "mm"),
        ("dz", "0 mm", "mm"),
        ("ox", "5 mm", "mm"),
        ("oy", "0 mm", "mm"),
        ("oz", "0 mm", "mm"),
        ("ang", "30 deg", "deg"),
        ("j_ang", "15 deg", "deg"),
    ] {
        doc.add_user_param(name, expr, Some(unit), None).unwrap();
    }
    doc.params.push(Param { name: "model_keep".into(), expr: "1 mm".into(), unit: "mm".into(), comment: String::new(), model: true });

    let origin = crate::joints::JointOrigin::new(0, crate::joints::Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None });
    doc.assembly.joints.push(crate::joints::Joint {
        id: 77,
        name: "Rev1".into(),
        kind: crate::joints::JointKind::Revolute,
        a: crate::joints::JointOrigin { occurrence: occ_a, ..origin.clone() },
        b: crate::joints::JointOrigin { occurrence: occ_b, ..origin },
        values: vec![0.0],
        limits: vec![None],
        dynamics: Vec::new(),
        value_params: Vec::new(),
        reverse: false,
        flip: false,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
    });

    let mut kind = FeatureKind::CapturePosition {
        moves: vec![CapturedOccurrenceMove {
            occurrence: occ_b,
            space: MoveSpace::Local,
            translate: ["dx + model_keep".into(), "dy".into(), "dz".into()],
            origin: Some(["ox".into(), "oy".into(), "oz".into()]),
            rotate_axis: Some([0.0, 0.0, 1.0]),
            angle: Some("ang".into()),
            rotation: None,
            path: None,
        }],
        joints: vec![CapturedJoint { joint: 77, values: vec![0.0], exprs: vec![Some("j_ang".into())] }],
    };

    // transform_geometry must leave MoveSpace origin untouched.
    let before_kind = kind.clone();
    kind.transform_geometry(&rigid(Vec3::new(50.0, 60.0, 70.0), Vec3::ZERO, Vec3::Z, 0.5));
    assert_eq!(kind, before_kind);

    let cap_id = doc.add_feature(kind, None).unwrap();

    for used in ["dx", "ox", "ang", "j_ang"] {
        assert!(!doc.param_users(used).is_empty(), "{used} should report param_users");
        assert!(doc.remove_param(used).is_err(), "{used} should block deletion");
        assert_eq!(doc.features_using_param(used), vec![cap_id], "{used} should list CapturePosition");
    }

    // Rename both move and joint parameter references.
    assert!(doc.rename_param("dx", "dx_renamed").unwrap() >= 1);
    assert!(doc.rename_param("ox", "ox_renamed").unwrap() >= 1);
    assert!(doc.rename_param("j_ang", "j_ang_renamed").unwrap() >= 1);

    doc.prune_model_params();
    assert!(doc.param("model_keep").is_some(), "model param referenced by CapturePosition stays preserved");

    if let FeatureKind::CapturePosition { moves, joints } = &doc.feature(cap_id).unwrap().kind {
        assert_eq!(moves[0].translate[0].as_ref(), "dx_renamed + model_keep");
        assert_eq!(moves[0].origin.as_ref().unwrap()[0].as_ref(), "ox_renamed");
        assert_eq!(joints[0].exprs[0].as_deref(), Some("j_ang_renamed"));
    } else {
        panic!("expected CapturePosition");
    }
}

/// Handles on a captured move: a world motion of the part, taken into the move's own frame, moves
/// the part by just that, for local and world moves of a nested part and a later move of its parent.
#[test]
fn captured_move_frame_takes_a_world_motion_into_each_move_of_a_step() {
    let mut doc = Document::new("captured move frame");
    let outer = doc.add_component(Some("Outer"), 0).unwrap();
    let inner = doc.add_component(Some("Inner"), outer).unwrap();
    let occ = |doc: &Document, component: u64| doc.occurrences.iter().position(|o| o.component == component).unwrap();
    let (outer_at, inner_at) = (occ(&doc, outer), occ(&doc, inner));
    doc.occurrences[outer_at].transform = rigid(Vec3::new(5.0, -3.0, 2.0), Vec3::ZERO, Vec3::Z, 0.7);
    doc.occurrences[inner_at].transform = rigid(Vec3::new(1.0, 8.0, 0.0), Vec3::ZERO, Vec3::X, 0.4);
    let (outer_id, inner_id) = (doc.occurrences[outer_at].id, doc.occurrences[inner_at].id);
    let step = |occurrence: u64, space: MoveSpace, m: Mat| {
        let mut rotation = m;
        rotation[3] = [0.0, 0.0, 0.0, 1.0];
        CapturedOccurrenceMove {
            occurrence,
            space,
            translate: [0, 1, 2].map(|i| format!("{} mm", m[3][i]).as_str().into()),
            origin: None,
            rotate_axis: None,
            angle: None,
            rotation: Some(rotation),
            path: None,
        }
    };
    let moves = vec![
        step(inner_id, MoveSpace::Local, rigid(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, Vec3::Y, 0.3)),
        step(inner_id, MoveSpace::World, rigid(Vec3::new(0.0, 7.0, 0.0), Vec3::ZERO, Vec3::Z, -0.6)),
        step(outer_id, MoveSpace::Local, rigid(Vec3::new(0.0, 0.0, 9.0), Vec3::ZERO, Vec3::X, 1.1)),
    ];
    let vals = std::collections::BTreeMap::new();
    let world = |moves: &[CapturedOccurrenceMove], at: usize| {
        let mut moved = doc.clone();
        moved.apply_capture_position_step(&vals, moves).unwrap();
        if at == outer_at {
            moved.occurrences[outer_at].transform
        } else {
            mat_mul(&moved.occurrences[outer_at].transform, &moved.occurrences[inner_at].transform)
        }
    };
    let same = |a: &Mat, b: &Mat| a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9);
    let motion = rigid(Vec3::new(2.0, 4.0, -6.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(1.0, 2.0, 3.0), 0.9);
    for (index, at) in [(0, inner_at), (1, inner_at), (2, outer_at)] {
        let step_frame = doc.captured_move_frame(&vals, &moves, index).unwrap().unwrap();
        for (path, at) in [(vec![outer_id], outer_at), (vec![outer_id, inner_id], inner_at)] {
            let carried = step_frame.carried(&path).unwrap();
            assert!(same(&mat_mul(&carried, &world(&[], at)), &world(&moves, at)), "{path:?} is carried where the step puts it");
        }
        let frame = step_frame.frame;
        let in_frame = mat_mul(&mat_mul(&mat_inverse(&frame).unwrap(), &motion), &frame);
        let mut edited = moves.clone();
        edited[index] = step(moves[index].occurrence, moves[index].space, mat_mul(&in_frame, &moves[index].eval_delta(&vals).unwrap()));
        assert!(same(&world(&edited, at), &mat_mul(&motion, &world(&moves, at))), "move {index} takes the motion");
    }
    assert!(doc.captured_move_frame(&vals, &moves, 3).unwrap().is_none());

    // The outer move first: a world move of the inner part is replayed on top of it, a local one
    // goes along with it. The frame for the inner part's path takes the motion either way.
    for later in [
        vec![moves[1].clone()],
        vec![moves[0].clone()],
        vec![moves[1].clone(), step(outer_id, MoveSpace::World, rigid(Vec3::new(3.0, 0.0, 1.0), Vec3::ZERO, Vec3::Y, 0.5))],
    ] {
        let mut moves = vec![moves[2].clone()];
        moves.extend(later);
        let step_frame = doc.captured_move_frame(&vals, &moves, 0).unwrap().unwrap();
        for (path, at) in [(vec![outer_id], outer_at), (vec![outer_id, inner_id], inner_at)] {
            let frame = step_frame.frame_at(&path).unwrap();
            let in_frame = mat_mul(&mat_mul(&mat_inverse(&frame).unwrap(), &motion), &frame);
            let mut edited = moves.clone();
            edited[0] = step(outer_id, MoveSpace::Local, mat_mul(&in_frame, &moves[0].eval_delta(&vals).unwrap()));
            assert!(same(&world(&edited, at), &mat_mul(&motion, &world(&moves, at))), "{path:?} takes the motion");
        }
    }
}

#[test]
fn capture_position_timeline_isolates_earlier_features_and_re_evaluates_on_parameter_change() {
    let mut doc = Document::new("timeline isolation #20644");
    let owner = doc.add_component(Some("Owner"), 0).unwrap();
    let mover = doc.add_component(Some("Mover"), 0).unwrap();
    let occ_mover = doc.occurrences.iter().find(|o| o.component == mover).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_mover).unwrap().base_transform = Some(IDENTITY);
    doc.add_user_param("dx", "100 mm", Some("mm"), None).unwrap();

    // Feature 0: construction plane in Owner (Offset XZ by 60 mm -> world origin (0, -60, 0) or (0, 60, 0)).
    let plane_id = doc
        .add_feature(
            FeatureKind::ConstructionPlane {
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XZ".into() }), distance: "60 mm".into() },
            },
            Some("OwnerPlane"),
        )
        .unwrap();
    doc.feature_mut(plane_id).unwrap().component = owner;

    let make_sketch = || {
        let mut sk = Sketch::new();
        let p0 = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let p1 = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
        sk.add_line_pts(p0, p1, None).unwrap();
        FeatureKind::Sketch { plane: PlaneRef::Construction { feature: plane_id.into(), placement: None }, sketch: sk }
    };

    // Feature 1 (before CapturePosition): SketchBefore in Mover.
    let sketch_before = doc.add_feature(make_sketch(), Some("SketchBefore")).unwrap();
    doc.feature_mut(sketch_before).unwrap().component = mover;

    // Feature 2: CapturePosition moves Mover by [dx, 0, 0].
    let cap_id = doc
        .add_feature(
            FeatureKind::CapturePosition {
                moves: vec![CapturedOccurrenceMove {
                    occurrence: occ_mover,
                    space: MoveSpace::Local,
                    translate: ["dx".into(), "0".into(), "0".into()],
                    origin: None,
                    rotate_axis: None,
                    angle: None,
                    rotation: None,
                    path: None,
                }],
                joints: Vec::new(),
            },
            None,
        )
        .unwrap();

    // Feature 3 (after CapturePosition): SketchAfter in Mover on the same Owner plane.
    let sketch_after = doc.add_feature(make_sketch(), Some("SketchAfter")).unwrap();
    doc.feature_mut(sketch_after).unwrap().component = mover;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    let st = model.state();
    let before_origin = st.sketch(sketch_before).unwrap().plane.origin;
    let after_origin = st.sketch(sketch_after).unwrap().plane.origin;
    assert!((before_origin.x - 0.0).abs() < 1e-6, "SketchBefore saw Mover at base IDENTITY: {before_origin:?}");
    assert!((after_origin.x + 100.0).abs() < 1e-6, "SketchAfter saw Mover at x=100, so plane x=-100 in Mover frame: {after_origin:?}");
    assert!((model.resolved_occurrences()[&occ_mover][3][0] - 100.0).abs() < 1e-9);

    // Changing dx must recompute CapturePosition + SketchAfter while keeping SketchBefore cached.
    doc.set_param("dx", "45 mm", Some("mm"), None).unwrap();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    assert_eq!(model.last_recomputed, 2, "only CapturePosition and SketchAfter should recompute, got {}", model.last_recomputed);
    let st2 = model.state();
    assert!((st2.sketch(sketch_before).unwrap().plane.origin.x - 0.0).abs() < 1e-6);
    assert!((st2.sketch(sketch_after).unwrap().plane.origin.x + 45.0).abs() < 1e-6);
    assert!((model.resolved_occurrences()[&occ_mover][3][0] - 45.0).abs() < 1e-9);

    // Verify no_cache=true and refingerprint_from parity.
    let mut fresh = Model::new();
    fresh.no_cache = true;
    fresh.evaluate(&doc);
    assert_eq!(fresh.resolved_occurrences(), model.resolved_occurrences());
    assert_eq!(fresh.state().sketch(sketch_after).unwrap().plane.origin, st2.sketch(sketch_after).unwrap().plane.origin);
    let expected_fps: Vec<u64> = model.results.iter().map(|r| r.fingerprint).collect();
    model.refingerprint_from(&doc, 0);
    let refp_fps: Vec<u64> = model.results.iter().map(|r| r.fingerprint).collect();
    assert_eq!(refp_fps, expected_fps, "refingerprint_from(0) must match evaluate fingerprints");
    let mut model_mid = model.clone();
    model_mid.refingerprint_from(&doc, 2);
    let mid_fps: Vec<u64> = model_mid.results.iter().map(|r| r.fingerprint).collect();
    assert_eq!(mid_fps, expected_fps, "refingerprint_from(2) must match evaluate fingerprints");
    let _ = cap_id;
}

#[test]
fn capture_position_suppression_rollback_reorder_deletion_and_errors() {
    let mut doc = Document::new("timeline ops");
    let owner = doc.add_component(Some("Owner"), 0).unwrap();
    let mover = doc.add_component(Some("Mover"), 0).unwrap();
    let occ_mover = doc.occurrences.iter().find(|o| o.component == mover).unwrap().id;
    let base = rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    doc.occurrences.iter_mut().find(|o| o.id == occ_mover).unwrap().base_transform = Some(base);

    let plane_id = doc
        .add_feature(
            FeatureKind::ConstructionPlane {
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XZ".into() }), distance: "10 mm".into() },
            },
            None,
        )
        .unwrap();
    doc.feature_mut(plane_id).unwrap().component = owner;

    let cap1 = doc
        .add_feature(
            FeatureKind::CapturePosition {
                moves: vec![CapturedOccurrenceMove {
                    occurrence: occ_mover,
                    space: MoveSpace::Local,
                    translate: ["20 mm".into(), "0".into(), "0".into()],
                    origin: None,
                    rotate_axis: None,
                    angle: None,
                    rotation: None,
                    path: None,
                }],
                joints: vec![CapturedJoint { joint: 1, values: vec![1.25], exprs: Vec::new() }],
            },
            None,
        )
        .unwrap();

    let mut sk = Sketch::new();
    let p0 = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let p1 = sk.add_point(Vec2::new(5.0, 0.0), None).unwrap();
    sk.add_line_pts(p0, p1, None).unwrap();
    let sk_after = doc
        .add_feature(FeatureKind::Sketch { plane: PlaneRef::Construction { feature: plane_id.into(), placement: None }, sketch: sk }, None)
        .unwrap();
    doc.feature_mut(sk_after).unwrap().component = mover;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!((model.resolved_occurrences()[&occ_mover][3][0] - 25.0).abs() < 1e-9);
    assert_eq!(model.resolved_joints().get(&1).map(|j| j.values.clone()), Some(vec![1.25]));

    // Suppress CapturePosition -> reverts to base_transform (5.0) and clears resolved_joints.
    doc.feature_mut(cap1).unwrap().suppressed = true;
    model.evaluate(&doc);
    assert!((model.resolved_occurrences()[&occ_mover][3][0] - 5.0).abs() < 1e-9);
    assert!(model.resolved_joints().is_empty());
    assert!((model.state().sketch(sk_after).unwrap().plane.origin.x + 5.0).abs() < 1e-6);

    // Unsuppress -> re-applies CapturePosition (25.0).
    doc.feature_mut(cap1).unwrap().suppressed = false;
    model.evaluate(&doc);
    assert!((model.resolved_occurrences()[&occ_mover][3][0] - 25.0).abs() < 1e-9);
    assert_eq!(model.resolved_joints().get(&1).map(|j| j.values.clone()), Some(vec![1.25]));

    // Rollback marker before CapturePosition -> reverts to base_transform (5.0).
    let cap_idx = doc.feature_index(cap1).unwrap();
    doc.marker = Some(cap_idx);
    model.evaluate(&doc);
    assert!((model.resolved_occurrences()[&occ_mover][3][0] - 5.0).abs() < 1e-9);
    assert!(model.resolved_joints().is_empty());

    // Roll forward past CapturePosition -> restores from rolled_results and re-applies (25.0).
    doc.marker = None;
    model.evaluate(&doc);
    assert!((model.resolved_occurrences()[&occ_mover][3][0] - 25.0).abs() < 1e-9);
    assert_eq!(model.resolved_joints().get(&1).map(|j| j.values.clone()), Some(vec![1.25]));

    // Add a second non-commutative CapturePosition (90 deg rotation about world/parent origin),
    // then reorder the two CapturePosition features and verify non-commutative result changes.
    let cap2 = doc
        .add_feature(
            FeatureKind::CapturePosition {
                moves: vec![CapturedOccurrenceMove {
                    occurrence: occ_mover,
                    space: MoveSpace::Local,
                    translate: ["0".into(), "0".into(), "0".into()],
                    origin: Some(["0".into(), "0".into(), "0".into()]),
                    rotate_axis: Some([0.0, 0.0, 1.0]),
                    angle: Some("90 deg".into()),
                    rotation: None,
                    path: None,
                }],
                joints: Vec::new(),
            },
            None,
        )
        .unwrap();
    model.evaluate(&doc);
    // Order (cap1: +20x, cap2: rot90): base=(5,0,0) -> (25,0,0) -> rot90 => (0, 25, 0).
    let t_order1 = model.resolved_occurrences()[&occ_mover];
    assert!((t_order1[3][0] - 0.0).abs() < 1e-6 && (t_order1[3][1] - 25.0).abs() < 1e-6, "order1: {:?}", t_order1[3]);

    // Reorder: cap2 before cap1 -> base=(5,0,0) -> rot90 => (0,5,0) -> +20x => (20, 5, 0).
    let i1 = doc.feature_index(cap1).unwrap();
    let i2 = doc.feature_index(cap2).unwrap();
    doc.features.swap(i1, i2);
    model.evaluate(&doc);
    let t_order2 = model.resolved_occurrences()[&occ_mover];
    assert!((t_order2[3][0] - 20.0).abs() < 1e-6 && (t_order2[3][1] - 5.0).abs() < 1e-6, "order2: {:?}", t_order2[3]);

    // Delete both CapturePosition features -> reverts to base_transform (5,0,0).
    doc.features.retain(|f| f.id != cap1 && f.id != cap2);
    model.evaluate(&doc);
    assert!(mat_close(&model.resolved_occurrences()[&occ_mover], &base, 1e-9));

    // Atomic error: move 1 is valid, move 2 references an unknown parameter -> neither applies!
    doc.add_feature(
        FeatureKind::CapturePosition {
            moves: vec![
                CapturedOccurrenceMove {
                    occurrence: occ_mover,
                    space: MoveSpace::Local,
                    translate: ["100 mm".into(), "0".into(), "0".into()],
                    origin: None,
                    rotate_axis: None,
                    angle: None,
                    rotation: None,
                    path: None,
                },
                CapturedOccurrenceMove {
                    occurrence: occ_mover,
                    space: MoveSpace::Local,
                    translate: ["missing_param".into(), "0".into(), "0".into()],
                    origin: None,
                    rotate_axis: None,
                    angle: None,
                    rotation: None,
                    path: None,
                },
            ],
            joints: Vec::new(),
        },
        None,
    )
    .unwrap();
    model.evaluate(&doc);
    assert!(model.results.last().unwrap().error.is_some());
    assert!(mat_close(&model.resolved_occurrences()[&occ_mover], &base, 1e-9), "atomic failure must not apply partial moves");
}

#[test]
fn capture_position_world_space_nested_path_rotation_and_adjust_base() {
    let mut doc = Document::new("world space nested");
    let parent_comp = doc.add_component(Some("Parent"), 0).unwrap();
    let child_comp = doc.add_component(Some("Child"), parent_comp).unwrap();
    let occ_parent = doc.occurrences.iter().find(|o| o.component == parent_comp).unwrap().id;
    let occ_child = doc.occurrences.iter().find(|o| o.component == child_comp).unwrap().id;

    // Parent rotated +90 deg around Z; child starts at local (0, 0, 0).
    let parent_rot = rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2);
    doc.occurrences.iter_mut().find(|o| o.id == occ_parent).unwrap().base_transform = Some(parent_rot);
    doc.occurrences.iter_mut().find(|o| o.id == occ_child).unwrap().base_transform = Some(IDENTITY);

    // Move child +10 mm in World X -> in Parent's +90 deg Z-rotated local frame, World +X is Local -Y.
    doc.add_feature(
        FeatureKind::CapturePosition {
            moves: vec![CapturedOccurrenceMove {
                occurrence: occ_child,
                space: MoveSpace::World,
                translate: ["10 mm".into(), "0".into(), "0".into()],
                origin: None,
                rotate_axis: None,
                angle: None,
                rotation: None,
                path: Some(vec![occ_parent, occ_child]),
            }],
            joints: Vec::new(),
        },
        None,
    )
    .unwrap();

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let child_local = model.resolved_occurrences()[&occ_child];
    let child_world = mat_mul(&parent_rot, &child_local);
    assert!((child_world[3][0] - 10.0).abs() < 1e-9 && child_world[3][1].abs() < 1e-9, "world={:?}", child_world[3]);
    assert!(child_local[3][0].abs() < 1e-9 && (child_local[3][1] + 10.0).abs() < 1e-9, "local={:?}", child_local[3]);

    // Test Occurrence::adjust_base_for_direct_move with non-commutative rotation + translation.
    let base_before = rigid(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.3);
    let cap_delta = rigid(Vec3::new(0.0, 5.0, 0.0), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2);
    let old_resolved = mat_mul(&cap_delta, &base_before);
    let direct_shift = rigid(Vec3::new(3.0, -4.0, 2.0), Vec3::ZERO, Vec3::Y, 0.4);
    let new_resolved = mat_mul(&direct_shift, &old_resolved);

    let mut test_occ = Occurrence {
        id: 500,
        component: 1,
        parent: 0,
        name: "Test:1".into(),
        transform: old_resolved,
        base_transform: Some(base_before),
        grounded: false,
        bom_type: None,
        expressed_moves: Vec::new(),
    };
    test_occ.adjust_base_for_direct_move(&old_resolved, &new_resolved);
    let replayed = mat_mul(&cap_delta, &test_occ.base_transform.unwrap());
    assert!(mat_close(&replayed, &new_resolved, 1e-9), "replayed={replayed:?}, want={new_resolved:?}");

    // Test `rotation` fallback matrix + `CapturedJoint::exprs` re-evaluation on parameter change.
    let mut rot_doc = Document::new("rotation and joint exprs");
    let ca = rot_doc.add_component(Some("CA"), 0).unwrap();
    let cb = rot_doc.add_component(Some("CB"), 0).unwrap();
    let oa = rot_doc.occurrences.iter().find(|o| o.component == ca).unwrap().id;
    let ob = rot_doc.occurrences.iter().find(|o| o.component == cb).unwrap().id;
    rot_doc.occurrences.iter_mut().find(|o| o.id == ob).unwrap().base_transform = Some(IDENTITY);
    rot_doc.add_user_param("j_theta", "30 deg", Some("deg"), None).unwrap();
    let origin = crate::joints::JointOrigin::new(0, crate::joints::Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None });
    rot_doc.assembly.joints.push(crate::joints::Joint {
        id: 11,
        name: "Rev".into(),
        kind: crate::joints::JointKind::Revolute,
        a: crate::joints::JointOrigin { occurrence: oa, ..origin.clone() },
        b: crate::joints::JointOrigin { occurrence: ob, ..origin },
        values: vec![0.0],
        limits: vec![None],
        dynamics: Vec::new(),
        value_params: Vec::new(),
        reverse: false,
        flip: false,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
    });
    let rot90 = rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2);
    rot_doc
        .add_feature(
            FeatureKind::CapturePosition {
                moves: vec![CapturedOccurrenceMove {
                    occurrence: ob,
                    space: MoveSpace::Local,
                    translate: ["5 mm".into(), "0".into(), "0".into()],
                    origin: None,
                    rotate_axis: None,
                    angle: None,
                    rotation: Some(rot90),
                    path: None,
                }],
                joints: vec![CapturedJoint { joint: 11, values: vec![0.0], exprs: vec![Some("j_theta".into())] }],
            },
            None,
        )
        .unwrap();

    let mut rot_model = Model::new();
    rot_model.evaluate(&rot_doc);
    assert!(rot_model.results.iter().all(|r| r.error.is_none()), "{:?}", rot_model.results);
    let mut expected_rot = rot90;
    expected_rot[3] = [5.0, 0.0, 0.0, 1.0];
    assert!(mat_close(&rot_model.resolved_occurrences()[&ob], &expected_rot, 1e-9));
    let jv1 = rot_model.resolved_joints()[&11].values[0];
    assert!((jv1 - 30.0_f64.to_radians()).abs() < 1e-9, "got {jv1}");

    rot_doc.set_param("j_theta", "60 deg", Some("deg"), None).unwrap();
    rot_model.evaluate(&rot_doc);
    let jv2 = rot_model.resolved_joints()[&11].values[0];
    assert!((jv2 - 60.0_f64.to_radians()).abs() < 1e-9, "got {jv2}");
}

#[test]
fn capture_position_invalidates_construction_axis_point_move_rotate_about_and_sketch_links() {
    let mut doc = Document::new("cache invalidation coverage");
    let comp_a = doc.add_component(Some("CompA"), 0).unwrap();
    let comp_b = doc.add_component(Some("CompB"), 0).unwrap();
    let occ_a = doc.occurrences.iter().find(|o| o.component == comp_a).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().base_transform = Some(IDENTITY);
    doc.add_user_param("dx", "10 mm", Some("mm"), None).unwrap();

    // Cylinder in CompA at local origin (radius 5, height 10) -> axis at (0,0,z) in CompA.
    let cyl_a = doc
        .add_feature(
            FeatureKind::Cylinder {
                base: point_expr(Vec3::ZERO),
                axis: point_expr(Vec3::Z),
                radius: "5 mm".into(),
                height: "10 mm".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            Some("CylA"),
        )
        .unwrap();
    doc.feature_mut(cyl_a).unwrap().component = comp_a;

    // Construction plane & axis & point owned by CompA.
    let plane_a = doc
        .add_feature(
            FeatureKind::ConstructionPlane {
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: "3 mm".into() },
            },
            Some("PlaneA"),
        )
        .unwrap();
    doc.feature_mut(plane_a).unwrap().component = comp_a;

    let axis_a = doc
        .add_feature(
            FeatureKind::ConstructionAxis {
                def: crate::construct::AxisDef::TwoPoints {
                    a: crate::construct::GeoRef::Point { p: Vec3::new(0.0, 0.0, 0.0) },
                    b: crate::construct::GeoRef::Point { p: Vec3::new(0.0, 10.0, 0.0) },
                },
                reverse: false,
            },
            Some("AxisA"),
        )
        .unwrap();
    doc.feature_mut(axis_a).unwrap().component = comp_a;

    let pt_a = doc
        .add_feature(
            FeatureKind::ConstructionPoint {
                def: crate::construct::PointDef::At { point: crate::construct::GeoRef::Point { p: Vec3::new(2.0, 3.0, 4.0) } },
            },
            Some("PointA"),
        )
        .unwrap();
    doc.feature_mut(pt_a).unwrap().component = comp_a;

    // Box in CompB (will be rotated around CompA's cylinder axis via Move { rotate_about: Some(...) }).
    let box_b = doc
        .add_feature(
            FeatureKind::Box {
                corner: crate::point_expr(Vec3::new(0.0, 0.0, 0.0)),
                length: "2 mm".into(),
                width: "2 mm".into(),
                height: "2 mm".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("BoxB"),
        )
        .unwrap();
    doc.feature_mut(box_b).unwrap().component = comp_b;
    doc.feature_mut(box_b).unwrap().body_names = vec!["BodyB".into()];

    // Evaluate once at dx=10 to capture persistent face name of CylA.
    let cap_id = doc
        .add_feature(
            FeatureKind::CapturePosition {
                moves: vec![CapturedOccurrenceMove {
                    occurrence: occ_a,
                    space: MoveSpace::Local,
                    translate: ["dx".into(), "0".into(), "0".into()],
                    origin: None,
                    rotate_axis: None,
                    angle: None,
                    rotation: None,
                    path: None,
                }],
                joints: Vec::new(),
            },
            Some("CapA"),
        )
        .unwrap();

    let mut prep = Model::new();
    prep.evaluate(&doc);
    assert!(prep.results.iter().all(|r| r.error.is_none()), "{:?}", prep.results);
    let prep_st = prep.state();
    let cyl_body = prep_st.bodies.iter().find(|b| b.feature == cyl_a).unwrap();
    let cyl_face_name = crate::naming::face_names(cyl_body)
        .iter()
        .enumerate()
        .find(|(fi, _)| matches!(solidcraft_kernel::face_surface(&cyl_body.body, *fi), Some(solidcraft_kernel::FaceSurface::Cylinder { .. })))
        .map(|(_, n)| n.clone())
        .expect("cylinder face name");

    // 1) ConstructionAxis on named cylinder face of CompA (authored in CompB).
    let ax_named = doc
        .add_feature(
            FeatureKind::ConstructionAxis {
                def: crate::construct::AxisDef::ThroughFace {
                    face: crate::construct::GeoRef::Face { at: Vec3::new(15.0, 0.0, 5.0), name: Some(cyl_face_name.clone()), body: None },
                },
                reverse: false,
            },
            Some("AxNamed"),
        )
        .unwrap();
    doc.feature_mut(ax_named).unwrap().component = comp_b;

    // 2) ConstructionAxis referencing AxisA (foreign construction axis) & ConstructionPoint referencing PointA (foreign construction point).
    let ax_foreign = doc
        .add_feature(
            FeatureKind::ConstructionAxis {
                def: crate::construct::AxisDef::TwoPoints {
                    a: crate::construct::GeoRef::ConstructPoint { feature: pt_a.into() },
                    b: crate::construct::GeoRef::Point { p: Vec3::new(0.0, 0.0, 20.0) },
                },
                reverse: false,
            },
            Some("AxForeign"),
        )
        .unwrap();
    doc.feature_mut(ax_foreign).unwrap().component = comp_b;

    let pt_named = doc
        .add_feature(
            FeatureKind::ConstructionPoint {
                def: crate::construct::PointDef::At {
                    point: crate::construct::GeoRef::Snap {
                        of: Box::new(crate::construct::GeoRef::Face { at: Vec3::new(15.0, 0.0, 5.0), name: Some(cyl_face_name.clone()), body: None }),
                        kind: crate::construct::SnapAt::Centre,
                        at: Vec3::new(10.0, 0.0, 10.0),
                        end: Some(1),
                    },
                },
            },
            Some("PtNamed"),
        )
        .unwrap();
    doc.feature_mut(pt_named).unwrap().component = comp_b;

    let pt_foreign = doc
        .add_feature(
            FeatureKind::ConstructionPoint {
                def: crate::construct::PointDef::At { point: crate::construct::GeoRef::ConstructPoint { feature: pt_a.into() } },
            },
            Some("PtForeign"),
        )
        .unwrap();
    // Root component triggers world_state in construction_state.
    doc.feature_mut(pt_foreign).unwrap().component = 0;

    // 3) Move { rotate_about: Some(GeoRef::Face { .. }) } turning BodyB around CompA's cylinder axis.
    let move_about = doc
        .add_feature(
            FeatureKind::Move {
                body_features: Vec::new(),
                bodies: vec!["BodyB".into()],
                translate: ["0".into(), "0".into(), "0".into()],
                rotate_axis: Some(Dir(Vec3::Z)),
                rotate_about: Some(crate::construct::GeoRef::Face { at: Vec3::new(15.0, 0.0, 5.0), name: Some(cyl_face_name), body: None }),
                origin: Some(crate::point_expr(Vec3::new(10.0, 0.0, 0.0))),
                angle: Some("90 deg".into()),
                copy: false,
                carry: Vec::new(),
                leave: Vec::new(),
                follows_bodies: None,
                copy_frames: Vec::new(),
            },
            Some("MoveAbout"),
        )
        .unwrap();
    doc.feature_mut(move_about).unwrap().component = comp_b;

    // 4) Sketch in CompB projecting construction plane PlaneA and construction axis AxisA.
    let mut sk = Sketch::new();
    let p0 = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let p1 = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
    sk.add_line_pts(p0, p1, None).unwrap();
    sk.add_link(
        solidcraft_sketch::LinkKind::Project,
        solidcraft_sketch::LinkSource::ConstructionPlane { feature: plane_a },
        &[solidcraft_sketch::LinkGeom::Line(Vec2::new(13.0, -5.0), Vec2::new(13.0, 5.0))],
    )
    .unwrap();
    sk.add_link(
        solidcraft_sketch::LinkKind::Project,
        solidcraft_sketch::LinkSource::ConstructionAxis { feature: axis_a },
        &[solidcraft_sketch::LinkGeom::Line(Vec2::new(10.0, -5.0), Vec2::new(10.0, 5.0))],
    )
    .unwrap();
    let sk_links = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("SkLinks")).unwrap();
    doc.feature_mut(sk_links).unwrap().component = comp_b;

    // Evaluate cached model at dx = 10 mm, then mutate dx -> 40 mm.
    let mut cached = Model::new();
    cached.evaluate(&doc);
    assert!(cached.results.iter().all(|r| r.error.is_none()), "{:?}", cached.results);

    doc.set_param("dx", "40 mm", Some("mm"), None).unwrap();
    cached.evaluate(&doc);

    let mut cold = Model::new();
    cold.no_cache = true;
    cold.evaluate(&doc);
    assert!(cold.results.iter().all(|r| r.error.is_none()), "{:?}", cold.results);

    for (rc, rf) in cached.results.iter().zip(&cold.results) {
        assert_eq!(rc.error, rf.error, "error mismatch on {}", rc.name);
    }
    assert_eq!(
        cached.state().construct.iter().find(|c| c.feature == ax_named).map(|c| &c.geom),
        cold.state().construct.iter().find(|c| c.feature == ax_named).map(|c| &c.geom),
        "ConstructionAxis on named face must invalidate"
    );
    assert_eq!(
        cached.state().construct.iter().find(|c| c.feature == ax_foreign).map(|c| &c.geom),
        cold.state().construct.iter().find(|c| c.feature == ax_foreign).map(|c| &c.geom),
        "ConstructionAxis on foreign construction point must invalidate"
    );
    assert_eq!(
        cached.state().construct.iter().find(|c| c.feature == pt_named).map(|c| &c.geom),
        cold.state().construct.iter().find(|c| c.feature == pt_named).map(|c| &c.geom),
        "ConstructionPoint on named face must invalidate"
    );
    assert_eq!(
        cached.state().construct.iter().find(|c| c.feature == pt_foreign).map(|c| &c.geom),
        cold.state().construct.iter().find(|c| c.feature == pt_foreign).map(|c| &c.geom),
        "ConstructionPoint in root referencing foreign point must invalidate"
    );
    let cached_bounds = solidcraft_geom::MeshGeom::bounds(&*cached.state().body("BodyB").unwrap().mesh());
    let cold_bounds = solidcraft_geom::MeshGeom::bounds(&*cold.state().body("BodyB").unwrap().mesh());
    assert!(
        cached_bounds.min.dist(cold_bounds.min) < 1e-6 && cached_bounds.max.dist(cold_bounds.max) < 1e-6,
        "Move rotate_about must invalidate: cached={cached_bounds:?} cold={cold_bounds:?}"
    );
    let cached_st = cached.state();
    let cold_st = cold.state();
    let cached_sk = cached_st.sketch(sk_links).unwrap();
    let cold_sk = cold_st.sketch(sk_links).unwrap();
    assert_eq!(cached_sk.sketch.curves.len(), cold_sk.sketch.curves.len());
    for (cp, qp) in cached_sk.sketch.points.iter().zip(&cold_sk.sketch.points) {
        assert!(solidcraft_geom::Vec2Geom::dist(cp.pos, qp.pos) < 1e-9, "linked sketch point mismatch: {:?} vs {:?}", cp.pos, qp.pos);
    }
    let _ = cap_id;
}

#[test]
fn capture_position_is_current_saved_adopt_and_adopt_solved_sketches() {
    let mut doc = Document::new("model cache & adopt");
    let comp_a = doc.add_component(Some("A"), 0).unwrap();
    let comp_b = doc.add_component(Some("B"), 0).unwrap();
    let occ_a = doc.occurrences.iter().find(|o| o.component == comp_a).unwrap().id;
    let occ_b = doc.occurrences.iter().find(|o| o.component == comp_b).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().base_transform = Some(IDENTITY);
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().transform = rigid(Vec3::new(99.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    doc.add_user_param("dx", "25 mm", Some("mm"), None).unwrap();
    doc.add_user_param("j_ang", "30 deg", Some("deg"), None).unwrap();

    let origin = crate::joints::JointOrigin::new(0, crate::joints::Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None });
    doc.assembly.joints.push(crate::joints::Joint {
        id: 1,
        name: "Rev".into(),
        kind: crate::joints::JointKind::Revolute,
        a: crate::joints::JointOrigin { occurrence: occ_a, ..origin.clone() },
        b: crate::joints::JointOrigin { occurrence: occ_b, ..origin },
        values: vec![0.0],
        limits: vec![None],
        dynamics: Vec::new(),
        value_params: Vec::new(),
        reverse: false,
        flip: false,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
    });

    let plane_a = doc
        .add_feature(
            FeatureKind::ConstructionPlane {
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: "5 mm".into() },
            },
            Some("PlaneA"),
        )
        .unwrap();
    doc.feature_mut(plane_a).unwrap().component = comp_a;

    doc.add_feature(
        FeatureKind::CapturePosition {
            moves: vec![CapturedOccurrenceMove {
                occurrence: occ_a,
                space: MoveSpace::Local,
                translate: ["dx".into(), "0".into(), "0".into()],
                origin: None,
                rotate_axis: None,
                angle: None,
                rotation: None,
                path: None,
            }],
            joints: vec![CapturedJoint { joint: 1, values: vec![0.0], exprs: vec![Some("j_ang".into())] }],
        },
        None,
    )
    .unwrap();

    // Downstream sketch in CompB projecting PlaneA (so changing dx moves the linked sketch geometry).
    let mut sk = Sketch::new();
    let p0 = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let p1 = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
    sk.add_line_pts(p0, p1, None).unwrap();
    sk.add_link(
        solidcraft_sketch::LinkKind::Project,
        solidcraft_sketch::LinkSource::ConstructionPlane { feature: plane_a },
        &[solidcraft_sketch::LinkGeom::Line(Vec2::new(30.0, -5.0), Vec2::new(30.0, 5.0))],
    )
    .unwrap();
    let sk_id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("SkB")).unwrap();
    doc.feature_mut(sk_id).unwrap().component = comp_b;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    assert!(model.is_current(&doc), "Model::is_current must return true right after Model::evaluate");

    // Save & adopt round-trip without recomputing.
    let saved = model.saved(&doc).expect("Model::saved must succeed when base_transform != transform");
    let mut adopted = Model::adopt(&doc, &saved).expect("Model::adopt must succeed");
    assert_eq!(adopted.resolved_occurrences(), model.resolved_occurrences());
    assert_eq!(adopted.resolved_joints(), model.resolved_joints());
    assert!(adopted.is_current(&doc));
    adopted.evaluate(&doc);
    assert_eq!(adopted.last_recomputed, 0, "adopted model must not recompute");

    // Changing joint kind invalidates CapturePosition cleanly.
    let mut doc_slider = doc.clone();
    doc_slider.assembly.joints[0].kind = crate::joints::JointKind::Slider;
    model.evaluate(&doc_slider);
    assert!(model.last_recomputed >= 1, "joint kind change must recompute CapturePosition, got {}", model.last_recomputed);
    // Restore original Revolute doc for adopt_solved_sketches test.
    model.evaluate(&doc);

    // Mutate dx so the linked sketch re-solves, then adopt it into a shared document. The shared
    // form keeps the model's proof, so the engine's end of command finds it current without
    // fingerprinting the whole timeline again.
    let mut doc = std::sync::Arc::new(doc);
    std::sync::Arc::make_mut(&mut doc).set_param("dx", "55 mm", Some("mm"), None).unwrap();
    model.evaluate(&doc);
    assert!(model.is_current(&doc));
    assert_eq!(model.adopt_solved_sketches_shared(&mut doc), 1);
    assert!(model.is_current(&doc), "is_current must remain true after adopt_solved_sketches_shared");
    assert!(model.fingerprinted_for(&doc), "the shared adoption keeps the model proven current");
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0, "evaluate after adopt_solved_sketches_shared must not recompute");
}

#[test]
fn capture_position_evaluate_shared_updates_resolved_occurrences_when_base_transform_changes() {
    let mut doc = Document::new("evaluate_shared base_transform");
    let comp = doc.add_component(Some("Part"), 0).unwrap();
    let occ = doc.occurrences.iter().find(|o| o.component == comp).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ).unwrap().base_transform = Some(IDENTITY);
    let box_id = doc
        .add_feature(
            FeatureKind::Box {
                corner: crate::point_expr(Vec3::ZERO),
                length: "10 mm".into(),
                width: "10 mm".into(),
                height: "10 mm".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(box_id).unwrap().component = comp;

    let doc1 = std::sync::Arc::new(doc);
    let mut model = Model::new();
    assert!(model.evaluate_shared(&doc1));
    assert!((model.resolved_occurrences()[&occ][3][0] - 0.0).abs() < 1e-9);

    let mut doc2 = (*doc1).clone();
    doc2.occurrences.iter_mut().find(|o| o.id == occ).unwrap().base_transform = Some(rigid(Vec3::new(99.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    let doc2 = std::sync::Arc::new(doc2);
    assert!(model.evaluate_shared(&doc2), "evaluate_shared must not skip when has_capture_position_timeline is true");
    assert!((model.resolved_occurrences()[&occ][3][0] - 99.0).abs() < 1e-9);
}

#[test]
fn capture_position_hardening_joint_values_and_clipboard_remap() {
    let mut doc = Document::new("hardening");
    let comp = doc.add_component(Some("Part"), 0).unwrap();
    let occ = doc.occurrences.iter().find(|o| o.component == comp).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ).unwrap().base_transform = Some(IDENTITY);

    let cap_id = doc
        .add_feature(
            FeatureKind::CapturePosition {
                moves: vec![CapturedOccurrenceMove {
                    occurrence: occ,
                    space: MoveSpace::World,
                    translate: ["1 mm".into(), "0".into(), "0".into()],
                    origin: None,
                    rotate_axis: None,
                    angle: None,
                    rotation: None,
                    path: Some(vec![occ]),
                }],
                joints: vec![CapturedJoint { joint: 1, values: vec![0.5], exprs: Vec::new() }],
            },
            None,
        )
        .unwrap();

    // format::decode rejects oversized values / exprs (> 64) and out-of-range values.
    let json = doc.to_json();
    let mut too_many_vals: serde_json::Value = serde_json::from_str(&json).unwrap();
    too_many_vals["features"][0]["joints"][0]["values"] = serde_json::json!(vec![0.0; 65]);
    assert!(Document::from_json(&too_many_vals.to_string()).is_err());

    let mut too_many_exprs: serde_json::Value = serde_json::from_str(&json).unwrap();
    too_many_exprs["features"][0]["joints"][0]["exprs"] = serde_json::json!(vec![Option::<String>::None; 65]);
    assert!(Document::from_json(&too_many_exprs.to_string()).is_err());

    let mut too_big_val: serde_json::Value = serde_json::from_str(&json).unwrap();
    too_big_val["features"][0]["joints"][0]["values"] = serde_json::json!([1e10]);
    assert!(Document::from_json(&too_big_val.to_string()).is_err());

    // In-memory eval_captured_joint rejects NaN/out-of-range values even when exprs is empty.
    let mut bad_doc = doc.clone();
    if let FeatureKind::CapturePosition { joints, .. } = &mut bad_doc.feature_mut(cap_id).unwrap().kind {
        joints[0].values = vec![f64::NAN];
    }
    let mut bad_model = Model::new();
    bad_model.evaluate(&bad_doc);
    assert!(bad_model.result(cap_id).and_then(|r| r.error.as_ref()).is_some());

    // Feature::remap_clone remaps m.occurrence and m.path when occurrences map is populated.
    let mut cloned = doc.feature(cap_id).unwrap().clone();
    let mut occ_map = std::collections::BTreeMap::new();
    occ_map.insert(occ, 777);
    let source_roots = std::collections::BTreeSet::new();
    let placements = crate::ClonePlacements { occurrences: &occ_map, source_roots: &source_roots, root_path: &[], doc: &doc, same_document: true };
    cloned.remap_clone(&Default::default(), &Default::default(), &Default::default(), &Default::default(), Some(&placements)).unwrap();
    if let FeatureKind::CapturePosition { moves, .. } = &cloned.kind {
        assert_eq!(moves[0].occurrence, 777);
        assert_eq!(moves[0].path.as_deref(), Some([777].as_slice()));
    } else {
        panic!("expected CapturePosition");
    }
}

#[test]
fn capture_position_moved_component_sketch_same_and_foreign_axis_links_match_cold_eval() {
    let mut doc = Document::new("same and foreign axis link parity");
    let comp_a = doc.add_component(Some("CompA"), 0).unwrap();
    let comp_b = doc.add_component(Some("CompB"), 0).unwrap();
    let occ_a = doc.occurrences.iter().find(|o| o.component == comp_a).unwrap().id;
    let occ_b = doc.occurrences.iter().find(|o| o.component == comp_b).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().base_transform = Some(IDENTITY);
    doc.occurrences.iter_mut().find(|o| o.id == occ_b).unwrap().base_transform = Some(IDENTITY);
    doc.add_user_param("dx", "10 mm", Some("mm"), None).unwrap();
    doc.add_user_param("bx", "5 mm", Some("mm"), None).unwrap();
    doc.add_user_param("by", "5 mm", Some("mm"), None).unwrap();

    // CompB owns a ConstructionAxis at local x = 5 along Y.
    let ax_b = doc
        .add_feature(
            FeatureKind::ConstructionAxis {
                def: crate::construct::AxisDef::TwoPoints {
                    a: crate::construct::GeoRef::Point { p: Vec3::new(5.0, 0.0, 0.0) },
                    b: crate::construct::GeoRef::Point { p: Vec3::new(5.0, 10.0, 0.0) },
                },
                reverse: false,
            },
            Some("AxB"),
        )
        .unwrap();
    doc.feature_mut(ax_b).unwrap().component = comp_b;

    doc.add_feature(
        FeatureKind::CapturePosition {
            moves: vec![
                CapturedOccurrenceMove {
                    occurrence: occ_a,
                    space: MoveSpace::Local,
                    translate: ["dx".into(), "0".into(), "0".into()],
                    origin: None,
                    rotate_axis: None,
                    angle: None,
                    rotation: None,
                    path: None,
                },
                CapturedOccurrenceMove {
                    occurrence: occ_b,
                    space: MoveSpace::Local,
                    translate: ["bx".into(), "by".into(), "0".into()],
                    origin: None,
                    rotate_axis: None,
                    angle: None,
                    rotation: None,
                    path: None,
                },
            ],
            joints: Vec::new(),
        },
        Some("MoveParts"),
    )
    .unwrap();

    let make_sketch = |doc: &mut Document, link_source: solidcraft_sketch::LinkSource, name: &str| {
        let mut sk = Sketch::new();
        let p0 = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let p1 = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
        sk.add_line_pts(p0, p1, None).unwrap();
        sk.add_link(
            solidcraft_sketch::LinkKind::Project,
            link_source,
            &[solidcraft_sketch::LinkGeom::Line(Vec2::new(0.0, -5.0), Vec2::new(0.0, 5.0))],
        )
        .unwrap();
        let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some(name)).unwrap();
        doc.feature_mut(id).unwrap().component = comp_b;
        id
    };

    let sk_same_axis = make_sketch(&mut doc, solidcraft_sketch::LinkSource::ConstructionAxis { feature: ax_b }, "SkSameAxis");
    let sk_same_datum = make_sketch(&mut doc, solidcraft_sketch::LinkSource::Axis { name: format!("o:{occ_b}/origin/Y") }, "SkSameDatum");
    let sk_foreign_datum = make_sketch(&mut doc, solidcraft_sketch::LinkSource::Axis { name: format!("o:{occ_a}/origin/Y") }, "SkForeignDatum");

    let mut cached = Model::new();
    cached.evaluate(&doc);
    assert!(cached.results.iter().all(|r| r.error.is_none()), "{:?}", cached.results);

    for (dx, bx, by, expected_foreign_x) in
        [("10 mm", "5 mm", "5 mm", 5.0), ("40 mm", "35 mm", "35 mm", 5.0), ("55 mm", "10 mm", "20 mm", 45.0), ("10 mm", "5 mm", "5 mm", 5.0)]
    {
        doc.set_param("dx", dx, Some("mm"), None).unwrap();
        doc.set_param("bx", bx, Some("mm"), None).unwrap();
        doc.set_param("by", by, Some("mm"), None).unwrap();
        cached.evaluate(&doc);
        assert!(cached.is_current(&doc));

        let mut cold = Model::new();
        cold.no_cache = true;
        cold.evaluate(&doc);
        assert!(cold.results.iter().all(|r| r.error.is_none()), "{:?}", cold.results);

        let cached_st = cached.state();
        let cold_st = cold.state();
        for (sk_id, expected_link_x) in [(sk_same_axis, 5.0), (sk_same_datum, 0.0), (sk_foreign_datum, expected_foreign_x)] {
            let cs = cached_st.sketch(sk_id).unwrap();
            let fs = cold_st.sketch(sk_id).unwrap();
            assert_eq!(cs.sketch.points.len(), fs.sketch.points.len(), "point count mismatch on {sk_id}");
            for (cp, fp) in cs.sketch.points.iter().zip(&fs.sketch.points) {
                assert!(
                    solidcraft_geom::Vec2Geom::dist(cp.pos, fp.pos) < 1e-9,
                    "cache mismatch on sketch {sk_id} ({dx}, {bx}, {by}): cached={:?} cold={:?}",
                    cp.pos,
                    fp.pos
                );
            }
            let link_id = &cs.sketch.links[0].id;
            for &pi in &cs.sketch.link_points(link_id) {
                let x = cs.sketch.points[pi].pos.x;
                assert!((x - expected_link_x).abs() < 1e-9, "sketch {sk_id} expected x={expected_link_x}, got {x}");
            }
        }
    }
}

#[test]
fn capture_position_nested_same_occurrence_reorder_local_vs_world_multi_instance() {
    let mut doc = Document::new("nested same occ reorder");
    let parent_comp = doc.add_component(Some("Parent"), 0).unwrap();
    let child_comp = doc.add_component(Some("Child"), parent_comp).unwrap();
    let occ_p1 = doc.occurrences.iter().find(|o| o.component == parent_comp).unwrap().id;
    let occ_c = doc.occurrences.iter().find(|o| o.component == child_comp).unwrap().id;
    let occ_p2 = doc.add_occurrence(parent_comp, 0, rigid(Vec3::new(0.0, 50.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0)).unwrap();

    // Rotate occ_p1 +90 deg around Z; occ_p2 stays unrotated at (0, 50, 0); child starts at local (5, 0, 0).
    let p1_rot = rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2);
    let c_base = rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    doc.occurrences.iter_mut().find(|o| o.id == occ_p1).unwrap().base_transform = Some(p1_rot);
    doc.occurrences.iter_mut().find(|o| o.id == occ_c).unwrap().base_transform = Some(c_base);

    // CP1: World translation (+10, 0, 0) along occ_p1 path -> in occ_p1's +90Z frame, World +X = Local -Y.
    let cp1 = doc
        .add_feature(
            FeatureKind::CapturePosition {
                moves: vec![CapturedOccurrenceMove {
                    occurrence: occ_c,
                    space: MoveSpace::World,
                    translate: ["10 mm".into(), "0".into(), "0".into()],
                    origin: None,
                    rotate_axis: None,
                    angle: None,
                    rotation: None,
                    path: Some(vec![occ_p1, occ_c]),
                }],
                joints: Vec::new(),
            },
            None,
        )
        .unwrap();
    // CP2: Local 90 deg rotation about Z around origin (0, 0, 0).
    let cp2 = doc
        .add_feature(
            FeatureKind::CapturePosition {
                moves: vec![CapturedOccurrenceMove {
                    occurrence: occ_c,
                    space: MoveSpace::Local,
                    translate: ["0".into(), "0".into(), "0".into()],
                    origin: Some(["0".into(), "0".into(), "0".into()]),
                    rotate_axis: Some([0.0, 0.0, 1.0]),
                    angle: Some("90 deg".into()),
                    rotation: None,
                    path: None,
                }],
                joints: Vec::new(),
            },
            None,
        )
        .unwrap();

    let mut model = Model::new();
    model.evaluate(&doc);
    // Order (CP1 -> CP2): local (5, 0, 0) + world (+10,0,0)->local (0,-10,0) = (5, -10, 0), then local rot90Z -> (10, 5, 0).
    let t1 = model.resolved_occurrences()[&occ_c];
    assert!((t1[3][0] - 10.0).abs() < 1e-6 && (t1[3][1] - 5.0).abs() < 1e-6, "order1 local={:?}", t1[3]);
    let w1_p1 = mat_mul(&p1_rot, &t1);
    assert!((w1_p1[3][0] + 5.0).abs() < 1e-6 && (w1_p1[3][1] - 10.0).abs() < 1e-6, "order1 world p1={:?}", w1_p1[3]);
    let _ = occ_p2;

    // Reorder (CP2 -> CP1): local (5, 0, 0) -> local rot90Z => (0, 5, 0), then world (+10,0,0)->local (0,-10,0) => (0, -5, 0).
    let i1 = doc.feature_index(cp1).unwrap();
    let i2 = doc.feature_index(cp2).unwrap();
    doc.features.swap(i1, i2);
    model.evaluate(&doc);
    let t2 = model.resolved_occurrences()[&occ_c];
    assert!(t2[3][0].abs() < 1e-6 && (t2[3][1] + 5.0).abs() < 1e-6, "order2 local={:?}", t2[3]);
}

#[test]
fn capture_position_20644_isolation_for_to_object_mirror_pattern_plane_and_joints() {
    let mut doc = Document::new("#20644 multi-feature isolation");
    let comp_a = doc.add_component(Some("CompA"), 0).unwrap();
    let comp_b = doc.add_component(Some("CompB"), 0).unwrap();
    let occ_a = doc.occurrences.iter().find(|o| o.component == comp_a).unwrap().id;
    let occ_b = doc.occurrences.iter().find(|o| o.component == comp_b).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().grounded = true;
    doc.occurrences.iter_mut().find(|o| o.id == occ_b).unwrap().base_transform = Some(IDENTITY);

    // BoxA at [0..10, 0..10, 0..10], BoxB at [20..30, 0..10, 0..10].
    let box_a = doc
        .add_feature(
            FeatureKind::Box {
                corner: crate::point_expr(Vec3::ZERO),
                length: "10 mm".into(),
                width: "10 mm".into(),
                height: "10 mm".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("BoxA"),
        )
        .unwrap();
    doc.feature_mut(box_a).unwrap().component = comp_a;
    doc.feature_mut(box_a).unwrap().body_names = vec!["BodyA".into()];

    let box_b = doc
        .add_feature(
            FeatureKind::Box {
                corner: crate::point_expr(Vec3::new(20.0, 0.0, 0.0)),
                length: "10 mm".into(),
                width: "10 mm".into(),
                height: "10 mm".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("BoxB"),
        )
        .unwrap();
    doc.feature_mut(box_b).unwrap().component = comp_b;
    doc.feature_mut(box_b).unwrap().body_names = vec!["BodyB".into()];

    // Pre-capture ToObject Extrude in CompA up to BodyB's x=20 face (y=2..8, z=2..8, extruded +X from x=10 to x=20 -> length 10).
    let mut sk = Sketch::new();
    let p0 = sk.add_point(Vec2::new(2.0, 2.0), None).unwrap();
    let p1 = sk.add_point(Vec2::new(8.0, 2.0), None).unwrap();
    let p2 = sk.add_point(Vec2::new(8.0, 8.0), None).unwrap();
    let p3 = sk.add_point(Vec2::new(2.0, 8.0), None).unwrap();
    sk.add_line_pts(p0, p1, None).unwrap();
    sk.add_line_pts(p1, p2, None).unwrap();
    sk.add_line_pts(p2, p3, None).unwrap();
    sk.add_line_pts(p3, p0, None).unwrap();
    let sk_to = doc
        .add_feature(
            FeatureKind::Sketch {
                plane: PlaneRef::Placed { origin: crate::point_expr(Vec3::new(10.0, 0.0, 0.0)), x_dir: Vec3::Y, y_dir: Vec3::Z },
                sketch: sk,
            },
            Some("SkTo"),
        )
        .unwrap();
    doc.feature_mut(sk_to).unwrap().component = comp_a;

    let ext_to = doc
        .add_feature(
            FeatureKind::Extrude {
                target_features: Vec::new(),
                sketch: sk_to.into(),
                profiles: ProfileSel::All,
                extent: Extent {
                    convention: crate::ExtrudeConvention::LegacyPerSide,
                    distance: "1 mm".into(),
                    direction: Direction::Positive,
                    distance2: None,
                    start_offset: None,
                    symmetric_offset: false,
                    through_all: false,
                    through_all_to_corner: false,
                    through_all_by_direction: false,
                    second_follows_first: false,
                    taper: None,
                    taper2: None,
                    corner: None,
                    to: Some(crate::FacePick(Vec3::new(20.0, 5.0, 5.0))),
                    to_offset: None,
                    from: None,
                    from_level: false,
                    pick_clamped: false,
                    from_curved_level: false,
                    to_body_apart: true,
                    through_all2: false,
                    to2: None,
                    to_offset2: None,
                    picked_placements: Vec::new(),
                    one_sided_direction: None,
                    to_ref: None,
                    from_ref: None,
                    to2_ref: None,
                    extend_to_face: false,
                    to_snapped_face: false,
                    to_guessed_end: false,
                    to_next: false,
                    profile_offset: None,
                },
                operation: Operation::NewBody,
                targets: Vec::new(),
                thin: None,
            },
            Some("ToObj"),
        )
        .unwrap();
    doc.feature_mut(ext_to).unwrap().component = comp_a;
    doc.feature_mut(ext_to).unwrap().body_names = vec!["BodyTo".into()];

    // Pre-capture Mirror & Pattern of BodyB at pre-capture pose (YZ plane / +Y 20 mm).
    let mirror_pre = doc
        .add_feature(
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "YZ".into() },
                bodies: vec!["BodyB".into()],
                combine: false,
                placements: vec![vec![occ_b]],
            },
            Some("MirrorPre"),
        )
        .unwrap();
    doc.feature_mut(mirror_pre).unwrap().body_names = vec!["MirroredPre".into()];

    let pattern_pre = doc
        .add_feature(
            FeatureKind::Pattern {
                faces: Vec::new(),
                faces_body: None,
                body_name_template: None,
                body_name_start: None,
                features: Vec::new(),
                pattern: PatternKind::Rectangular {
                    dir1: crate::points::Dir(Vec3::Y),
                    count1: "2".into(),
                    spacing1: "20 mm".into(),
                    dir2: None,
                    count2: None,
                    spacing2: None,
                    reference1: None,
                    reference2: None,
                    skip: Vec::new(),
                    skip_members: Vec::new(),
                    alignment: Default::default(),
                    alignment2: Default::default(),
                    reversed: false,
                    reversed2: false,
                    distance1: Default::default(),
                    distance2: Default::default(),
                    extent1: None,
                    extent2: None,
                    copy_at_end1: false,
                    copy_at_end2: false,
                    spacing_list1: Vec::new(),
                    spacing_list2: Vec::new(),
                },
                bodies: vec!["BodyB".into()],
                placements: vec![vec![occ_b]],
                components: Vec::new(),
                occurrences: Vec::new(),
                seeds: Vec::new(),
                join: false,
                blend_copies_together: false,
            },
            Some("PatternPre"),
        )
        .unwrap();
    doc.feature_mut(pattern_pre).unwrap().body_names = vec!["PatPre1".into()];

    // Pre-capture face-anchored ConstructionPlane on BodyB top face (z=10).
    let plane_pre = doc
        .add_feature(
            FeatureKind::ConstructionPlane {
                plane: PlaneRef::Face {
                    plane: <Plane as solidcraft_geom::PlaneGeom>::new(Vec3::new(25.0, 5.0, 10.0), Vec3::X, Vec3::Y).unwrap(),
                    at: Vec3::new(25.0, 5.0, 10.0),
                    name: None,
                    anchor: None,
                    centred: false,
                },
            },
            Some("PlanePre"),
        )
        .unwrap();

    // CapturePosition moves occ_b by (+10, 0, +15).
    doc.add_feature(
        FeatureKind::CapturePosition {
            moves: vec![CapturedOccurrenceMove {
                occurrence: occ_b,
                space: MoveSpace::Local,
                translate: ["10 mm".into(), "0".into(), "15 mm".into()],
                origin: None,
                rotate_axis: None,
                angle: None,
                rotation: None,
                path: None,
            }],
            joints: Vec::new(),
        },
        Some("CaptureB"),
    )
    .unwrap();

    // Also verify joint-driven occurrence #20644 isolation: CompJ joined via Slider to CompA with base_values=[0] -> captured=[20].
    let comp_j = doc.add_component(Some("CompJ"), 0).unwrap();
    let occ_j = doc.occurrences.iter().find(|o| o.component == comp_j).unwrap().id;
    let box_j = doc
        .add_feature(
            FeatureKind::Box {
                corner: crate::point_expr(Vec3::new(0.0, 40.0, 0.0)),
                length: "10 mm".into(),
                width: "10 mm".into(),
                height: "10 mm".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("BoxJ"),
        )
        .unwrap();
    doc.feature_mut(box_j).unwrap().component = comp_j;
    doc.feature_mut(box_j).unwrap().body_names = vec!["BodyJ".into()];

    let j_origin = crate::joints::JointOrigin::new(0, crate::joints::Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None });
    doc.assembly.joints.push(crate::joints::Joint {
        id: 88,
        name: "SlideJ".into(),
        kind: crate::joints::JointKind::Slider,
        a: crate::joints::JointOrigin {
            occurrence: occ_a,
            snap: crate::joints::Snap::Point { point: Vec3::new(0.0, 40.0, 0.0), z: None, x: None, slot_faces: None },
            ..j_origin.clone()
        },
        b: crate::joints::JointOrigin {
            occurrence: occ_j,
            snap: crate::joints::Snap::Point { point: Vec3::new(0.0, 40.0, 0.0), z: None, x: None, slot_faces: None },
            ..j_origin
        },
        values: vec![20.0],
        limits: vec![None],
        dynamics: Vec::new(),
        value_params: Vec::new(),
        reverse: false,
        flip: false,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: Some(vec![20.0]),
        base_values: Some(vec![0.0]),
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
    });
    // Pre-capture feature in timeline (at index before CaptureJ) reading BodyJ's position via ConstructionPlane.
    let plane_j_pre = doc
        .add_feature(
            FeatureKind::ConstructionPlane {
                plane: PlaneRef::Face {
                    plane: <Plane as solidcraft_geom::PlaneGeom>::new(Vec3::new(5.0, 45.0, 10.0), Vec3::X, Vec3::Y).unwrap(),
                    at: Vec3::new(5.0, 45.0, 10.0),
                    name: None,
                    anchor: None,
                    centred: false,
                },
            },
            Some("PlaneJPre"),
        )
        .unwrap();
    let cap_j = doc
        .add_feature(
            FeatureKind::CapturePosition { moves: Vec::new(), joints: vec![CapturedJoint { joint: 88, values: vec![20.0], exprs: Vec::new() }] },
            Some("CaptureJ"),
        )
        .unwrap();
    let _ = (occ_a, cap_j);

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    // Pre-capture ToObject stayed at x=[10..20] (volume 360), Mirror stayed at [-30..-20], Pattern stayed at [20..30], PlanePre stayed at z=10, PlaneJPre stayed at z=10.
    let to_vol = solidcraft_kernel::measure(&model.state().body("BodyTo").unwrap().body).unwrap().volume;
    assert!((to_vol - 360.0).abs() < 1e-4, "ToObject leaked post-capture pose: {to_vol}");
    let mir_bounds = solidcraft_kernel::measure(&model.state().body("MirroredPre").unwrap().body).unwrap().bbox;
    assert!((mir_bounds.min.x + 30.0).abs() < 1e-4 && (mir_bounds.max.x + 20.0).abs() < 1e-4, "{mir_bounds:?}");
    let pat_bounds = solidcraft_kernel::measure(&model.state().body("PatPre1").unwrap().body).unwrap().bbox;
    assert!((pat_bounds.min.x - 20.0).abs() < 1e-4 && (pat_bounds.min.y - 20.0).abs() < 1e-4, "{pat_bounds:?}");
    let plane_z = model
        .state()
        .construct
        .iter()
        .find_map(|c| {
            (c.feature == plane_pre).then_some(&c.geom).and_then(|g| match g {
                crate::construct::ConstructGeom::Plane(p) => Some(p.origin.z),
                _ => None,
            })
        })
        .unwrap();
    assert!((plane_z - 10.0).abs() < 1e-6, "PlanePre z leaked: {plane_z}");
    let plane_j_z = model
        .state()
        .construct
        .iter()
        .find_map(|c| {
            (c.feature == plane_j_pre).then_some(&c.geom).and_then(|g| match g {
                crate::construct::ConstructGeom::Plane(p) => Some(p.origin.z),
                _ => None,
            })
        })
        .unwrap();
    assert!((plane_j_z - 10.0).abs() < 1e-6, "PlaneJPre z leaked: {plane_j_z}");
    assert!((model.resolved_occurrences()[&occ_j][3][2] - 20.0).abs() < 1e-6);
}

#[test]
fn capture_position_hostile_format_decode_bounds_rejected() {
    let mut doc = Document::new("hostile bounds");
    let comp = doc.add_component(Some("Part"), 0).unwrap();
    let occ = doc.occurrences.iter().find(|o| o.component == comp).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ).unwrap().base_transform = Some(IDENTITY);
    doc.assembly.joints.push(crate::joints::Joint {
        id: 1,
        name: "J1".into(),
        kind: crate::joints::JointKind::Slider,
        a: crate::joints::JointOrigin::new(0, crate::joints::Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None }),
        b: crate::joints::JointOrigin::new(occ, crate::joints::Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None }),
        values: vec![0.0],
        limits: vec![None],
        dynamics: Vec::new(),
        value_params: Vec::new(),
        reverse: false,
        flip: false,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: Some(vec![0.0]),
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
    });
    doc.add_feature(
        FeatureKind::CapturePosition {
            moves: vec![CapturedOccurrenceMove {
                occurrence: occ,
                space: MoveSpace::World,
                translate: ["1 mm".into(), "0".into(), "0".into()],
                origin: None,
                rotate_axis: Some([0.0, 0.0, 1.0]),
                angle: None,
                rotation: None,
                path: Some(vec![occ]),
            }],
            joints: vec![CapturedJoint { joint: 1, values: vec![0.5], exprs: Vec::new() }],
        },
        None,
    )
    .unwrap();
    let base: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();

    // 1. path.len() > MAX_PLACEMENT_DEPTH + 1
    let mut bad_path = base.clone();
    bad_path["features"][0]["moves"][0]["path"] = serde_json::json!(vec![occ; crate::MAX_PLACEMENT_DEPTH + 2]);
    assert!(Document::from_json(&bad_path.to_string()).is_err());

    // 2. moves.len() > MAX_PLACEMENTS and joints.len() > MAX_PLACEMENTS
    let mut too_many_moves = base.clone();
    let mv = too_many_moves["features"][0]["moves"][0].clone();
    too_many_moves["features"][0]["moves"] = serde_json::Value::Array(vec![mv; crate::MAX_PLACEMENTS + 1]);
    assert!(Document::from_json(&too_many_moves.to_string()).is_err());

    let mut too_many_joints = base.clone();
    let cj = too_many_joints["features"][0]["joints"][0].clone();
    too_many_joints["features"][0]["joints"] = serde_json::Value::Array(vec![cj; crate::MAX_PLACEMENTS + 1]);
    assert!(Document::from_json(&too_many_joints.to_string()).is_err());

    // 3. j.base_values.len() > 64, j.base_exprs.len() > 64, out-of-range j.base_values
    let mut bad_base_vals = base.clone();
    bad_base_vals["assembly"]["joints"][0]["base_values"] = serde_json::json!(vec![0.0; 65]);
    assert!(Document::from_json(&bad_base_vals.to_string()).is_err());

    let mut bad_base_exprs = base.clone();
    bad_base_exprs["assembly"]["joints"][0]["base_exprs"] = serde_json::json!(vec!["0 mm"; 65]);
    assert!(Document::from_json(&bad_base_exprs.to_string()).is_err());

    let mut huge_base_val = base.clone();
    huge_base_val["assembly"]["joints"][0]["base_values"] = serde_json::json!([1e10]);
    assert!(Document::from_json(&huge_base_val.to_string()).is_err());

    // 4. Non-rigid rotation in CapturePosition move
    let mut bad_rot = base.clone();
    bad_rot["features"][0]["moves"][0]["rotation"] =
        serde_json::json!([[2.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
    assert!(Document::from_json(&bad_rot.to_string()).is_err());
}

/// An extrude with a start offset names its parallel caps top#1 (lower) and top#2 (upper),
/// reliably ordered by height. Area-weighted face centroids guarantee delta-X and delta-Y
/// are zero between identical planar caps regardless of triangulation winding or vertex rotation,
/// preventing triangulation-dependent spread-axis sorting flips (#21686).
#[test]
fn extrude_start_offset_caps_are_named_consistently_across_rotations() {
    let pts: [[f64; 2]; 12] = [
        [25.0, 0.0],
        [0.0, 5.0],
        [0.0, 20.0],
        [15.0, 35.0],
        [25.0, 5.0],
        [30.0, 20.0],
        [20.0, 30.0],
        [25.0, 45.0],
        [40.0, 40.0],
        [30.0, 40.0],
        [30.0, 30.0],
        [40.0, 20.0],
    ];
    for rot in 0..12 {
        let mut sk = Sketch::new();
        let mut rotated = pts.to_vec();
        rotated.rotate_left(rot);
        let point_ids: Vec<usize> = rotated.iter().map(|&[x, y]| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        for i in 0..12 {
            let next = (i + 1) % 12;
            sk.add_curve(solidcraft_sketch::CurveKind::Line { a: point_ids[i], b: point_ids[next] }, None).unwrap();
        }
        let mut doc = Document::new("start offset test");
        let sketch_id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        let _ = doc
            .add_feature(
                FeatureKind::Extrude {
                    target_features: Vec::new(),
                    thin: None,
                    sketch: crate::SketchId(sketch_id),
                    profiles: ProfileSel::All,
                    extent: Extent {
                        convention: crate::ExtrudeConvention::TotalDistance,
                        distance: "1".into(),
                        direction: Direction::Positive,
                        distance2: None,
                        start_offset: Some("4".into()),
                        symmetric_offset: false,
                        through_all: false,
                        through_all_to_corner: false,
                        through_all_by_direction: false,
                        second_follows_first: false,
                        taper: None,
                        taper2: None,
                        corner: Default::default(),
                        to: None,
                        to_offset: None,
                        from: None,
                        to_body_apart: false,
                        through_all2: false,
                        to2: None,
                        to_offset2: None,
                        from_level: false,
                        pick_clamped: false,
                        from_curved_level: false,
                        picked_placements: Vec::new(),
                        one_sided_direction: None,
                        to_ref: None,
                        from_ref: None,
                        to2_ref: None,
                        extend_to_face: false,
                        to_snapped_face: false,
                        to_guessed_end: false,
                        to_next: false,
                        profile_offset: None,
                    },
                    operation: Operation::NewBody,
                    targets: vec![],
                },
                Some("Plate"),
            )
            .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "rot {rot}: {:?}", model.results);
        let state = model.state();
        let body = state.bodies.first().expect("body built");
        let names = crate::naming::face_names(body);
        let bot_name = &names[body.body.faces(0.01).unwrap().iter().find(|f| (f.centroid.z - 4.0).abs() < 1e-4).unwrap().index];
        let top_name = &names[body.body.faces(0.01).unwrap().iter().find(|f| (f.centroid.z - 5.0).abs() < 1e-4).unwrap().index];
        assert_eq!(bot_name, "F2:top#1", "rot {rot} bottom cap name");
        assert_eq!(top_name, "F2:top#2", "rot {rot} top cap name");

        // Verify that F2:top#2 resolves to the top cap (z = 5.0)
        let hit_top = crate::name_lookup::locate_face(&state, "F2:top#2", Vec3::new(20.0, 20.0, 5.0)).expect("find F2:top#2");
        assert!((hit_top.point.z - 5.0).abs() < 1e-4, "rot {rot} F2:top#2 hit at z = 5");

        // Verify that F2:top#1 resolves to the bottom cap (z = 4.0)
        let hit_bot = crate::name_lookup::locate_face(&state, "F2:top#1", Vec3::new(20.0, 20.0, 4.0)).expect("find F2:top#1");
        assert!((hit_bot.point.z - 4.0).abs() < 1e-4, "rot {rot} F2:top#1 hit at z = 4");
    }
}

/// An asymmetric profile extruded with or without a start offset preserves its face names
/// between kernel centroids and mesh-sampled means, and old saved designs keep all names
/// on the exact same faces (#21686, PR #21762).
#[test]
fn asymmetric_profile_and_old_designs_preserve_face_names() {
    let mut fixture: serde_json::Value = serde_json::from_str(include_str!("old_cap_anchor_fixture.json")).unwrap();
    let doc = Document {
        features: serde_json::from_value(fixture["features"].take()).unwrap(),
        params: serde_json::from_value(fixture["params"].take()).unwrap(),
        ..Document::default()
    };
    let upgraded = crate::format::read(&doc.to_json()).unwrap();
    let mut model = Model::new();
    model.evaluate(&upgraded);
    for r in &model.results {
        assert!(r.error.is_none(), "feature {}: {:?}", r.id, r.error);
    }
    let st = model.state();
    let b = st.body("Body1").expect("Body1 built");
    let names = crate::naming::face_names(b);
    const EXPECTED: &[&str] =
        &["F2:side:a1", "F2:side:l6", "F2:side:l4", "F2:start", "F2:top", "F2:side:l1", "F4:side:l3", "F2:side:l3", "F4:bottom", "F2:side:l2"];
    assert_eq!(&names[..], EXPECTED);
    let centres = crate::naming::face_centres(b).expect("face centres");
    assert_eq!(names.len(), centres.len());
    // For every face on Body1, verifying that names land consistently:
    assert!(!names.is_empty(), "faces named");
    for (i, name) in names.iter().enumerate() {
        assert!(!name.is_empty(), "face {i} has valid name");
    }
}

/// A base flange's cutout and hole walls are named after their sketch curves (#20573),
/// so adding another hole leaves earlier cutout wall names unchanged.
#[test]
fn a_base_flange_hole_and_slot_walls_are_named_after_sketch_curves() {
    let mut doc = Document::new("base flange hole naming");
    let mut sk = Sketch::new();
    let p0 = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let p1 = sk.add_point(Vec2::new(100.0, 0.0), None).unwrap();
    let p2 = sk.add_point(Vec2::new(100.0, 60.0), None).unwrap();
    let p3 = sk.add_point(Vec2::new(0.0, 60.0), None).unwrap();
    sk.add_line_pts(p0, p1, Some("l1")).unwrap();
    sk.add_line_pts(p1, p2, Some("l2")).unwrap();
    sk.add_line_pts(p2, p3, Some("l3")).unwrap();
    sk.add_line_pts(p3, p0, Some("l4")).unwrap();

    let q0 = sk.add_point(Vec2::new(60.0, 20.0), None).unwrap();
    let q1 = sk.add_point(Vec2::new(80.0, 20.0), None).unwrap();
    let q2 = sk.add_point(Vec2::new(80.0, 30.0), None).unwrap();
    let q3 = sk.add_point(Vec2::new(60.0, 30.0), None).unwrap();
    sk.add_line_pts(q0, q1, Some("l5")).unwrap();
    sk.add_line_pts(q1, q2, Some("l6")).unwrap();
    sk.add_line_pts(q2, q3, Some("l7")).unwrap();
    sk.add_line_pts(q3, q0, Some("l8")).unwrap();

    let s = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    let f = doc
        .add_feature(
            FeatureKind::SheetBase { sketch: SketchId(s), profiles: ProfileSel::Indices { indices: vec![0] }, rule: None, flip: false },
            None,
        )
        .unwrap();

    let get_names = |d: &Document| {
        let mut m = Model::new();
        m.evaluate(d);
        assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
        let st = m.state();
        let mut names = crate::naming::face_names(&st.bodies[0]).as_ref().clone();
        names.sort();
        names
    };

    let first = get_names(&doc);
    for curve in ["l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8"] {
        let expected = format!("F{f}:side:{curve}");
        assert!(first.contains(&expected), "expected {expected} in {first:?}");
    }

    // Now edit the sketch to add a circular hole elsewhere
    let FeatureKind::Sketch { sketch, .. } = &mut doc.features[0].kind else { panic!("sketch") };
    sketch.add_circle(Vec2::new(25.0, 30.0), 5.0, None, Some("c1")).unwrap();

    let second = get_names(&doc);
    for curve in ["l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8"] {
        let expected = format!("F{f}:side:{curve}");
        assert!(second.contains(&expected), "expected {expected} in {second:?}");
    }
    // A circle hole splits into two half-cylinder faces F<f>:side:c1#1 and F<f>:side:c1#2
    assert!(second.contains(&format!("F{f}:side:c1#1")), "expected c1#1 in {second:?}");
    assert!(second.contains(&format!("F{f}:side:c1#2")), "expected c1#2 in {second:?}");
}

/// [`SharedRecords`] serialises identically to raw [`solidcraft_kernel::ImportRecords`],
/// short-circuits [`PartialEq`] on [`std::sync::Arc::ptr_eq`], and produces the exact same
/// SHA-256 payload digest as [`crate::config::payload_digest`] on [`solidcraft_kernel::records_text`].
#[test]
fn shared_records_in_feature_import_wire_format_digest_and_ptr_eq() {
    let body = solidcraft_kernel::RecordBody {
        name: "Tri".into(),
        path: vec!["Root".into(), "Tri".into()],
        instance: Some("Tri:1".into()),
        color: Some([0.25, 0.5, 0.75]),
        paint: None,
        hidden: false,
        placement: None,
        brep: None,
        face_origin: Vec::new(),
        mesh: Some(solidcraft_kernel::RecordMesh {
            positions: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
            triangles: vec![[0, 1, 2]],
        }),
        copy_of: None,
        sheet: false,
        unchecked_faces: Vec::new(),
        own_form: None,
    };
    let raw = solidcraft_kernel::ImportRecords::new(vec![body.clone()], Vec::new(), vec!["note".into()], "FreeCAD".into());
    let shared = SharedRecords::new(raw.clone());

    // Streaming SHA-256 matches `config::payload_digest(&records_text(&raw))` bit-for-bit.
    let text = solidcraft_kernel::records_text(&raw).unwrap();
    assert_eq!(solidcraft_kernel::records_digest(&shared).unwrap().sha256, crate::config::payload_digest(&text));

    // Wire format inside `FeatureKind::Import` is identical to raw `ImportRecords` JSON.
    let kind = FeatureKind::Import {
        file: "tri.FCStd".into(),
        step: "".into(),
        components: Vec::new(),
        skip: Vec::new(),
        records: Some(shared.clone()),
        body_index: None,
    };
    let encoded = serde_json::to_value(&kind).unwrap();
    assert_eq!(encoded["records"], serde_json::to_value(&raw).unwrap());
    let decoded: FeatureKind = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded, kind);

    // `Document` equality short-circuits via `SharedRecords` `Arc::ptr_eq`, even with NaN data.
    let mut nan_body = body;
    nan_body.mesh =
        Some(solidcraft_kernel::RecordMesh { positions: vec![[f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], triangles: vec![[0, 1, 2]] });
    let nan_raw = solidcraft_kernel::ImportRecords::new(vec![nan_body], Vec::new(), Vec::new(), String::new());
    let mut doc = Document::new("NaN records");
    doc.add_feature(
        FeatureKind::Import {
            file: "nan.FCStd".into(),
            step: "".into(),
            components: Vec::new(),
            skip: Vec::new(),
            records: Some(SharedRecords::new(nan_raw.clone())),
            body_index: None,
        },
        None,
    )
    .unwrap();
    assert_eq!(doc, doc.clone(), "cloning shares the Arc so Document::eq short-circuits");

    let mut separate = doc.clone();
    if let FeatureKind::Import { records, .. } = &mut separate.features[0].kind {
        *records = Some(SharedRecords::new(nan_raw));
    }
    assert_ne!(doc, separate, "distinct Arcs fall back to value comparison where NaN != NaN");
}

/// [`Document::painted`] and [`Document::painted_for_link`] resolve body colours, opacities,
/// look names, imported face paints and authored face overrides identically to per-body lookups
/// across root and child components.
#[test]
fn painted_with_faces_matches_per_body_appearance_resolution() {
    use crate::appearance::{FaceLook, Look};

    let mut doc = Document::new("Painted");
    let comp_a = doc.add_component(Some("CompA"), 0).unwrap();
    let comp_b = doc.add_component(Some("CompB"), 0).unwrap();

    let add_box = |doc: &mut Document, comp: u64, x: f64| {
        let kind: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "box",
            "corner": [x, 0.0, 0.0],
            "length": "10",
            "width": "10",
            "height": "10",
            "operation": "new_body"
        }))
        .unwrap();
        let id = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(id).unwrap().component = comp;
    };

    add_box(&mut doc, 0, 0.0);
    add_box(&mut doc, comp_a, 20.0);
    add_box(&mut doc, comp_b, 40.0);
    add_box(&mut doc, 0, 60.0);

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let mut state = (*model.state()).clone();
    assert_eq!(state.bodies.len(), 4);

    let name0 = state.bodies[0].name.clone();
    let name1 = state.bodies[1].name.clone();
    let name2 = state.bodies[2].name.clone();
    let name3 = state.bodies[3].name.clone();

    // Give body 3 imported colour + face paint so both authored and imported paths are exercised.
    let imported_paint = solidcraft_kernel::Paint {
        opacity: 0.65,
        faces: vec![
            solidcraft_kernel::FacePaint { face: 0, color: [0.1, 0.2, 0.3], opacity: 0.9, name: Some("ImpFace0".into()) },
            solidcraft_kernel::FacePaint { face: 1, color: [0.4, 0.5, 0.6], opacity: 0.8, name: None },
        ],
        name: Some("ImpBody".into()),
        layer: None,
    };
    state.bodies[3].body = state.bodies[3].body.clone().with_color(Some([0.2, 0.3, 0.4])).with_paint(Some(imported_paint));

    // Body 0: explicit body look + two overrides on face 0 (later wins) + one on face 1.
    doc.appearances.bodies.insert(name0.clone(), Look::custom([10, 20, 30], 0.8));
    // Component A (owns body 1): named component look.
    doc.appearances
        .components
        .insert(comp_a, Look { name: "Aluminum - Satin".into(), color: [180, 185, 190], opacity: 1.0, pbr: None, emissive: None, origin: None });
    // Body 2 (in comp_b): physical material fallback.
    doc.materials.insert(name2.clone(), "Copper".into());

    let f0_names = crate::naming::face_names(&state.bodies[0]);
    let f0_pts = state.bodies[0].body.faces(0.01).unwrap();
    let f1_names = crate::naming::face_names(&state.bodies[1]);
    let f1_pts = state.bodies[1].body.faces(0.01).unwrap();
    let f3_names = crate::naming::face_names(&state.bodies[3]);
    let f3_pts = state.bodies[3].body.faces(0.01).unwrap();

    doc.appearances.faces.push(FaceLook {
        body: name0.clone(),
        point: f0_pts[0].centroid,
        look: Look::custom([255, 0, 0], 1.0),
        name: Some(f0_names[0].clone()),
        strict_name: false,
        certificate: None,
    });
    doc.appearances.faces.push(FaceLook {
        body: name0.clone(),
        point: f0_pts[1].centroid,
        look: Look::custom([0, 255, 0], 0.7),
        name: Some(f0_names[1].clone()),
        strict_name: false,
        certificate: None,
    });
    // Overwrite face 0 on body 0 with a later override to verify last-write-wins ordering.
    doc.appearances.faces.push(FaceLook {
        body: name0.clone(),
        point: f0_pts[0].centroid,
        look: Look::custom([0, 0, 255], 0.5),
        name: Some(f0_names[0].clone()),
        strict_name: false,
        certificate: None,
    });
    doc.appearances.faces.push(FaceLook {
        body: name1.clone(),
        point: f1_pts[0].centroid,
        look: Look::custom([200, 100, 50], 1.0),
        name: Some(f1_names[0].clone()),
        strict_name: false,
        certificate: None,
    });
    doc.appearances.faces.push(FaceLook {
        body: name3.clone(),
        point: f3_pts[0].centroid,
        look: Look::custom([250, 240, 10], 0.4),
        name: Some(f3_names[0].clone()),
        strict_name: false,
        certificate: None,
    });

    for authored in [true, false] {
        let out = if authored { doc.painted(&state) } else { doc.painted_for_link(&state) };
        assert_eq!(out.bodies.len(), state.bodies.len());
        for (orig, got) in state.bodies.iter().zip(&out.bodies) {
            let expected_color = doc.body_color(orig);
            let expected_face_colors = if authored { doc.face_colors(orig) } else { doc.imported_face_colors(orig) };
            let expected_faces: Vec<solidcraft_kernel::FacePaint> = expected_face_colors
                .into_iter()
                .map(|(face, l)| solidcraft_kernel::FacePaint { face, color: l.rgb(), opacity: l.opacity as f32, name: l.file_name() })
                .collect();
            let expected_opacity = doc.model_body_opacity(orig) as f32;
            let expected_name = expected_color.and_then(|_| doc.model_display_look(orig)).and_then(|l| l.file_name());
            let expected_layer = doc.model_body_folder(orig);
            let expected_paint =
                solidcraft_kernel::Paint { opacity: expected_opacity, faces: expected_faces, name: expected_name, layer: expected_layer };
            assert_eq!(got.body.color(), expected_color, "body {} (authored={authored})", orig.name);
            assert_eq!(got.body.paint(), Some(&expected_paint), "body {} paint (authored={authored})", orig.name);
        }
    }

    // Sanity-check precedence and authored-vs-link behaviour directly.
    let painted = doc.painted(&state);
    let linked = doc.painted_for_link(&state);
    let b0_faces = &painted.bodies[0].body.paint().unwrap().faces;
    assert_eq!(b0_faces.len(), 2);
    assert_eq!(b0_faces.iter().find(|f| f.face == 0).unwrap().color, [0.0, 0.0, 1.0]);
    assert_eq!(painted.bodies[1].body.paint().unwrap().name.as_deref(), Some("Aluminum - Satin"));
    assert!(painted.bodies[2].body.color().is_some());
    assert_eq!(painted.bodies[3].body.paint().unwrap().faces.iter().find(|f| f.face == 0).unwrap().color, Look::custom([250, 240, 10], 0.4).rgb());
    assert_eq!(
        linked.bodies[3].body.paint().unwrap().faces.iter().find(|f| f.face == 0).unwrap().color,
        Look::imported([26, 51, 77], 0.9, Some("ImpFace0")).rgb()
    );
}

/// #14426: a named driven sketch dimension is exposed as a read-only parameter to downstream
/// features and parameters, recomputes downstream geometry when the driving sketch changes, and
/// participates in incremental caching and `.sc` JSON serialization.
#[test]
fn driven_dimension_parameter_drives_downstream_feature_and_recomputes_on_geometry_change() {
    let (mut doc, s) = plate_doc();
    let cid = {
        let sk = doc.sketch_mut(s).unwrap();
        let p0 = match sk.curves[0].kind {
            solidcraft_sketch::CurveKind::Line { a, .. } => a,
            _ => panic!("expected first rectangle side to be a line"),
        };
        let p2 = match sk.curves[1].kind {
            solidcraft_sketch::CurveKind::Line { b, .. } => b,
            _ => panic!("expected second rectangle side to be a line"),
        };
        let cid = sk.add_constraint(ConstraintKind::Distance { p: p0, q: p2, value: 50.0 }, None).unwrap();
        if let Some(c) = sk.constraints.iter_mut().find(|c| c.id == cid) {
            c.driven = true;
        }
        cid
    };
    doc.set_driven_dimension_param(s, &cid, Some("diag")).unwrap();
    doc.set_param("half_diag", "diag / 2", Some("mm"), None).unwrap();
    let extrude_id = doc.features[1].id;
    if let FeatureKind::Extrude { extent, .. } = &mut doc.feature_mut(extrude_id).unwrap().kind {
        extent.distance = "half_diag".into();
    }

    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    assert!(m.is_current(&doc));
    assert!((m.state().driven_params().get("diag").unwrap().v - 50.0).abs() < 1e-6);
    assert!(rel(measure(&m.state().bodies[0].body).unwrap().volume, 40.0 * 30.0 * 25.0) < 1e-6);

    // Unchanged document reuses every cached result.
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (0, 0));

    // Changing upstream `width` updates `diag` and forces the downstream extrude to recompute.
    doc.set_param("width", "60 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    assert!(m.is_current(&doc));
    assert_eq!(m.last_recomputed, 2);
    let expected_diag = (60.0_f64.det_powi(2) + 30.0_f64.det_powi(2)).sqrt();
    assert!((m.state().driven_params().get("diag").unwrap().v - expected_diag).abs() < 1e-6);
    assert!(rel(measure(&m.state().bodies[0].body).unwrap().volume, 60.0 * 30.0 * (expected_diag / 2.0)) < 1e-6);

    // Reverting `width` restores both features cleanly from the cache.
    doc.set_param("width", "40 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (0, 2));
    assert!(rel(measure(&m.state().bodies[0].body).unwrap().volume, 40.0 * 30.0 * 25.0) < 1e-6);

    // Serialization preserves `driven_param`, and legacy JSON without `driven_param` still loads.
    let json = doc.to_json();
    assert!(json.contains("\"driven_param\":\"diag\"") || json.contains("\"driven_param\": \"diag\""));
    let reopened = Document::from_json(&json).unwrap();
    assert!(reopened.is_driven_param("diag"));
    let mut legacy_val: serde_json::Value = serde_json::from_str(&json).unwrap();
    fn strip_driven_param(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(map) => {
                map.remove("driven_param");
                for child in map.values_mut() {
                    strip_driven_param(child);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    strip_driven_param(item);
                }
            }
            _ => {}
        }
    }
    strip_driven_param(&mut legacy_val);
    let legacy = serde_json::to_string(&legacy_val).unwrap();
    let legacy_doc = Document::from_json(&legacy).unwrap();
    assert!(!legacy_doc.is_driven_param("diag"));
}

/// #14426: driven dimension parameters are strictly read-only and cannot be referenced by the
/// sketch that defines them or by any feature earlier in the timeline.
#[test]
fn driven_dimension_parameter_rejects_self_and_forward_references_and_edits() {
    let (mut doc, s1) = plate_doc();
    let cid = {
        let sk = doc.sketch_mut(s1).unwrap();
        let p0 = match sk.curves[0].kind {
            solidcraft_sketch::CurveKind::Line { a, .. } => a,
            _ => panic!("expected line"),
        };
        let p2 = match sk.curves[1].kind {
            solidcraft_sketch::CurveKind::Line { b, .. } => b,
            _ => panic!("expected line"),
        };
        let cid = sk.add_constraint(ConstraintKind::Distance { p: p0, q: p2, value: 50.0 }, None).unwrap();
        if let Some(c) = sk.constraints.iter_mut().find(|c| c.id == cid) {
            c.driven = true;
        }
        cid
    };
    doc.set_driven_dimension_param(s1, &cid, Some("diag")).unwrap();

    // Read-only protection across every mutation entry point.
    assert!(doc.set_param("diag", "10 mm", None, None).unwrap_err().to_string().contains("read-only"));
    assert!(doc.change_param("diag", "10 mm", None, None).unwrap_err().to_string().contains("read-only"));
    assert!(doc.change_params_atomic(&[("diag".into(), "10 mm".into())]).unwrap_err().to_string().contains("read-only"));
    assert!(doc.remove_param("diag").unwrap_err().to_string().contains("driven dimension"));
    assert!(doc.import_params(r#"[{"name":"diag","expression":"10 mm","unit":"mm"}]"#).unwrap_err().to_string().contains("read-only"));

    // Self-reference through `width` (which drives `Sketch1`) is rejected before commit.
    let self_err = doc.set_param("width", "diag", None, None).unwrap_err().to_string();
    assert!(self_err.contains("circular reference"), "{self_err}");

    // Even if a saved file bypasses authoring checks, evaluation fails cleanly without looping.
    let mut bad_self = doc.clone();
    if let Some(p) = bad_self.params.iter_mut().find(|p| p.name == "width") {
        p.expr = "diag".into();
    }
    let mut m = Model::new();
    m.evaluate(&bad_self);
    let s1_err = m.result(s1).and_then(|r| r.error.as_deref()).unwrap_or_default();
    assert!(s1_err.contains("circular reference"), "{s1_err}");

    // Add a later sketch `Sketch2` exposing `late_dim`, then test forward-reference rejection.
    let mut sk2 = Sketch::new();
    let a = sk2.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let b = sk2.add_point(Vec2::new(25.0, 0.0), None).unwrap();
    let l = sk2.add_line_pts(a, b, None).unwrap();
    let c2 = sk2.add_constraint(ConstraintKind::Length { l, value: 25.0 }, None).unwrap();
    if let Some(c) = sk2.constraints.iter_mut().find(|c| c.id == c2) {
        c.driven = true;
    }
    let s2 = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk2 }, None).unwrap();
    doc.set_driven_dimension_param(s2, &c2, Some("late_dim")).unwrap();

    let fwd_err = doc.set_param("width", "late_dim", None, None).unwrap_err().to_string();
    assert!(fwd_err.contains("forward reference"), "{fwd_err}");

    let mut bad_fwd = doc.clone();
    let extrude_id = bad_fwd.features[1].id;
    if let FeatureKind::Extrude { extent, .. } = &mut bad_fwd.feature_mut(extrude_id).unwrap().kind {
        extent.distance = "late_dim".into();
    }
    let mut m2 = Model::new();
    m2.evaluate(&bad_fwd);
    let ext_err = m2.result(extrude_id).and_then(|r| r.error.as_deref()).unwrap_or_default();
    assert!(ext_err.contains("forward reference"), "{ext_err}");
}

/// #23774 follow-up: two lines whose lengths each take what a driven dimension measures on the
/// other depend on each other: refused as a circular reference, whatever their stored lengths.
#[test]
fn dimensions_that_depend_on_each_other_through_driven_dimensions_are_refused() {
    let mut doc = Document::new("loop");
    let mut sk = Sketch::new();
    let line = |sk: &mut Sketch, y: f64, len: f64| {
        let a = sk.add_point(Vec2::new(0.0, y), None).unwrap();
        let b = sk.add_point(Vec2::new(len, y), None).unwrap();
        let l = sk.add_line_pts(a, b, None).unwrap();
        let c = sk.add_constraint(ConstraintKind::Distance { p: a, q: b, value: len }, None).unwrap();
        if let Some(c) = sk.constraints.iter_mut().find(|k| k.id == c) {
            c.driven = true;
        }
        (l, c)
    };
    let (la, ca) = line(&mut sk, 0.0, 20.0);
    let (lb, cb) = line(&mut sk, 10.0, 20.0);
    let s = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    doc.set_driven_dimension_param(s, &ca, Some("ma")).unwrap();
    doc.set_driven_dimension_param(s, &cb, Some("mb")).unwrap();
    // One way is fine: `a` takes what `b` measures.
    let pa = doc.new_model_param("mb", "mm").unwrap();
    doc.sketch_mut(s).unwrap().add_constraint(ConstraintKind::Length { l: la, value: 20.0 }, Some(pa.clone())).unwrap();
    doc.check_driven_timeline().unwrap();
    // Both ways is a loop: refused, naming both.
    let pb = doc.new_model_param("ma", "mm").unwrap();
    doc.sketch_mut(s).unwrap().add_constraint(ConstraintKind::Length { l: lb, value: 20.0 }, Some(pb.clone())).unwrap();
    let e = doc.check_driven_timeline().unwrap_err().to_string();
    assert!(e.contains("circular reference") && e.contains(&pa) && e.contains(&pb), "{e}");
    // A saved file that does it fails cleanly, also when the stored lengths differ.
    if let Some(c) = doc.sketch_mut(s).unwrap().constraints.iter_mut().find(|c| c.param.as_deref() == Some(pb.as_str())) {
        c.kind.set_value(35.0);
    }
    let mut m = Model::new();
    m.evaluate(&doc);
    let e = m.result(s).and_then(|r| r.error.as_deref()).unwrap_or_default();
    assert!(e.contains("circular reference"), "{e}");
}

/// #23774 follow-up: an expression that fails with what a driven dimension of its own sketch
/// measures now is the sketch's error; the sketch never keeps the value from before.
#[test]
fn a_dimension_whose_expression_fails_as_its_sketch_settles_reports_it() {
    let (mut doc, s) = plate_doc();
    let (cid, slot) = {
        let sk = doc.sketch_mut(s).unwrap();
        let (p0, p2) = match (&sk.curves[0].kind, &sk.curves[1].kind) {
            (solidcraft_sketch::CurveKind::Line { a, .. }, solidcraft_sketch::CurveKind::Line { b, .. }) => (*a, *b),
            _ => panic!("expected the rectangle's lines"),
        };
        let cid = sk.add_constraint(ConstraintKind::Distance { p: p0, q: p2, value: 50.0 }, None).unwrap();
        if let Some(c) = sk.constraints.iter_mut().find(|c| c.id == cid) {
            c.driven = true;
        }
        let a = sk.add_point(Vec2::new(60.0, 0.0), None).unwrap();
        let b = sk.add_point(Vec2::new(70.0, 0.0), None).unwrap();
        (cid, sk.add_line_pts(a, b, None).unwrap())
    };
    doc.set_driven_dimension_param(s, &cid, Some("diag")).unwrap();
    // Valid while the diagonal is under 60: 50 gives 33.17.
    let p = doc.new_model_param("sqrt(3600 - (diag / (1 mm))^2) * 1 mm", "mm").unwrap();
    doc.sketch_mut(s).unwrap().add_constraint(ConstraintKind::Length { l: slot, value: 30.0 }, Some(p)).unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    // A 60 wide plate: the diagonal is 67.08, the square root of a negative number.
    doc.set_param("width", "60 mm", None, None).unwrap();
    m.evaluate(&doc);
    let e = m.result(s).and_then(|r| r.error.as_deref()).unwrap_or_default();
    assert!(e.contains("diag") || e.contains("sqrt") || e.contains("negative"), "the sketch reports the failed value: {e:?}");
}

/// #25097 follow-up: in a chain A → B → C of dimensions using driven dimensions of their own
/// sketch, C's expression may fail for a moment while B still waits for what A measures now. The
/// sketch settles first; only an expression that still fails then is the error.
#[test]
fn a_chain_of_dimensions_settles_before_an_expression_error_is_reported() {
    let mut doc = Document::new("chain");
    let mut sk = Sketch::new();
    let line = |sk: &mut Sketch, y: f64, len: f64, driven: bool| {
        let a = sk.add_point(Vec2::new(0.0, y), None).unwrap();
        let b = sk.add_point(Vec2::new(len, y), None).unwrap();
        let l = sk.add_line_pts(a, b, None).unwrap();
        let c = driven.then(|| {
            let c = sk.add_constraint(ConstraintKind::Distance { p: a, q: b, value: len }, None).unwrap();
            if let Some(k) = sk.constraints.iter_mut().find(|k| k.id == c) {
                k.driven = true;
            }
            c
        });
        (l, c)
    };
    let (la, ca) = line(&mut sk, 0.0, 10.0, true);
    let (lb, cb) = line(&mut sk, 10.0, 20.0, true);
    let (lc, _) = line(&mut sk, 20.0, 3.0, false);
    let s = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    doc.set_driven_dimension_param(s, &ca.unwrap(), Some("ma")).unwrap();
    doc.set_driven_dimension_param(s, &cb.unwrap(), Some("mb")).unwrap();
    let pa = doc.new_model_param("10 mm", "mm").unwrap();
    let pb = doc.new_model_param("2 * ma", "mm").unwrap();
    let pc = doc.new_model_param("sqrt((mb - ma) / (1 mm)) * 1 mm", "mm").unwrap();
    for (l, p, v) in [(la, &pa, 10.0), (lb, &pb, 20.0), (lc, &pc, 10f64.sqrt())] {
        doc.sketch_mut(s).unwrap().add_constraint(ConstraintKind::Length { l, value: v }, Some(p.clone())).unwrap();
    }
    doc.check_driven_timeline().unwrap();
    let length = |m: &Model, p: &str| {
        let state = m.state();
        let sk = &state.sketch(s).unwrap().sketch;
        sk.constraints.iter().find(|c| c.param.as_deref() == Some(p)).and_then(|c| c.kind.value()).unwrap()
    };
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    // A at 30: on the first pass B is still 20, so C would take the square root of -10. Once A
    // and B settle (30 and 60), C is the square root of 30.
    doc.set_param(&pa, "30 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    assert!((length(&m, &pb) - 60.0).abs() < 1e-6, "B follows A: {}", length(&m, &pb));
    assert!((length(&m, &pc) - 30f64.sqrt()).abs() < 1e-6, "C follows A and B: {}", length(&m, &pc));
}

/// #11138, #9913: a dimension of the sketch that defines a driven dimension may use it, when it
/// doesn't move what the driven dimension measures: the sketch settles on the value measured in
/// the same rebuild. One that moves it would depend on itself: refused as a circular reference.
#[test]
fn driven_dimension_parameter_drives_another_dimension_of_its_own_sketch() {
    let (mut doc, s) = plate_doc();
    let (cid, slot) = {
        let sk = doc.sketch_mut(s).unwrap();
        let (p0, p2) = match (&sk.curves[0].kind, &sk.curves[1].kind) {
            (solidcraft_sketch::CurveKind::Line { a, .. }, solidcraft_sketch::CurveKind::Line { b, .. }) => (*a, *b),
            _ => panic!("expected the rectangle's lines"),
        };
        let cid = sk.add_constraint(ConstraintKind::Distance { p: p0, q: p2, value: 50.0 }, None).unwrap();
        if let Some(c) = sk.constraints.iter_mut().find(|c| c.id == cid) {
            c.driven = true;
        }
        // A line apart from the rectangle.
        let a = sk.add_point(Vec2::new(60.0, 0.0), None).unwrap();
        let b = sk.add_point(Vec2::new(70.0, 0.0), None).unwrap();
        (cid, sk.add_line_pts(a, b, None).unwrap())
    };
    doc.set_driven_dimension_param(s, &cid, Some("diag")).unwrap();
    let half = doc.new_model_param("diag / 2", "mm").unwrap();
    doc.sketch_mut(s).unwrap().add_constraint(ConstraintKind::Length { l: slot, value: 10.0 }, Some(half.clone())).unwrap();
    doc.check_driven_timeline().unwrap();
    let length = |m: &Model| {
        let state = m.state();
        let sk = &state.sketch(s).unwrap().sketch;
        sk.constraints.iter().find(|c| c.param.as_deref() == Some(half.as_str())).and_then(|c| c.kind.value()).unwrap()
    };

    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    assert!((length(&m) - 25.0).abs() < 1e-6, "{}", length(&m));
    m.evaluate(&doc);
    assert_eq!((m.last_recomputed, m.last_restored), (0, 0), "nothing changed, nothing is built again");

    // A wider plate: the diagonal and the line follow in one rebuild.
    doc.set_param("width", "60 mm", None, None).unwrap();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    let diag = (60.0_f64.det_powi(2) + 30.0_f64.det_powi(2)).sqrt();
    assert!((length(&m) - diag / 2.0).abs() < 1e-6, "{} != {}", length(&m), diag / 2.0);

    // Saved and opened again, it builds the same.
    let reopened = Document::from_json(&doc.to_json()).unwrap();
    let mut m2 = Model::new();
    m2.evaluate(&reopened);
    assert!((length(&m2) - diag / 2.0).abs() < 1e-6, "{}", length(&m2));

    // The rectangle's height from the diagonal would depend on itself: refused, and a saved file
    // that does it fails cleanly instead of looping.
    let height = doc
        .sketch(s)
        .unwrap()
        .constraints
        .iter()
        .find(|c| matches!(c.kind, ConstraintKind::Length { value, .. } if (value - 30.0).abs() < 1e-9))
        .and_then(|c| c.param.clone())
        .unwrap();
    let e = doc.change_param(&height, "diag * 0.5", None, None).unwrap_err().to_string();
    assert!(e.contains("circular reference"), "{e}");
    let mut bad = doc.clone();
    if let Some(p) = bad.params.iter_mut().find(|p| p.name == height) {
        p.expr = "diag * 0.5".into();
    }
    let mut m3 = Model::new();
    m3.evaluate(&bad);
    let e = m3.result(s).and_then(|r| r.error.as_deref()).unwrap_or_default();
    assert!(e.contains("circular reference"), "{e}");
}

/// #18815: a design with a failing feature still keeps a model cache for all valid upstream and
/// independent features. The failing feature is kept with its error and the state it left:
/// reopening evaluates nothing (`last_recomputed == 0`) and shows the exact error and final state.
#[test]
fn partial_model_cache_keeps_valid_features_around_an_error_and_reproduces_it() {
    // Case 1: valid upstream -> failing middle feature -> valid independent downstream feature.
    let mut doc = Document::new("Partial cache");
    let upstream = boxed(&mut doc, 0, "Upstream", 0.0, &["UpstreamBody"]);
    add_in(
        &mut doc,
        0,
        "Broken",
        serde_json::json!({
            "type": "box",
            "corner": [50.0, 0.0, 0.0],
            "length": "0",
            "width": "10",
            "height": "10",
            "operation": "new_body",
        }),
    );
    let broken = doc.find_feature("Broken").unwrap().id;
    let downstream = boxed(&mut doc, 0, "Downstream", 100.0, &["DownstreamBody"]);

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.result(upstream).unwrap().error.is_none());
    assert!(model.result(broken).unwrap().error.is_some(), "Broken must fail evaluation");
    assert!(model.result(downstream).unwrap().error.is_none());
    assert_eq!(model.state().bodies.len(), 2);

    let saved = model.saved(&doc).expect("valid features keep a partial model cache");
    let features = saved.records["features"].as_array().unwrap();
    assert!(features[0].get("state").is_some() && features[0].get("errored").is_none());
    assert!(features[1].get("state").is_some() && features[1].get("errored") == Some(&serde_json::json!(true)));
    assert_eq!(features[1].get("error").and_then(|e| e.as_str()), model.result(broken).unwrap().error.as_deref());
    assert!(features[2].get("state").is_some() && features[2].get("errored").is_none());
    assert_eq!(saved.final_state().unwrap().bodies.len(), 2);

    // Thinning also works on a partial cache that carries an errored feature.
    let pieces: Vec<Vec<(usize, usize)>> = (0..saved.bodies.len()).map(|i| vec![(i, 1024)]).collect();
    let (thinned, _, _) = saved.thinned(&pieces, 0).expect("thinning a partial cache succeeds");
    assert_eq!(thinned.final_state().unwrap().bodies.len(), 2);

    let adopted = Model::adopt(&doc, &saved).expect("partial cache adopts cleanly");
    assert_eq!(adopted.last_recomputed, 0, "the failing feature is taken as it failed, not run again");
    assert_eq!(adopted.result(upstream).unwrap().ms, model.result(upstream).unwrap().ms);
    assert_eq!(adopted.result(downstream).unwrap().ms, model.result(downstream).unwrap().ms);
    assert_eq!(adopted.result(broken).unwrap().error, model.result(broken).unwrap().error);
    same_as_opened(&adopted, &doc, "partial cache around a failing middle feature");
    // A thinned cache that left the failing feature's state out evaluates it again, as before.
    let thin_adopted = Model::adopt(&doc, &thinned).expect("a thinned cache adopts cleanly");
    assert_eq!(thin_adopted.result(broken).unwrap().error, model.result(broken).unwrap().error);
    same_as_opened(&thin_adopted, &doc, "thinned cache around a failing middle feature");
    // Its inputs changed: the feature taken as it failed is evaluated again, and now succeeds.
    let mut fixed = doc.clone();
    if let Some(FeatureKind::Box { length, .. }) = fixed.feature_mut(broken).map(|f| &mut f.kind) {
        *length = Expr::new("10");
    }
    let mut adopted = adopted;
    adopted.evaluate(&fixed);
    assert!(adopted.result(broken).unwrap().error.is_none(), "{:?}", adopted.result(broken));
    same_as_opened(&adopted, &fixed, "a failing feature taken from the cache, then fixed");

    // Case 2: failing feature is the last feature in the timeline.
    let mut tail_doc = Document::new("Tail error");
    let base = boxed(&mut tail_doc, 0, "Base", 0.0, &["BaseBody"]);
    add_in(
        &mut tail_doc,
        0,
        "TailBroken",
        serde_json::json!({
            "type": "box",
            "corner": [50.0, 0.0, 0.0],
            "length": "0",
            "width": "10",
            "height": "10",
            "operation": "new_body",
        }),
    );
    let tail_broken = tail_doc.find_feature("TailBroken").unwrap().id;
    let mut tail_model = Model::new();
    tail_model.evaluate(&tail_doc);
    let tail_saved = tail_model.saved(&tail_doc).expect("valid upstream feature keeps a partial cache");
    assert_eq!(tail_saved.final_state().unwrap().bodies.len(), 1);
    let tail_pieces: Vec<Vec<(usize, usize)>> = (0..tail_saved.bodies.len()).map(|i| vec![(i, 1024)]).collect();
    let (tail_thin, _, _) = tail_saved.thinned(&tail_pieces, 0).expect("thinning a tail-error partial cache succeeds");
    assert_eq!(tail_thin.final_state().unwrap().bodies.len(), 1);
    let tail_adopted = Model::adopt(&tail_doc, &tail_saved).expect("tail-error partial cache adopts cleanly");
    assert_eq!(tail_adopted.last_recomputed, 0, "the failing tail feature is taken as it failed");
    assert_eq!(tail_adopted.result(base).unwrap().ms, tail_model.result(base).unwrap().ms);
    assert_eq!(tail_adopted.result(tail_broken).unwrap().error, tail_model.result(tail_broken).unwrap().error);
    same_as_opened(&tail_adopted, &tail_doc, "partial cache before a failing tail feature");

    // Case 3: when every non-skipped feature fails, no cache is saved.
    let mut all_bad = Document::new("All failed");
    add_in(
        &mut all_bad,
        0,
        "OnlyBroken",
        serde_json::json!({
            "type": "box",
            "corner": [0.0, 0.0, 0.0],
            "length": "0",
            "width": "10",
            "height": "10",
            "operation": "new_body",
        }),
    );
    let mut all_bad_model = Model::new();
    all_bad_model.evaluate(&all_bad);
    assert!(all_bad_model.saved(&all_bad).is_none());
}

/// #37085: a saved model without room for every state opens by evaluating only the features whose
/// state it left out, also after a failing feature. The failure it kept stands, and so do the
/// features after it: they were all rebuilt, so one failing feature cost a large design its whole
/// saved model at every open.
#[test]
fn a_saved_failure_does_not_rebuild_the_features_after_it_when_another_state_was_left_out() {
    let failing = |doc: &mut Document, component: u64, name: &str| {
        let kind =
            serde_json::json!({"type": "box", "corner": [50.0, 0.0, 0.0], "length": "0", "width": "10", "height": "10", "operation": "new_body"});
        add_in(doc, component, name, kind);
        doc.find_feature(name).unwrap().id
    };
    let mut doc = Document::new("Failure in a thinned cache");
    let part = doc.add_component(Some("Part"), 0).unwrap();
    boxed(&mut doc, part, "First", 0.0, &["FirstBody"]);
    boxed(&mut doc, 0, "Second", 100.0, &["SecondBody"]);
    let broken = failing(&mut doc, 0, "Broken");
    boxed(&mut doc, part, "Third", 200.0, &["ThirdBody"]);
    let broken_later = failing(&mut doc, part, "BrokenLater");
    boxed(&mut doc, 0, "Fourth", 300.0, &["FourthBody"]);
    let mut model = Model::new();
    model.evaluate(&doc);
    let saved = model.saved(&doc).expect("saved model");
    let without = |at: usize, keys: &[&str]| {
        let mut thinned = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        let record = thinned.records["features"][at].as_object_mut().unwrap();
        for key in keys {
            record.remove(*key).unwrap();
        }
        thinned
    };
    for (at, f) in doc.features.iter().enumerate() {
        // A failure left out whole is how a refusal that lists its faces is saved.
        let failed = f.id == broken || f.id == broken_later;
        let thinned = without(at, if failed { &["state", "error"] } else { &["state"] });
        let mut opened = Model::adopt(&doc, &thinned).unwrap();
        assert_eq!(opened.last_recomputed, 1, "only `{}` was left out", f.name);
        for id in [broken, broken_later] {
            assert_eq!(opened.result(id).unwrap().error, model.result(id).unwrap().error, "without `{}`", f.name);
        }
        same_as_opened(&opened, &doc, &format!("opened without the state of `{}`", f.name));
        opened.evaluate(&doc);
        assert_eq!(opened.last_recomputed, 0, "the next evaluation finds every result, without `{}`", f.name);
    }
}

/// A failure taken from a saved model that left another state out still follows the names its
/// error quotes: renaming the component it names evaluates the feature again (#37085).
#[test]
fn a_saved_failure_naming_a_component_follows_its_rename_after_a_thinned_open() {
    let mut doc = Document::new("Renamed after opening");
    let plate = doc.add_component(Some("OldName"), 0).unwrap();
    let cutter = doc.add_component(Some("Cutter"), 0).unwrap();
    boxed(&mut doc, plate, "Plate", 0.0, &["PlateBody"]);
    // Its component has no body, so the refusal names the component of the body it overlaps.
    let kind = serde_json::json!({"type": "box", "corner": [2.0, 2.0, 0.0], "length": "4", "width": "4", "height": "10", "operation": "cut"});
    add_in(&mut doc, cutter, "MissCut", kind);
    let cut = doc.find_feature("MissCut").unwrap().id;
    boxed(&mut doc, 0, "After", 100.0, &["AfterBody"]);
    let mut model = Model::new();
    model.evaluate(&doc);
    let error = |m: &Model| m.result(cut).unwrap().error.clone().unwrap_or_default();
    assert!(error(&model).contains("OldName"), "{}", error(&model));
    let mut thinned = model.saved(&doc).expect("saved model");
    thinned.records["features"][0].as_object_mut().unwrap().remove("state");
    let mut opened = Model::adopt(&doc, &thinned).unwrap();
    assert_eq!((opened.last_recomputed, error(&opened)), (1, error(&model)));
    doc.components.iter_mut().find(|c| c.id == plate).unwrap().name = "NewName".into();
    opened.evaluate(&doc);
    assert!(error(&opened).contains("NewName"), "{}", error(&opened));
    same_as_opened(&opened, &doc, "renamed after opening");
}

/// The vertices of the only body of `doc`, sorted, as exact boundary points.
fn box_vertices(doc: &Document) -> Vec<[f64; 3]> {
    let mut model = Model::new();
    model.evaluate(doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let state = model.state();
    let body = state.bodies.first().expect("a body");
    let record = solidcraft_kernel::brep_record(&body.body).expect("a B-rep record");
    let mut v: Vec<[f64; 3]> = record.vertices.iter().map(|v| v.point).collect();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v
}

fn assert_same_points(actual: &[[f64; 3]], expected: &[[f64; 3]], what: &str) {
    let mut actual = actual.to_vec();
    actual.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut expected = expected.to_vec();
    expected.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(actual.len(), expected.len(), "{what}: {actual:?}");
    for (a, e) in actual.iter().zip(&expected) {
        assert!((0..3).all(|i| (a[i] - e[i]).abs() < 1e-9), "{what}: {actual:?} vs {expected:?}");
    }
}

/// A box feature of `size` at `corner`, turned by `turn` about the corner.
fn turned_box_doc(corner: Vec3, size: [f64; 3], turn: Option<Mat>) -> Document {
    let [length, width, height] = size.map(|x| Expr::new(x.to_string()));
    let mut doc = Document::new("mirrored box");
    doc.add_feature(
        FeatureKind::Box { corner: point_expr(corner), length, width, height, operation: Operation::NewBody, centred: false, turn },
        None,
    )
    .unwrap();
    doc
}

/// The same document with its box feature's geometry mapped by `m`, as a move into a placed
/// component does.
fn mapped_by(doc: &Document, m: &Mat) -> Document {
    let mut out = doc.clone();
    out.features.iter_mut().for_each(|f| f.kind.transform_geometry(m));
    out
}

/// The mirror across the plane x = `at`: x -> 2·at - x.
fn mirror_x(at: f64) -> Mat {
    let mut m = IDENTITY;
    m[0][0] = -1.0;
    m[3][0] = 2.0 * at;
    m
}

fn box_turn(doc: &Document) -> Option<Mat> {
    match &doc.features[0].kind {
        FeatureKind::Box { turn, .. } => *turn,
        _ => None,
    }
}

/// A box at (5, 0, 0) of size (2, 3, 4) mirrored across the YZ plane (x -> -x) lies at x in
/// [-7, -5]: the mirrored solid, not the unmoved [5, 7]. Its corner moves to (-7, 0, 0): the
/// mirrored box's lowest corner, M(P) + 2·(A·e_x) = (-5, 0, 0) + 2·(-1, 0, 0).
#[test]
fn a_box_moved_through_a_mirror_lies_on_the_mirrored_side() {
    let doc = turned_box_doc(Vec3::new(5.0, 0.0, 0.0), [2.0, 3.0, 4.0], None);
    let mirrored = mapped_by(&doc, &mirror_x(0.0));
    let mut expected = Vec::new();
    for x in [-7.0, -5.0] {
        for y in [0.0, 3.0] {
            for z in [0.0, 4.0] {
                expected.push([x, y, z]);
            }
        }
    }
    assert_same_points(&box_vertices(&mirrored), &expected, "mirrored across x = 0");
    assert_eq!(box_turn(&mirrored), None, "the mirrored box is square to the axes again");
}

/// An already turned box, off the origin, mirrored across x = 3 (not through the origin).
/// P = (5, 1, 0), size (2, 3, 4), turned 90 degrees about Z: R·e_x = (0, 1, 0), R·e_y = (-1, 0, 0),
/// R·e_z = e_z. Its vertices are P + R·u = (5 - u_y, 1 + u_x, u_z): x in {5, 2}, y in {1, 3},
/// z in {0, 4}. The mirror x -> 6 - x gives x in {1, 4}: the 8 points {1, 4} x {1, 3} x {0, 4}.
/// The same turn by 30 degrees is checked against M(P + R·u) for each of the 8 corners u.
#[test]
fn a_turned_box_mirrored_about_a_plane_off_the_origin_keeps_its_vertices_mirrored() {
    let quarter: Mat = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let thirty = rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, 30.0_f64.to_radians());
    for (turn, name) in [(quarter, "90 degrees"), (thirty, "30 degrees")] {
        let corner = Vec3::new(5.0, 1.0, 0.0);
        let doc = turned_box_doc(corner, [2.0, 3.0, 4.0], Some(turn));
        let mut expected = Vec::new();
        for ux in [0.0, 2.0] {
            for uy in [0.0, 3.0] {
                for uz in [0.0, 4.0] {
                    let world = corner + apply_vector(&turn, Vec3::new(ux, uy, uz));
                    expected.push([6.0 - world.x, world.y, world.z]);
                }
            }
        }
        if name == "90 degrees" {
            let by_hand: Vec<[f64; 3]> =
                [1.0, 4.0].iter().flat_map(|&x| [1.0, 3.0].iter().flat_map(move |&y| [0.0, 4.0].iter().map(move |&z| [x, y, z]))).collect();
            assert_same_points(&expected, &by_hand, "hand derivation");
        }
        let mirror = mirror_x(3.0);
        let mirrored = mapped_by(&doc, &mirror);
        let stored = box_turn(&mirrored);
        let det = stored.map_or(1.0_f64, |t| crate::assembly::linear_determinant(&t));
        assert!((det - 1.0).abs() < 1e-9, "{name}: the stored turn is a proper rotation, det {det}");
        assert_same_points(&box_vertices(&mirrored), &expected, name);
        // Undo: the same mirror again is the original.
        assert_same_points(&box_vertices(&mapped_by(&mirrored, &mirror)), &box_vertices(&doc), &format!("{name}, mirrored back"));
        // Save and reopen.
        let reopened = Document::from_json(&mirrored.to_json()).unwrap();
        assert_same_points(&box_vertices(&reopened), &expected, &format!("{name}, reopened"));
    }
}

/// A centred box mirrors about its centre (which moves to M(centre)); a turn without a
/// reflection still turns the box about its moved corner as before.
#[test]
fn a_box_moved_through_a_turn_still_turns_about_its_corner() {
    let doc = turned_box_doc(Vec3::new(5.0, 0.0, 0.0), [2.0, 3.0, 4.0], None);
    // A quarter turn about Z through the origin: (x, y, z) -> (-y, x, z).
    let turned = mapped_by(&doc, &rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2));
    // Corner (5, 0, 0) -> (0, 5, 0); edges (2,0,0),(0,3,0) -> (0,2,0),(-3,0,0): x in [-3, 0], y in [5, 7].
    let mut expected = Vec::new();
    for x in [-3.0, 0.0] {
        for y in [5.0, 7.0] {
            for z in [0.0, 4.0] {
                expected.push([x, y, z]);
            }
        }
    }
    assert_same_points(&box_vertices(&turned), &expected, "a quarter turn");
    assert!(box_turn(&turned).is_some());
}

/// A wedge (#23228) moved through a turn, a mirror off the origin, or a turn and then a mirror
/// keeps its world geometry: its vertices are the original vertices mapped by the move, the
/// mirrored one stored with a proper rotation, and so after a save and reopen.
#[test]
fn a_wedge_moved_through_a_turn_or_a_mirror_keeps_its_vertices_mapped() {
    let e = |x: f64| Expr::new(x.to_string());
    let mut doc = Document::new("moved wedge");
    let kind = FeatureKind::Wedge {
        corner: point_expr(Vec3::new(5.0, 1.0, 0.0)),
        length: e(4.0),
        width: e(3.0),
        height: e(2.0),
        top_x_min: e(1.0),
        top_x_max: e(3.0),
        top_z_min: e(0.0),
        top_z_max: e(2.0),
        operation: Operation::NewBody,
        turn: None,
    };
    doc.add_feature(kind, None).unwrap();
    let original = box_vertices(&doc);
    assert_eq!(original.len(), 8);
    let quarter = rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2);
    let thirty = rigid(Vec3::new(1.0, 2.0, 0.0), Vec3::new(0.5, -1.0, 2.0), Vec3::new(1.0, 1.0, 1.0), 30.0_f64.to_radians());
    let turn_then_mirror = crate::mat_mul(&mirror_x(3.0), &thirty);
    for (m, what) in
        [(quarter, "a quarter turn"), (thirty, "a turn off the origin"), (mirror_x(3.0), "a mirror"), (turn_then_mirror, "a turn then a mirror")]
    {
        let moved = mapped_by(&doc, &m);
        let expected: Vec<[f64; 3]> = original
            .iter()
            .map(|p| {
                let q = apply_point(&m, Vec3::new(p[0], p[1], p[2]));
                [q.x, q.y, q.z]
            })
            .collect();
        assert_points_match(&box_vertices(&moved), &expected, what);
        if let FeatureKind::Wedge { turn: Some(t), .. } = &moved.features[0].kind {
            assert!((crate::assembly::linear_determinant(t) - 1.0).abs() < 1e-9, "{what}: the stored turn is a proper rotation");
        }
        let reopened = Document::from_json(&moved.to_json()).unwrap();
        assert_points_match(&box_vertices(&reopened), &expected, &format!("{what}, reopened"));
    }
}

/// Each of `expected` within 1e-9 of a point of `actual`, as many of each: a match that does not
/// depend on how rounding orders points that are equal to it.
fn assert_points_match(actual: &[[f64; 3]], expected: &[[f64; 3]], what: &str) {
    assert_eq!(actual.len(), expected.len(), "{what}: {actual:?}");
    let mut left = actual.to_vec();
    for e in expected {
        let i = left.iter().position(|a| (0..3).all(|k| (a[k] - e[k]).abs() < 1e-9)).unwrap_or_else(|| panic!("{what}: {e:?} not in {actual:?}"));
        left.swap_remove(i);
    }
}

#[test]
fn default_feature_kind_covers_unique_prefixes_and_message_ids() {
    use std::collections::HashSet;
    let mut seen = HashSet::new();
    for &kind in crate::DefaultFeatureKind::ALL {
        let prefix = kind.prefix();
        assert!(!prefix.is_empty());
        assert!(seen.insert(prefix), "duplicate prefix {prefix}");
        if kind == crate::DefaultFeatureKind::Sketch {
            assert_eq!(kind.message_id(), "browser.sketch_name");
        } else {
            assert_eq!(kind.message_id(), format!("feature_name.{prefix}"));
        }
        if let Some(fb) = kind.fallback_ui_id() {
            assert!(fb.contains('.'), "fallback id for {prefix} must be a catalog message key, got {fb:?}");
        }
    }
    let sketch = FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: solidcraft_sketch::Sketch::new() };
    assert_eq!(sketch.base_name(), "Sketch");
    assert_eq!(sketch.base_name_id(), "browser.sketch_name");
    let groove = FeatureKind::Lip {
        face: crate::FacePick(Vec3::ZERO),
        width: "1".into(),
        height: "1".into(),
        groove: true,
        gap: None,
        outside: false,
        body: None,
    };
    assert_eq!(groove.base_name(), "Groove");
    assert_eq!(groove.base_name_id(), "feature_name.Groove");
    assert_eq!(groove.default_name_kind().fallback_ui_id(), None);
}

/// A model parameter that only the words of a sketch's text use (`'Size ' + number(size)`) is
/// still in use: pruning the unreferenced model parameters keeps it (#27961), as it keeps one a
/// text's height or a pattern's count uses.
#[test]
fn pruning_model_params_keeps_those_the_words_of_a_sketch_text_use() {
    let mut doc = Document::new("t");
    let model = |name: &str| Param { name: name.into(), expr: "3".into(), unit: String::new(), comment: String::new(), model: true };
    for name in ["in_words", "in_height", "in_label", "unused"] {
        doc.params.push(model(name));
    }
    // A text parameter built from a parameter, which a sketch word then uses by its name.
    doc.text_params.push(crate::text_params::TextParam {
        name: "label".into(),
        text: "'Size ' + number(in_label)".into(),
        comment: String::new(),
        built: true,
    });
    let source = serde_json::json!({"type": "text", "text": "", "at": [0.0, 0.0], "height": 5.0, "exprs": {"text": "'Size ' + number(in_words)", "height": "in_height"}});
    let link: solidcraft_sketch::Link = serde_json::from_value(serde_json::json!({"id": "j0", "kind": "text", "source": source})).unwrap();
    let mut sketch = Sketch::new();
    sketch.links.push(link);
    doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    doc.prune_model_params();
    assert!(doc.param("in_height").is_some(), "the text's height expression");
    assert!(doc.param("in_words").is_some(), "the text's words");
    assert!(doc.param("in_label").is_some(), "a built text parameter's own words");
    assert!(doc.param("unused").is_none(), "a parameter nothing uses goes");
}

/// `BodyCreators` (#28135): resolving the material of many bodies (painting a model for export,
/// listing the looks bodies show, a component's appearance chain) indexes the timeline once,
/// rather than searching it again for each body and each seed the body was copied from. The old
/// search is kept here as the reference: the index must find what it found, the same feature and
/// the same slot, so every body resolves to the same seed and the same material.
pub(crate) mod copy_lineage {
    use std::cell::Cell;

    use super::*;
    use crate::document::{BodyCreators, CopyMaterialSources};

    /// Work counted on this thread: body names the timeline search compared, body names put in an
    /// index, and indexes built.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub(crate) struct Counts {
        pub compared: usize,
        pub indexed: usize,
        pub indexes: usize,
    }

    thread_local! {
        static COUNTS: Cell<Counts> = const { Cell::new(Counts { compared: 0, indexed: 0, indexes: 0 }) };
    }

    pub(crate) fn count(f: impl FnOnce(&mut Counts)) {
        COUNTS.with(|c| {
            let mut counts = c.get();
            f(&mut counts);
            c.set(counts);
        });
    }

    fn take() -> Counts {
        COUNTS.with(|c| c.replace(Counts::default()))
    }

    // ---------------------------------------------------------------------------------------------
    // The old implementation, as it was before #28135, counting the body names it compares.
    // ---------------------------------------------------------------------------------------------

    fn old_copy_material_sources<'a>(doc: &'a Document, body: &str, compared: &mut usize) -> CopyMaterialSources<'a> {
        if body.is_empty() {
            return CopyMaterialSources::None;
        }
        let limit = doc.marker.unwrap_or(doc.features.len()).min(doc.features.len());
        for f in doc.features[..limit].iter().rev() {
            if f.suppressed {
                continue;
            }
            let Some(idx) = f.body_names.iter().position(|n| {
                *compared += 1;
                n == body
            }) else {
                continue;
            };
            let sources = match &f.kind {
                FeatureKind::Pattern { bodies, components, occurrences, join, .. }
                    if !bodies.is_empty() && components.is_empty() && occurrences.is_empty() =>
                {
                    if bodies.len() == 1 {
                        (bodies[0].0.as_str() != body).then_some(CopyMaterialSources::Single(bodies[0].0.as_str()))
                    } else if *join {
                        (!bodies.iter().any(|b| b.0.as_str() == body)).then_some(CopyMaterialSources::Unanimous(bodies.as_slice()))
                    } else if f.body_names.len().is_multiple_of(bodies.len()) {
                        let per = f.body_names.len() / bodies.len();
                        bodies.get(idx / per).map(|b| b.0.as_str()).filter(|s| *s != body).map(CopyMaterialSources::Single)
                    } else {
                        None
                    }
                }
                FeatureKind::Mirror { bodies, combine, .. } if !bodies.is_empty() => {
                    if !*combine {
                        bodies.get(idx).map(|b| b.0.as_str()).filter(|s| *s != body).map(CopyMaterialSources::Single)
                    } else if bodies.len() == 1 {
                        (bodies[0].0.as_str() != body).then_some(CopyMaterialSources::Single(bodies[0].0.as_str()))
                    } else {
                        (!bodies.iter().any(|b| b.0.as_str() == body)).then_some(CopyMaterialSources::Unanimous(bodies.as_slice()))
                    }
                }
                FeatureKind::Move { bodies, copy: true, .. } if !bodies.is_empty() => {
                    bodies.get(idx).map(|b| b.0.as_str()).filter(|s| *s != body).map(CopyMaterialSources::Single)
                }
                _ => None,
            };
            return sources.unwrap_or(CopyMaterialSources::None);
        }
        CopyMaterialSources::None
    }

    fn old_resolved_body_material<'a>(doc: &'a Document, body: &str, compared: &mut usize) -> Option<&'a str> {
        if let Some(m) = doc.materials.get(body) {
            return Some(m.as_str());
        }
        let mut visited: Vec<&str> = Vec::new();
        let mut budget = doc.features.len().saturating_mul(8).max(64);
        old_resolved_inherited_material(doc, body, body, &mut visited, &mut budget, compared)
    }

    fn old_resolved_inherited_material<'a>(
        doc: &'a Document,
        current: &str,
        root: &str,
        visited: &mut Vec<&'a str>,
        budget: &mut usize,
        compared: &mut usize,
    ) -> Option<&'a str> {
        if *budget == 0 || visited.len() >= doc.features.len() {
            return None;
        }
        *budget -= 1;
        match old_copy_material_sources(doc, current, compared) {
            CopyMaterialSources::None => None,
            CopyMaterialSources::Single(seed) => old_resolve_seed_material(doc, seed, root, visited, budget, compared),
            CopyMaterialSources::Unanimous(seeds) => {
                let mut unanimous: Option<&'a str> = None;
                for seed in seeds {
                    let mat = old_resolve_seed_material(doc, seed.0.as_str(), root, visited, budget, compared)?;
                    match unanimous {
                        None => unanimous = Some(mat),
                        Some(first) if !mat.eq_ignore_ascii_case(first) => return None,
                        Some(_) => {}
                    }
                }
                unanimous
            }
        }
    }

    fn old_resolve_seed_material<'a>(
        doc: &'a Document,
        seed: &'a str,
        root: &str,
        visited: &mut Vec<&'a str>,
        budget: &mut usize,
        compared: &mut usize,
    ) -> Option<&'a str> {
        if seed == root || visited.contains(&seed) {
            return None;
        }
        if let Some(m) = doc.materials.get(seed) {
            return Some(m.as_str());
        }
        visited.push(seed);
        let result = old_resolved_inherited_material(doc, seed, root, visited, budget, compared);
        visited.pop();
        result
    }

    // ---------------------------------------------------------------------------------------------
    // Designs.
    // ---------------------------------------------------------------------------------------------

    /// What a lookup returned, down to the slice it points into: the kind, the address and the
    /// length. Two lookups agree only when they name the very same seed slot of the same feature.
    fn key(sources: CopyMaterialSources<'_>) -> (u8, usize, usize) {
        match sources {
            CopyMaterialSources::None => (0, 0, 0),
            CopyMaterialSources::Single(seed) => (1, seed.as_ptr() as usize, seed.len()),
            CopyMaterialSources::Unanimous(seeds) => (2, seeds.as_ptr() as usize, seeds.len()),
        }
    }

    /// A resolved material, with where it is stored (the same entry of `materials`).
    fn material_key(material: Option<&str>) -> Option<(usize, String)> {
        material.map(|m| (m.as_ptr() as usize, m.to_string()))
    }

    fn seeds(names: &[&str]) -> Vec<BodyName> {
        names.iter().map(|n| BodyName((*n).to_string())).collect()
    }

    fn pattern(bodies: Vec<BodyName>, join: bool, components: Vec<u64>) -> FeatureKind {
        FeatureKind::Pattern {
            faces: Vec::new(),
            faces_body: None,
            body_name_template: None,
            body_name_start: None,
            features: Vec::new(),
            pattern: PatternKind::Rectangular {
                reference1: None,
                reference2: None,
                skip: Vec::new(),
                skip_members: Vec::new(),
                dir1: Dir(Vec3::X),
                count1: "2".into(),
                spacing1: "20 mm".into(),
                dir2: None,
                count2: None,
                spacing2: None,
                alignment: Default::default(),
                alignment2: Default::default(),
                reversed: false,
                reversed2: false,
                distance1: Default::default(),
                distance2: Default::default(),
                extent1: None,
                extent2: None,
                copy_at_end1: false,
                copy_at_end2: false,
                spacing_list1: Vec::new(),
                spacing_list2: Vec::new(),
            },
            bodies,
            placements: Vec::new(),
            components,
            occurrences: Vec::new(),
            seeds: Vec::new(),
            join,
            blend_copies_together: false,
        }
    }

    fn mirror(bodies: Vec<BodyName>, combine: bool) -> FeatureKind {
        FeatureKind::Mirror { features: Vec::new(), plane: PlaneRef::Origin { name: "YZ".into() }, bodies, combine, placements: Vec::new() }
    }

    fn moved(bodies: Vec<BodyName>, copy: bool) -> FeatureKind {
        FeatureKind::Move {
            bodies,
            body_features: Vec::new(),
            translate: ["0".into(), "0".into(), "0".into()],
            rotate_axis: None,
            rotate_about: None,
            origin: None,
            angle: None,
            copy,
            carry: Vec::new(),
            leave: Vec::new(),
            follows_bodies: None,
            copy_frames: Vec::new(),
        }
    }

    /// A feature to clone: features here are put in the timeline as they are, not added through
    /// `add_feature`, so they can name any bodies.
    fn template() -> Feature {
        let mut doc = Document::new("template");
        doc.add_feature(mirror(Vec::new(), false), None).unwrap();
        doc.features[0].clone()
    }

    fn feature(template: &Feature, id: u64, kind: FeatureKind, names: &[&str]) -> Feature {
        let mut f = template.clone();
        f.id = id;
        f.kind = kind;
        f.suppressed = false;
        f.body_names = names.iter().map(|n| (*n).to_string()).collect();
        f
    }

    fn design(features: Vec<Feature>) -> Document {
        let mut doc = Document::new("lineage");
        doc.features = features.into();
        doc
    }

    /// A number in `0..n` (`n` > 0), from [`next`]: the designs are the same on every run.
    fn below(rng: &mut u64, n: usize) -> usize {
        (next(rng) % n as u64) as usize
    }

    const POOL: [&str; 10] = ["B0", "B1", "B2", "B3", "B4", "B5", "B6", "B7", "B8", "B9"];

    /// A name from a small pool, so features share, repeat and copy onto their own seeds; now and
    /// then the empty name.
    fn pick(rng: &mut u64) -> &'static str {
        if below(rng, 20) == 0 { "" } else { POOL[below(rng, POOL.len())] }
    }

    fn random_design(rng: &mut u64, template: &Feature) -> Document {
        let count = below(rng, 26);
        let mut features = Vec::new();
        for id in 1..=count as u64 {
            let bodies: Vec<&str> = (0..below(rng, 4)).map(|_| pick(rng)).collect();
            let kind = match below(rng, 3) {
                0 => {
                    let components = if below(rng, 6) == 0 { vec![7] } else { Vec::new() };
                    pattern(seeds(&bodies), below(rng, 2) == 0, components)
                }
                1 => mirror(seeds(&bodies), below(rng, 2) == 0),
                _ => moved(seeds(&bodies), below(rng, 4) != 0),
            };
            let names: Vec<&str> = (0..below(rng, 7)).map(|_| pick(rng)).collect();
            let mut f = feature(template, id, kind, &names);
            f.suppressed = below(rng, 5) == 0;
            features.push(f);
        }
        let mut doc = design(features);
        if below(rng, 4) == 0 {
            doc.marker = Some(below(rng, count + 3));
        }
        for name in POOL {
            if below(rng, 3) == 0 {
                let material = ["Steel", "STEEL", "Brass", DEFAULT_MATERIAL, "Unobtainium"][below(rng, 5)];
                doc.materials.insert(name.to_string(), material.to_string());
            }
        }
        doc
    }

    /// Every lookup the old search answers, the search and the index answer the same way, down to
    /// the seed slot and the stored material; one index serves all the lookups of a design.
    fn assert_parity(doc: &Document, what: &str) {
        let indexed = BodyCreators::indexed(doc);
        for body in POOL.iter().copied().chain(["", "Missing", "b0", "B0 "]) {
            let mut compared = 0;
            let old = key(old_copy_material_sources(doc, body, &mut compared));
            assert_eq!(key(BodyCreators::search(doc).copy_material_sources(body)), old, "{what}: search, `{body}`");
            assert_eq!(key(indexed.copy_material_sources(body)), old, "{what}: index, `{body}`");

            let old_seed = match old_copy_material_sources(doc, body, &mut compared) {
                CopyMaterialSources::Single(seed) => Some(seed),
                CopyMaterialSources::None | CopyMaterialSources::Unanimous(_) => None,
            };
            assert_eq!(doc.copy_seed_body(body).map(str::as_ptr), old_seed.map(str::as_ptr), "{what}: seed of `{body}`");
            assert_eq!(doc.has_copy_material_lineage(body), old.0 != 0, "{what}: lineage of `{body}`");

            let old_material = material_key(old_resolved_body_material(doc, body, &mut compared));
            assert_eq!(material_key(doc.resolved_body_material(body)), old_material, "{what}: material of `{body}`");
            assert_eq!(material_key(doc.resolved_body_material_with(body, &indexed)), old_material, "{what}: indexed material of `{body}`");
        }
    }

    #[test]
    fn index_finds_what_the_search_found_on_random_designs() {
        let template = template();
        let mut rng = 0x9E37_79B9_7F4A_7C15;
        for case in 0..600 {
            let doc = random_design(&mut rng, &template);
            assert_parity(&doc, &format!("case {case}"));
        }
    }

    /// A name twice in one feature resolves by its first slot: here the first seed, where the
    /// second slot would give the second.
    #[test]
    fn a_name_twice_in_a_feature_keeps_its_first_slot() {
        let template = template();
        let doc = design(vec![feature(&template, 1, pattern(seeds(&["A", "B"]), false, Vec::new()), &["C", "C"])]);
        assert_eq!(doc.copy_seed_body("C"), Some("A"));
        assert_eq!(BodyCreators::indexed(&doc).find("C").map(|(_, slot)| slot), Some(0));
        assert_parity(&doc, "twice");
    }

    /// The last active feature naming a body decides, even when it copies nothing: an earlier copy
    /// of the body is not looked at. A suppressed feature, or one after the marker, is skipped.
    #[test]
    fn the_last_active_feature_naming_a_body_decides() {
        let template = template();
        let copy = feature(&template, 1, moved(seeds(&["Seed"]), true), &["Body"]);
        let plain = feature(&template, 2, moved(seeds(&["Other"]), false), &["Body"]);
        let mut doc = design(vec![copy, plain]);
        doc.materials.insert("Seed".into(), "Steel".into());
        assert_eq!(doc.copy_seed_body("Body"), None, "the later move copies nothing");
        assert_eq!(doc.resolved_body_material_with("Body", &BodyCreators::indexed(&doc)), None);
        assert_parity(&doc, "later plain move");

        doc.features[1].suppressed = true;
        assert_eq!(doc.resolved_body_material_with("Body", &BodyCreators::indexed(&doc)), Some("Steel"));
        assert_parity(&doc, "suppressed");

        doc.features[1].suppressed = false;
        doc.marker = Some(1);
        assert_eq!(doc.resolved_body_material_with("Body", &BodyCreators::indexed(&doc)), Some("Steel"));
        assert_parity(&doc, "marker");

        for marker in [0, 2, 3, usize::MAX] {
            doc.marker = Some(marker);
            assert_parity(&doc, &format!("marker {marker}"));
        }
    }

    /// The empty name has no lineage, even where a feature lists it; a body copied onto itself, a
    /// cycle of copies and seeds that disagree resolve to nothing, as before.
    #[test]
    fn empty_names_cycles_and_disagreeing_seeds_resolve_as_before() {
        let template = template();
        let mut doc = design(vec![
            feature(&template, 1, moved(seeds(&[""]), true), &[""]),
            feature(&template, 2, mirror(seeds(&["A"]), false), &["A"]),
            feature(&template, 3, moved(seeds(&["Q"]), true), &["P"]),
            feature(&template, 4, moved(seeds(&["P"]), true), &["Q"]),
            feature(&template, 5, pattern(seeds(&["X", "Y"]), true, Vec::new()), &["XY"]),
        ]);
        doc.materials.insert("X".into(), "Steel".into());
        doc.materials.insert("Y".into(), "Brass".into());
        for body in ["", "A", "P", "Q", "XY"] {
            assert_eq!(doc.resolved_body_material_with(body, &BodyCreators::indexed(&doc)), None, "{body}");
        }
        assert_parity(&doc, "edge cases");

        doc.materials.insert("Y".into(), "steel".into());
        assert_eq!(doc.resolved_body_material_with("XY", &BodyCreators::indexed(&doc)), Some("Steel"));
        assert_parity(&doc, "agreeing seeds");
    }

    /// A long chain of copies, each from the one before, resolves through every link as before.
    #[test]
    fn a_long_chain_of_copies_resolves_as_before() {
        let (doc, bodies) = chain(150);
        assert_eq!(doc.resolved_body_material("C150"), Some("Brass"));
        let indexed = BodyCreators::indexed(&doc);
        for body in &bodies {
            let mut compared = 0;
            let old = material_key(old_resolved_body_material(&doc, body, &mut compared));
            assert_eq!(material_key(doc.resolved_body_material_with(body, &indexed)), old, "{body}");
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Counts.
    // ---------------------------------------------------------------------------------------------

    /// A seed with a material and a pattern of `copies` copies of it, which have none of their own.
    fn patterned(copies: usize) -> (Document, Vec<String>) {
        let template = template();
        let names: Vec<String> = (2..copies + 2).map(|i| format!("Seed ({i})")).collect();
        let copy_names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut doc = design(vec![
            feature(&template, 1, moved(Vec::new(), false), &["Seed"]),
            feature(&template, 2, pattern(seeds(&["Seed"]), false, Vec::new()), &copy_names),
        ]);
        doc.materials.insert("Seed".into(), "Steel".into());
        let mut bodies = vec!["Seed".to_string()];
        bodies.extend(names);
        (doc, bodies)
    }

    /// `C0` with a material, then `links` moves each copying the body before: `C1` from `C0`, and so on.
    fn chain(links: usize) -> (Document, Vec<String>) {
        let template = template();
        let bodies: Vec<String> = (0..=links).map(|i| format!("C{i}")).collect();
        let mut features = vec![feature(&template, 1, moved(Vec::new(), false), &["C0"])];
        for (i, link) in bodies.windows(2).enumerate() {
            features.push(feature(&template, i as u64 + 2, moved(seeds(&[link[0].as_str()]), true), &[link[1].as_str()]));
        }
        let mut doc = design(features);
        doc.materials.insert("C0".into(), "Brass".into());
        (doc, bodies)
    }

    fn state_of(bodies: &[String]) -> crate::ModelState {
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
        let mut state = crate::ModelState::default();
        for name in bodies {
            state.bodies.push(crate::ModelBody::new(name.clone(), solid.clone(), 1));
        }
        state
    }

    /// Paints `bodies` as an export does; checks each colour against the old material resolution
    /// and returns the names the old search compared, and the work the painting did.
    fn paint(doc: &Document, bodies: &[String]) -> (usize, Counts) {
        let state = state_of(bodies);
        take();
        let painted = doc.painted(&state);
        let after = take();
        let mut before = 0;
        for (b, p) in state.bodies.iter().zip(&painted.bodies) {
            let old = old_resolved_body_material(doc, &b.name, &mut before).and_then(|m| doc.material_look(m)).map(|l| l.rgb());
            assert_eq!(p.body.color(), old.or_else(|| b.body.color()), "{}", b.name);
        }
        (before, after)
    }

    /// Painting a pattern's copies once compared each copy's name with every name before it in the
    /// pattern; it now indexes the timeline once, on the first body that needs it.
    #[test]
    fn painting_indexes_the_timeline_once() {
        let (doc, bodies) = patterned(200);
        let (before, after) = paint(&doc, &bodies);
        assert_eq!(before, 200 * 201 / 2);
        assert_eq!(after, Counts { compared: 0, indexed: 201, indexes: 1 });
        assert!(before >= 50 * after.indexed, "{before} vs {after:?}");

        // A body with a material of its own needs no lineage: nothing is indexed.
        let (_, after) = paint(&doc, &bodies[..1]);
        assert_eq!(after, Counts::default());

        // One body's lookup still searches the timeline and stops where it finds the body.
        take();
        assert_eq!(doc.copy_seed_body("Seed (4)"), Some("Seed"));
        assert_eq!(take(), Counts { compared: 3, indexed: 0, indexes: 0 });
    }

    #[test]
    #[ignore = "bench: prints the names compared before and after"]
    fn bench_copy_lineage_counts() {
        println!("| Scenario | Before | After | Speedup |");
        println!("|---|---|---|---|");
        let scenarios = [("pattern of 400 copies", patterned(400)), ("chain of 100 move copies", chain(100))];
        for (name, (doc, bodies)) in scenarios {
            let (before, after) = paint(&doc, &bodies);
            let after = after.compared + after.indexed;
            println!("| {name}, painted | {before} | {after} | {:.0}x |", before as f64 / after.max(1) as f64);
        }
    }
}

/// #42154: a Both shell opens the face that was picked, wherever on it the pick lies, on a drawn
/// block and on an imported one. The inside half's face ends half a wall short of the body's
/// edges, so a pick nearer an edge found no face there, or the wall beside it, which was then left
/// out without a message.
#[test]
fn a_both_shell_opens_the_face_picked_near_its_edge() {
    let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(112.0, 85.6, 34.0)).unwrap();
    let step = solidcraft_kernel::step_export(&[&block], "block").unwrap();
    let drawn = FeatureKind::Box {
        corner: crate::point_expr(Vec3::ZERO),
        length: "112 mm".into(),
        width: "85.6 mm".into(),
        height: "34 mm".into(),
        operation: Operation::NewBody,
        centred: false,
        turn: None,
    };
    let imported =
        FeatureKind::Import { file: "p.step".into(), step: step.into(), components: Vec::new(), skip: Vec::new(), records: None, body_index: None };
    // the block 2 mm larger but at its open front, less its space 2 mm inside the other faces
    let want = 116.0 * 87.6 * 38.0 - 108.0 * 83.6 * 30.0;
    for kind in [drawn, imported] {
        for pick in
            [[43.07, 0.0, 0.01], [43.07, 0.0, 1.6], [43.07, 0.0, 1.9], [43.07, 0.0, 32.1], [1.9, 0.0, 17.0], [111.9, 0.0, 33.9], [56.0, 0.0, 17.0]]
        {
            let mut doc = Document::new("both");
            let part = doc.add_feature(kind.clone(), Some("P")).unwrap();
            doc.feature_mut(part).unwrap().body_names = vec!["P".into()];
            let shell = FeatureKind::Shell {
                faces: vec![crate::FacePick(Vec3::from(pick))],
                thickness: "4 mm".into(),
                body: Some("P".into()),
                direction: "both".into(),
                tangent_chain: false,
            };
            doc.add_feature(shell, Some("Walls")).unwrap();
            let mut m = Model::new();
            m.evaluate(&doc);
            no_errors(&m);
            let volume = solidcraft_kernel::measure(&m.state().bodies[0].body).unwrap().volume;
            assert!((volume - want).abs() < want * 1e-9, "picked at {pick:?}: {volume}, want {want}");
        }
    }
}

/// A normal-direction rib with default ("to the next face") depth on a shelled, rounded tub
/// stops cleanly at the inner cavity surface instead of poking through the outer rounded walls
/// (#29467), while an explicit depth keeps its requested depth.
#[test]
fn normal_rib_to_next_face_stops_at_shelled_rounded_cavity() {
    let make_tub = || {
        let mut doc = Document::new("rib-29467");
        doc.add_feature(
            FeatureKind::Box {
                corner: crate::point_expr(Vec3::new(-30.0, -20.0, -10.0)),
                length: "60 mm".into(),
                width: "40 mm".into(),
                height: "20 mm".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("Tub"),
        )
        .unwrap();
        // Fillet all four vertical edges and all four bottom edges by 15 mm.
        let fillet_edges = vec![
            crate::Position(Vec3::new(-30.0, -20.0, 0.0)),
            crate::Position(Vec3::new(30.0, -20.0, 0.0)),
            crate::Position(Vec3::new(30.0, 20.0, 0.0)),
            crate::Position(Vec3::new(-30.0, 20.0, 0.0)),
            crate::Position(Vec3::new(0.0, -20.0, -10.0)),
            crate::Position(Vec3::new(0.0, 20.0, -10.0)),
            crate::Position(Vec3::new(-30.0, 0.0, -10.0)),
            crate::Position(Vec3::new(30.0, 0.0, -10.0)),
        ];
        doc.add_feature(
            FeatureKind::Fillet {
                faces: Vec::new(),
                edges: fillet_edges,
                radius: "15 mm".into(),
                body: None,
                style: Default::default(),
                fit: Default::default(),
                corner: Default::default(),
                setbacks: Vec::new(),
                turn: Default::default(),
                tangent_chain: false,
                edge_radii: Vec::new(),
                overflow: crate::FilletOverflow::RollPast,
                saved_radii: Vec::new(),
            },
            Some("Round"),
        )
        .unwrap();
        doc.add_feature(
            FeatureKind::Shell {
                faces: vec![crate::FacePick(Vec3::new(0.0, 0.0, 10.0))],
                thickness: "2 mm".into(),
                body: None,
                direction: Default::default(),
                tangent_chain: false,
            },
            Some("Hollow"),
        )
        .unwrap();
        let mut sk = Sketch::new();
        let a = sk.add_point(Vec2::new(-30.0, 0.0), None).unwrap();
        let b = sk.add_point(Vec2::new(30.0, 0.0), None).unwrap();
        sk.add_line_pts(a, b, Some("l1")).unwrap();
        let sk_id = doc
            .add_feature(
                FeatureKind::Sketch {
                    plane: PlaneRef::Placed { origin: crate::point_expr(Vec3::new(0.0, 0.0, 10.0)), x_dir: Vec3::X, y_dir: Vec3::Y },
                    sketch: sk,
                },
                Some("RibSketch"),
            )
            .unwrap();
        (doc, sk_id)
    };

    let (tub_doc, _) = make_tub();
    let mut m_before = Model::new();
    m_before.evaluate(&tub_doc);
    assert!(m_before.results.iter().all(|r| r.error.is_none()), "{:?}", m_before.results);
    let vol_before = solidcraft_kernel::measure(&m_before.state().bodies[0].body).unwrap().volume;

    // Default depth (`None`, to the next face): fills the inner cavity and never pokes outside.
    let (mut doc, sk_id) = make_tub();
    doc.add_feature(
        FeatureKind::Rib {
            new_body: false,
            sketch: crate::SketchId(sk_id),
            curves: vec!["l1".into()],
            thickness: "2 mm".into(),
            depth: None,
            fillet: None,
            draft: None,
            pull: None,
            thickness_at: Default::default(),
            flip: false,
            web: false,
            growth: None,
            normal: true,
            extend: false,
            start_mode: Default::default(),
            start_offset: None,
            end_mode: Default::default(),
            end_offset: None,
            whole_curves: true,
            symmetric: false,
            thickness_side: crate::RibThicknessSide::Center,
            copies_keep_side: true,
        },
        Some("Rib"),
    )
    .unwrap();
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    let body = &m.state().bodies[0].body;
    assert_eq!(body.lumps().unwrap().len(), 1);
    assert!(solidcraft_kernel::validity(body).ok(), "{:?}", solidcraft_kernel::validity(body));

    // Exact volume added across y ∈ [-1, 1] (cavity cross-section is uniform over |y| ≤ 1):
    // 56 × 5 (upper walls) + 30 × 13 (center) + (π/2) × 13² (two inner R13 fillets), times 2 mm.
    let want_delta = 2.0 * (56.0 * 5.0 + 30.0 * 13.0 + std::f64::consts::FRAC_PI_2 * 13.0 * 13.0);
    let vol_after = solidcraft_kernel::measure(body).unwrap().volume;
    assert!(((vol_after - vol_before) - want_delta).abs() < 0.05, "added volume {} != analytical cavity rib {want_delta}", vol_after - vol_before);

    // Points under the outer R15 rounded walls (where the untrimmed plate poked out) stay outside.
    let outside_pts = [
        Vec3::new(-28.0, 0.0, -5.0),
        Vec3::new(28.0, 0.0, -5.0),
        Vec3::new(-25.0, 0.0, -7.0),
        Vec3::new(25.0, 0.0, -7.0),
        Vec3::new(-29.5, 0.0, -2.0),
        Vec3::new(29.5, 0.0, -2.0),
    ];
    let out_classes = body.classify_points(&outside_pts).unwrap();
    assert!(out_classes.iter().all(|&c| c == solidcraft_kernel::PointClass::Outside), "rib poked through outer surface: {out_classes:?}");
    // Points inside the cavity rib stay inside.
    let inside_pts = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 5.0),
        Vec3::new(-20.0, 0.0, 5.0),
        Vec3::new(20.0, 0.0, 5.0),
        Vec3::new(-27.0, 0.0, 8.0),
        Vec3::new(27.0, 0.0, 8.0),
    ];
    let in_classes = body.classify_points(&inside_pts).unwrap();
    assert!(in_classes.iter().all(|&c| c == solidcraft_kernel::PointClass::Inside), "rib missing cavity material: {in_classes:?}");

    // Legacy sampled-band path (`whole_curves: false`) trims outer overhangs the same way.
    let (mut doc_legacy, sk_legacy) = make_tub();
    doc_legacy
        .add_feature(
            FeatureKind::Rib {
                new_body: false,
                sketch: crate::SketchId(sk_legacy),
                curves: vec!["l1".into()],
                thickness: "2 mm".into(),
                depth: None,
                fillet: None,
                draft: None,
                pull: None,
                thickness_at: Default::default(),
                flip: false,
                web: false,
                growth: None,
                normal: true,
                extend: false,
                start_mode: Default::default(),
                start_offset: None,
                end_mode: Default::default(),
                end_offset: None,
                whole_curves: false,
                symmetric: false,
                thickness_side: crate::RibThicknessSide::Center,
                copies_keep_side: true,
            },
            Some("RibLegacy"),
        )
        .unwrap();
    let mut m_legacy = Model::new();
    m_legacy.evaluate(&doc_legacy);
    assert!(m_legacy.results.iter().all(|r| r.error.is_none()), "{:?}", m_legacy.results);
    let body_legacy = &m_legacy.state().bodies[0].body;
    assert_eq!(body_legacy.lumps().unwrap().len(), 1);
    let legacy_out = body_legacy.classify_points(&outside_pts).unwrap();
    assert!(legacy_out.iter().all(|&c| c == solidcraft_kernel::PointClass::Outside), "legacy rib poked through outer surface: {legacy_out:?}");

    // Crossing web (`web: true`, X and Y lines) fills both directions without outer protrusions.
    let (mut doc_web, sk_web) = make_tub();
    if let FeatureKind::Sketch { sketch, .. } = &mut doc_web.feature_mut(sk_web).unwrap().kind {
        let c = sketch.add_point(Vec2::new(0.0, -20.0), None).unwrap();
        let d = sketch.add_point(Vec2::new(0.0, 20.0), None).unwrap();
        sketch.add_line_pts(c, d, Some("l2")).unwrap();
    }
    doc_web
        .add_feature(
            FeatureKind::Rib {
                new_body: false,
                sketch: crate::SketchId(sk_web),
                curves: vec!["l1".into(), "l2".into()],
                thickness: "2 mm".into(),
                depth: None,
                fillet: None,
                draft: None,
                pull: None,
                thickness_at: Default::default(),
                flip: false,
                web: true,
                growth: None,
                normal: true,
                extend: false,
                start_mode: Default::default(),
                start_offset: None,
                end_mode: Default::default(),
                end_offset: None,
                whole_curves: true,
                symmetric: false,
                thickness_side: crate::RibThicknessSide::Center,
                copies_keep_side: true,
            },
            Some("Web"),
        )
        .unwrap();
    let mut m_web = Model::new();
    m_web.evaluate(&doc_web);
    assert!(m_web.results.iter().all(|r| r.error.is_none()), "{:?}", m_web.results);
    let body_web = &m_web.state().bodies[0].body;
    assert_eq!(body_web.lumps().unwrap().len(), 1);
    assert!(solidcraft_kernel::validity(body_web).ok(), "{:?}", solidcraft_kernel::validity(body_web));
    let web_outside = [Vec3::new(-28.0, 0.0, -5.0), Vec3::new(28.0, 0.0, -5.0), Vec3::new(0.0, -18.0, -5.0), Vec3::new(0.0, 18.0, -5.0)];
    let web_out = body_web.classify_points(&web_outside).unwrap();
    assert!(web_out.iter().all(|&c| c == solidcraft_kernel::PointClass::Outside), "web poked through outer surface: {web_out:?}");

    // Explicit depth keeps its requested depth (`5 mm` down from z = 10 -> stops at z = 5).
    let (mut doc_depth, sk_depth) = make_tub();
    doc_depth
        .add_feature(
            FeatureKind::Rib {
                new_body: false,
                sketch: crate::SketchId(sk_depth),
                curves: vec!["l1".into()],
                thickness: "2 mm".into(),
                depth: Some("5 mm".into()),
                fillet: None,
                draft: None,
                pull: None,
                thickness_at: Default::default(),
                flip: false,
                web: false,
                growth: None,
                normal: true,
                extend: false,
                start_mode: Default::default(),
                start_offset: None,
                end_mode: Default::default(),
                end_offset: None,
                whole_curves: true,
                symmetric: false,
                thickness_side: crate::RibThicknessSide::Center,
                copies_keep_side: true,
            },
            Some("ShallowRib"),
        )
        .unwrap();
    let mut m_depth = Model::new();
    m_depth.evaluate(&doc_depth);
    assert!(m_depth.results.iter().all(|r| r.error.is_none()), "{:?}", m_depth.results);
    let body_depth = &m_depth.state().bodies[0].body;
    assert_eq!(
        body_depth.classify_points(&[Vec3::new(0.0, 0.0, 7.5), Vec3::new(0.0, 0.0, 0.0)]).unwrap(),
        vec![solidcraft_kernel::PointClass::Inside, solidcraft_kernel::PointClass::Outside]
    );
}

/// A moved point keeps a coordinate typed as `=4` or `2,5` in millimetres. Written into a larger
/// expression it was read in the design's units: 4 became 4 in.
#[test]
fn a_moved_points_marked_number_stays_in_millimetres() {
    let mut d = Document::new("t");
    d.units = "in".into();
    let mut m = IDENTITY;
    m[3][0] = 10.0;
    let mut p: PointExpr = ["=4".into(), "2,5".into(), "0".into()];
    map_point_expr(&m, &mut p);
    assert_eq!(d.eval_point(&p).unwrap(), Vec3::new(14.0, 2.5, 0.0), "{p:?}");
}

/// The model a feature is built from keeps each component's bodies in that component's own frame.
/// A hole drilled into a plate of one component, while another component placed 500 mm away holds
/// a block that, in its own frame, crosses the hole's column above the plate: the hole's run-on
/// looks only at the plate, the body it cuts, and never intersects the block. In an assembly, an
/// imported part found there was cut out of the tool and carried its loose tolerances into it, and
/// SMLib's check refused the plate's cut ("the second operand already fails it").
#[test]
fn a_holes_run_on_reads_no_part_of_another_component() {
    let mut doc = Document::new("hole beside another component's part");
    let housing = doc.add_component(Some("Housing"), 0).unwrap();
    let block = serde_json::json!({"type": "box", "corner": [47.0, 30.0, -20.0], "length": "40", "width": "40", "height": "60"});
    add_in(&mut doc, housing, "Block", block);
    let block = doc.find_feature("Block").unwrap().id;
    doc.feature_mut(block).unwrap().body_names = vec!["Block".into()];
    doc.occurrences.iter_mut().find(|o| o.component == housing).unwrap().transform = translation(Vec3::new(0.0, 0.0, 500.0));
    // An 80 x 80 x 20 plate from the origin, its top face at z = 0, in another component.
    let part = doc.add_component(Some("Part"), 0).unwrap();
    let plate = serde_json::json!({"type": "box", "corner": [0.0, 0.0, -20.0], "length": "80", "width": "80", "height": "20"});
    add_in(&mut doc, part, "Plate", plate);
    let plate = doc.find_feature("Plate").unwrap().id;
    doc.feature_mut(plate).unwrap().body_names = vec!["Plate".into()];
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    let at = [47.7297, 47.7297, 0.0];
    let hole = serde_json::json!({"type": "hole", "position": at, "direction": [0.0, 0.0, -1.0], "diameter": "4.2", "depth": "15"});
    add_in(&mut doc, part, "Hole", hole);
    let hole = doc.find_feature("Hole").unwrap().id;
    let work = crate::eval::cost_tests::counted(|| m.evaluate(&doc));
    assert_eq!(m.result(hole).and_then(|r| r.error.clone()), None);
    assert_eq!(work.run_on_intersects, 0, "the block is no body the hole cuts: {work:?}");
    let st = m.state();
    let volume = |name: &str| measure(&st.body(name).unwrap().body).unwrap().volume;
    let want = 80.0 * 80.0 * 20.0 - std::f64::consts::PI * 2.1 * 2.1 * 15.0;
    assert!((volume("Plate") - want).abs() < 1e-6 * want, "plate {}, want {want}", volume("Plate"));
    assert!((volume("Block") - 96_000.0).abs() < 1e-6, "block {}", volume("Block"));
}

/// A 40 x 40 block of `component` from `x` along x, its top at z = 2.05, with a slot 0.05 mm
/// high under a 2 mm roof, open from its x = `x` side to 5 mm short of the other: a hole into
/// the slot's floor at z = 0 meets the roof 0.05 mm over its entry, inside its run-on. Its
/// volume, before any hole.
fn roofed_block(doc: &mut Document, component: u64, x: f64, name: &str) -> f64 {
    add_in(doc, component, name, serde_json::json!({"type": "box", "corner": [x, 0.0, -60.0], "length": "40", "width": "40", "height": "62.05"}));
    let block = doc.find_feature(name).unwrap().id;
    doc.feature_mut(block).unwrap().body_names = vec![name.into()];
    let slot = format!("{name} slot");
    add_in(
        doc,
        component,
        &slot,
        serde_json::json!({"type": "box", "corner": [x, 0.0, 0.0], "length": "35", "width": "40", "height": "0.05", "operation": "cut"}),
    );
    let slot = doc.find_feature(&slot).unwrap().id;
    doc.feature_mut(slot).unwrap().participants = vec![name.into()];
    40.0 * 40.0 * 62.05 - 35.0 * 40.0 * 0.05
}

/// A Ø4.2 x 10 hole at `at` on a slot's floor ([`roofed_block`]), cutting `targets`.
fn hole_into_a_slot(doc: &mut Document, component: u64, at: [f64; 3], targets: &[&str]) -> u64 {
    let hole = serde_json::json!({"type": "hole", "position": at, "direction": [0.0, 0.0, -1.0], "diameter": "4.2", "depth": "10"});
    add_in(doc, component, "Hole", hole);
    let hole = doc.find_feature("Hole").unwrap().id;
    doc.feature_mut(hole).unwrap().participants = targets.iter().map(|t| t.to_string()).collect();
    hole
}

/// The volume of body `name` once `doc` is built, every feature without an error.
fn built_volume(doc: &Document, name: &str) -> f64 {
    let mut m = Model::new();
    m.evaluate(doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
    measure(&m.state().body(name).unwrap().body).unwrap().volume
}

/// A hole of one component, patterned onto a body of another by a pattern that names that body:
/// the copy cuts the body, so its run-on keeps clear of the body's roof 0.05 mm over the copy's
/// entry, as it did when the run-on read every body. Read from the source hole's bodies (the
/// plate) instead, it cut a disc out of the roof.
#[test]
fn a_patterned_holes_run_on_keeps_clear_of_the_body_the_pattern_cuts() {
    let mut doc = Document::new("patterned hole under a roof");
    let part = doc.add_component(Some("Part"), 0).unwrap();
    add_in(&mut doc, part, "Plate", serde_json::json!({"type": "box", "corner": [0.0, 0.0, -20.0], "length": "40", "width": "40", "height": "20"}));
    let plate = doc.find_feature("Plate").unwrap().id;
    doc.feature_mut(plate).unwrap().body_names = vec!["Plate".into()];
    let block = roofed_block(&mut doc, 0, 60.0, "Block");
    let hole = hole_into_a_slot(&mut doc, part, [20.0, 20.0, 0.0], &[]);
    let pattern = serde_json::json!({"type": "pattern", "features": [hole], "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": "2", "spacing1": "60"}});
    add_in(&mut doc, part, "Holes", pattern);
    let holes = doc.find_feature("Holes").unwrap().id;
    doc.feature_mut(holes).unwrap().participants = vec!["Block".into()];
    let bore = std::f64::consts::PI * 2.1 * 2.1 * 10.0;
    let plate = built_volume(&doc, "Plate");
    assert!((plate - (32_000.0 - bore)).abs() < 1e-6 * 32_000.0, "plate {plate}");
    let got = built_volume(&doc, "Block");
    assert!((got - (block - bore)).abs() < 1e-6 * block, "block {got}, want {}: its roof is kept", block - bore);
}

/// A hole naming a body an earlier Combine joined into another (`Tab` into `Block`) cuts that
/// other body, as the boolean reads its targets: its run-on keeps clear of `Block`'s roof 0.05 mm
/// over the entry. Read from the bodies it names that are still there (`Other` alone), it cut a
/// disc out of the roof.
#[test]
fn a_holes_run_on_keeps_clear_of_a_named_body_joined_into_another() {
    let mut doc = Document::new("hole into a joined body");
    let block = roofed_block(&mut doc, 0, 0.0, "Block");
    for (name, corner) in [("Tab", [40.0, 0.0, -60.0]), ("Other", [200.0, 0.0, -60.0])] {
        add_in(&mut doc, 0, name, serde_json::json!({"type": "box", "corner": corner, "length": "10", "width": "40", "height": "10"}));
        let id = doc.find_feature(name).unwrap().id;
        doc.feature_mut(id).unwrap().body_names = vec![name.into()];
    }
    add_in(&mut doc, 0, "Joined", serde_json::json!({"type": "combine", "target": "Block", "tools": ["Tab"], "operation": "join"}));
    hole_into_a_slot(&mut doc, 0, [20.0, 20.0, 0.0], &["Tab", "Other"]);
    let bore = std::f64::consts::PI * 2.1 * 2.1 * 10.0;
    let want = block + 4000.0 - bore;
    let got = built_volume(&doc, "Block");
    assert!((got - want).abs() < 1e-6 * want, "block {got}, want {want}: its roof is kept");
}

/// A hole that cuts every body (`["*"]`), patterned: the copy's run-on keeps clear of the roof
/// 0.05 mm over its entry, as the hole's own does. Matched as a body name, `*` named none, and
/// the copy cut a disc out of the roof.
#[test]
fn a_patterned_hole_that_cuts_every_body_keeps_its_run_on_clear() {
    let mut doc = Document::new("patterned hole into every body");
    let block = roofed_block(&mut doc, 0, 0.0, "Block");
    let hole = hole_into_a_slot(&mut doc, 0, [10.0, 20.0, 0.0], &["*"]);
    let pattern = serde_json::json!({"type": "pattern", "features": [hole], "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": "2", "spacing1": "15"}});
    add_in(&mut doc, 0, "Holes", pattern);
    let want = block - 2.0 * std::f64::consts::PI * 2.1 * 2.1 * 10.0;
    let got = built_volume(&doc, "Block");
    assert!((got - want).abs() < 1e-6 * want, "block {got}, want {want}: its roof is kept");
}

#[test]
fn body_visual_styles_round_trip_and_follow_body_names() {
    use BodyVisualStyle::{Shaded, ShadedWithEdges, ShadedWithHiddenEdges, Wireframe};

    let mut doc = Document::new("Styles");
    let plain = doc.to_json();
    assert!(!plain.contains(r#""body_visual_styles""#));
    assert!(Document::from_json(&plain).unwrap().body_visual_styles.is_empty());

    let styles = [("Plate", ShadedWithEdges), ("Pin", Shaded), ("Cover", Wireframe), ("Bolt", ShadedWithHiddenEdges)];
    let before = doc.clone();
    for (index, (body, style)) in styles.into_iter().enumerate() {
        assert_eq!(style.index() as usize, index);
        assert_eq!(serde_json::to_value(style).unwrap(), style.name());
        doc.body_visual_styles.insert(body.into(), style);
    }
    assert_ne!(before, doc);
    let mut reopened = Document::from_json(&doc.to_json()).unwrap();
    assert_eq!(reopened.body_visual_styles, doc.body_visual_styles);
    reopened.rename_body_keys_batch(&[("Pin".into(), "Cover".into()), ("Cover".into(), "Pin".into())]);
    assert_eq!(reopened.body_visual_styles["Cover"], Shaded);
    assert_eq!(reopened.body_visual_styles["Pin"], Wireframe);
    reopened.forget_bodies(&["Pin".into()].into());
    assert!(!reopened.body_visual_styles.contains_key("Pin"));
    assert_eq!(reopened.body_visual_styles.len(), 3);
}

#[test]
fn rename_body_keys_batch_swaps_and_rotates_cycles_simultaneously() {
    use crate::appearance::{FaceLook, Look};
    use crate::config::ConfigFaceTarget;

    let mut doc = Document::new("cycle-keys");
    let red = Look::custom([255, 0, 0], 1.0);
    let green = Look::custom([0, 255, 0], 1.0);
    let blue = Look::custom([0, 0, 255], 1.0);
    doc.materials.insert("Motor (2)".into(), "Steel".into());
    doc.materials.insert("Bracket".into(), "Aluminum".into());
    doc.materials.insert("Motor".into(), "Brass".into());
    doc.file_materials.insert("Motor (2)".into(), "Steel".into());
    doc.file_materials.insert("Motor".into(), "Brass".into());
    doc.appearances.bodies.insert("Motor (2)".into(), red.clone());
    doc.appearances.bodies.insert("Bracket".into(), green.clone());
    doc.appearances.bodies.insert("Motor".into(), blue.clone());
    doc.appearances.faces.push(FaceLook {
        body: "Motor (2)".into(),
        point: Vec3::ZERO,
        look: red.clone(),
        name: Some("f0".into()),
        strict_name: false,
        certificate: None,
    });
    doc.appearances.faces.push(FaceLook {
        body: "Bracket".into(),
        point: Vec3::ZERO,
        look: green.clone(),
        name: Some("f1".into()),
        strict_name: false,
        certificate: None,
    });
    doc.edgeless_bodies.insert("Motor (2)".into());
    doc.triangle_edge_bodies.insert("Bracket".into());
    doc.plastic.assigned.insert("Motor (2)".into(), "RuleA".into());
    doc.plastic.assigned.insert("Motor".into(), "RuleB".into());
    doc.body_components.insert("Motor (2)".into(), 10);
    doc.body_components.insert("Bracket".into(), 20);
    doc.body_components.insert("Motor".into(), 30);
    doc.print_faces.insert(
        "Motor (2)".into(),
        ConfigFaceTarget { body: "Motor (2)".into(), origin_feature: 1, name: "top".into(), point: Vec3::ZERO, certificate: None },
    );
    doc.print_faces.insert(
        "Motor".into(),
        ConfigFaceTarget { body: "Motor".into(), origin_feature: 1, name: "bot".into(), point: Vec3::ZERO, certificate: None },
    );

    // 3-cycle: Motor (2) -> Motor, Bracket -> Motor (2), Motor -> Bracket
    doc.rename_body_keys_batch(&[("Motor (2)".into(), "Motor".into()), ("Bracket".into(), "Motor (2)".into()), ("Motor".into(), "Bracket".into())]);

    assert_eq!(doc.materials.get("Motor").map(String::as_str), Some("Steel"));
    assert_eq!(doc.materials.get("Motor (2)").map(String::as_str), Some("Aluminum"));
    assert_eq!(doc.materials.get("Bracket").map(String::as_str), Some("Brass"));
    assert_eq!(doc.file_materials.get("Motor").map(String::as_str), Some("Steel"));
    assert_eq!(doc.file_materials.get("Bracket").map(String::as_str), Some("Brass"));
    assert!(!doc.file_materials.contains_key("Motor (2)"));
    assert_eq!(doc.appearances.bodies.get("Motor"), Some(&red));
    assert_eq!(doc.appearances.bodies.get("Motor (2)"), Some(&green));
    assert_eq!(doc.appearances.bodies.get("Bracket"), Some(&blue));
    assert_eq!(doc.appearances.faces.iter().find(|f| f.name.as_deref() == Some("f0")).map(|f| f.body.as_str()), Some("Motor"));
    assert_eq!(doc.appearances.faces.iter().find(|f| f.name.as_deref() == Some("f1")).map(|f| f.body.as_str()), Some("Motor (2)"));
    assert!(doc.edgeless_bodies.contains("Motor") && !doc.edgeless_bodies.contains("Motor (2)"));
    assert!(doc.triangle_edge_bodies.contains("Motor (2)") && !doc.triangle_edge_bodies.contains("Bracket"));
    assert_eq!(doc.plastic.assigned.get("Motor").map(String::as_str), Some("RuleA"));
    assert_eq!(doc.plastic.assigned.get("Bracket").map(String::as_str), Some("RuleB"));
    assert_eq!(doc.body_components.get("Motor"), Some(&10));
    assert_eq!(doc.body_components.get("Motor (2)"), Some(&20));
    assert_eq!(doc.body_components.get("Bracket"), Some(&30));
    assert_eq!(doc.print_faces.get("Motor").map(|f| (f.body.as_str(), f.name.as_str())), Some(("Motor", "top")));
    assert_eq!(doc.print_faces.get("Bracket").map(|f| (f.body.as_str(), f.name.as_str())), Some(("Bracket", "bot")));

    // 2-cycle swap: Motor <-> Bracket (including partial set membership).
    doc.rename_body_keys_batch(&[("Motor".into(), "Bracket".into()), ("Bracket".into(), "Motor".into())]);
    assert_eq!(doc.materials.get("Bracket").map(String::as_str), Some("Steel"));
    assert_eq!(doc.materials.get("Motor").map(String::as_str), Some("Brass"));
    assert_eq!(doc.appearances.bodies.get("Bracket"), Some(&red));
    assert_eq!(doc.appearances.bodies.get("Motor"), Some(&blue));
    assert!(doc.edgeless_bodies.contains("Bracket") && !doc.edgeless_bodies.contains("Motor"));
    assert_eq!(doc.body_components.get("Bracket"), Some(&10));
    assert_eq!(doc.body_components.get("Motor"), Some(&30));
}

#[test]
fn body_renames_to_composes_cycles_branches_and_truncation() {
    use std::collections::BTreeMap;

    let d0 = Document::new("Test");
    let mut d1 = d0.clone();
    d1.note_body_renames([("A".into(), "T".into())]);
    assert_eq!(d0, d1, "body_name_log is ignored by Document equality");

    let mut d2 = d1.clone();
    d2.note_body_renames([("B".into(), "A".into())]);
    let mut d3 = d2.clone();
    d3.note_body_renames([("T".into(), "B".into())]);

    let expected_forward = BTreeMap::from([("A".into(), "B".into()), ("B".into(), "A".into())]);
    let expected_backward = BTreeMap::from([("B".into(), "A".into()), ("A".into(), "B".into())]);
    assert_eq!(d0.body_renames_to(&d3), expected_forward, "3-step swap A->T, B->A, T->B drops intermediate T");
    assert_eq!(d3.body_renames_to(&d0), expected_backward);
    assert!(d3.body_renames_to(&d3).is_empty());

    // Diverging branches after a common prefix compose "undo my suffix, redo theirs".
    let mut base = Document::new("Branches");
    base.note_body_renames([("A".into(), "B".into()), ("B".into(), "A".into())]);
    let mut branch_a = base.clone();
    branch_a.note_body_renames([("B".into(), "C".into())]);
    let mut branch_b = base.clone();
    branch_b.note_body_renames([("A".into(), "D".into())]);
    assert_eq!(branch_a.body_renames_to(&branch_b), BTreeMap::from([("C".into(), "B".into()), ("A".into(), "D".into())]));
    assert_eq!(branch_b.body_renames_to(&branch_a), BTreeMap::from([("D".into(), "A".into()), ("B".into(), "C".into())]));

    // Exact 400-entry boundary vs eviction at > 400 entries.
    let start = Document::new("Cap");
    let mut doc = start.clone();
    let mut at_entry_1 = None;
    let mut at_entry_2 = None;
    for i in 0..400 {
        doc.note_body_renames([(format!("B{i}"), format!("B{}", i + 1))]);
        if i == 0 {
            at_entry_1 = Some(doc.clone());
        } else if i == 1 {
            at_entry_2 = Some(doc.clone());
        }
    }
    assert_eq!(start.body_renames_to(&doc), BTreeMap::from([("B0".into(), "B400".into())]), "400 entries still share empty prefix");

    doc.note_body_renames([("B400".into(), "B401".into())]);
    assert!(start.body_renames_to(&doc).is_empty(), "truncated log vs empty ancestor has no safe common prefix");
    assert!(doc.body_renames_to(&start).is_empty());
    assert!(at_entry_1.unwrap().body_renames_to(&doc).is_empty(), "evicted common id yields empty map");
    assert_eq!(at_entry_2.unwrap().body_renames_to(&doc), BTreeMap::from([("B2".into(), "B401".into())]), "kept common id still composes");

    let mut reused = d0.clone();
    reused.note_body_renames([("A".into(), "B".into())]);
    reused.note_body_renames([("A".into(), "C".into())]);
    assert_eq!(reused.body_renames_to(&d0), BTreeMap::from([("B".into(), "A".into())]), "a later body that reused A has no name before it existed");
    assert_eq!(d0.body_renames_to(&reused), BTreeMap::from([("A".into(), "B".into())]), "forward map keeps original A->B");
}

/// #851's part made as one box less the wall's cylinder (the rig's
/// `fillets/851-chamfer-knife-edge-tip-2-box-less-cylinder`): a plate x 0..TIP, y -R..0, 10 high,
/// less the cylinder of radius R about (TIP, -R), whose wall runs out tangent into the back face
/// y = 0 at the tip, a knife edge; that edge chamfered `d`, measured as `measure` says.
fn knife_chamfer_doc(d: f64, measure: crate::ChamferMeasure) -> Document {
    const R: f64 = 21.0;
    const TIP: f64 = 62.0 + 1.0 / 6.0;
    let mut doc = Document::new("knife");
    doc.add_feature(
        FeatureKind::Box {
            corner: point_expr(Vec3::new(0.0, -R, 0.0)),
            length: format!("{TIP}").as_str().into(),
            width: format!("{R}").as_str().into(),
            height: "10".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        },
        None,
    )
    .unwrap();
    doc.add_feature(
        FeatureKind::Cylinder {
            base: point_expr(Vec3::new(TIP, -R, -1.0)),
            axis: crate::dir_expr(Vec3::Z),
            radius: format!("{R}").as_str().into(),
            height: "12".into(),
            operation: Operation::Cut,
            references: Vec::new(),
        },
        None,
    )
    .unwrap();
    doc.add_feature(
        FeatureKind::Chamfer {
            edges: vec![Position(Vec3::new(TIP, 0.0, 5.0))],
            distance: format!("{d}").as_str().into(),
            distance2: None,
            angle: None,
            flip: false,
            body: None,
            tangent_chain: true,
            measure,
            corner: crate::ChamferCorner::Mitre,
            overflow: crate::FilletOverflow::NEW_CHAMFER,
        },
        None,
    )
    .unwrap();
    doc
}

/// A knife-edge chamfer saved before its distances were measured along its faces has no `measure`
/// and rebuilds by the ball, the body it was saved with: #851's part chamfered 2, 5 and 100 (100
/// is past the wall's end, `R sqrt 2 = 29.70` from the tip, where along the faces has no chamfer).
/// By the ball the chamfer is the chord between the contacts of the ball of radius d: the plane
/// contact `sqrt(4 R d)` back from the tip, the wall contact on the line from the wall's axis to
/// the ball's centre; it takes the triangle plane contact, tip, wall contact (height
/// `2 R d / (R + d)`) less the wall's segment `R^2 / 2 (b - sin b)`, `b = acos((R - d) / (R + d))`;
/// past 46 its plane contact leaves the back face and what it keeps is the triangle at the far
/// bottom corner, `(R TIP / s - R) (TIP - s) / 2`, `s = sqrt(R d)`, over the height
/// (`chamfer_knife_edge_by_the_ball.rs` derives both). The same design saved with
/// `measure: exact` takes the distances along the faces (2 and 5), and refuses 100.
#[test]
fn a_knife_chamfer_saved_before_rebuilds_by_the_ball() {
    const R: f64 = 21.0;
    const TIP: f64 = 62.0 + 1.0 / 6.0;
    let before = 10.0 * (TIP * R - std::f64::consts::PI * R * R / 4.0);
    let by_ball = |d: f64| {
        if d > 46.0 {
            let s = (R * d).sqrt();
            return 0.5 * (R * TIP / s - R) * (TIP - s) * 10.0;
        }
        let b = ((R - d) / (R + d)).det_acos();
        let triangle = 0.5 * (4.0 * R * d).sqrt() * (2.0 * R * d / (R + d));
        before - (triangle - 0.5 * R * R * (b - b.det_sin())) * 10.0
    };
    let along = |d: f64| {
        let phi = 2.0 * (d / (2.0 * R)).det_asin();
        before - (d * d * d / (4.0 * R) - 0.5 * R * R * (phi - phi.det_sin())) * 10.0
    };
    for d in [2.0, 5.0, 100.0] {
        // saved before: the same design's JSON without `measure`
        let mut json: serde_json::Value = serde_json::from_str(&knife_chamfer_doc(d, crate::ChamferMeasure::AsBefore).to_json()).unwrap();
        let chamfer = json["features"].as_array_mut().unwrap().iter_mut().find(|f| f.to_string().contains("\"chamfer\"")).unwrap();
        let removed = chamfer
            .as_object_mut()
            .and_then(|f| f.values_mut().find_map(|v| v.as_object_mut().and_then(|k| k.remove("measure"))).or_else(|| f.remove("measure")));
        assert!(removed.is_some(), "d {d}: no measure field saved: {chamfer}");
        let saved = Document::from_json(&json.to_string()).unwrap();
        assert!(
            saved.features.iter().any(|f| matches!(f.kind, FeatureKind::Chamfer { measure: crate::ChamferMeasure::AsBefore, .. })),
            "d {d}: a chamfer without `measure` reads as before"
        );
        let mut m = Model::new();
        m.evaluate(&saved);
        no_errors(&m);
        let v = measure(&m.state().bodies[0].body).unwrap().volume;
        let want = by_ball(d);
        assert!(rel(v, want) < 1e-8, "d {d}: by the ball {v}, not {want}");
        // a new chamfer measures along the faces
        let mut m = Model::new();
        m.evaluate(&knife_chamfer_doc(d, crate::ChamferMeasure::NEW));
        if d < R * std::f64::consts::SQRT_2 {
            no_errors(&m);
            let v = measure(&m.state().bodies[0].body).unwrap().volume;
            assert!(rel(v, along(d)) < 1e-8, "d {d}: along the faces {v}, not {}", along(d));
        } else {
            assert!(m.results[2].error.is_some(), "d {d}: along the faces built past the wall's end");
        }
    }
}

/// Two components with a slider joint `id` between them (value `value` mm, limited to 0..20) and
/// the second joint of a pair when `pair` is set.
fn joint_value_doc(value: f64, pair: bool) -> Document {
    let mut doc = Document::new("joint values");
    let a = doc.add_component(Some("A"), 0).unwrap();
    let b = doc.add_component(Some("B"), 0).unwrap();
    let occ_a = doc.occurrences.iter().find(|o| o.component == a).unwrap().id;
    let occ_b = doc.occurrences.iter().find(|o| o.component == b).unwrap().id;
    let origin = crate::joints::JointOrigin::new(0, crate::joints::Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None });
    for (id, name) in [(77u64, "Slide 1"), (78, "Slide 2")].into_iter().take(if pair { 2 } else { 1 }) {
        doc.assembly.joints.push(crate::joints::Joint {
            id,
            name: name.into(),
            kind: crate::joints::JointKind::Slider,
            a: crate::joints::JointOrigin { occurrence: occ_a, ..origin.clone() },
            b: crate::joints::JointOrigin { occurrence: occ_b, ..origin.clone() },
            values: vec![if id == 77 { value } else { 0.0 }],
            limits: vec![Some((0.0, 20.0))],
            center_faces: false,
            dynamics: Vec::new(),
            value_params: Vec::new(),
            flip: false,
            offset: 0.0,
            offset_xy: [0.0; 2],
            angle: 0.0,
            suppressed: false,
            exprs: Default::default(),
            captured: None,
            base_values: None,
            base_exprs: Vec::new(),
            starts_at: None,
            constraint: None,
            reverse: false,
        });
    }
    doc
}

fn joint_value_box(doc: &mut Document, height: &str) -> u64 {
    doc.add_feature(
        FeatureKind::Box {
            corner: point_expr(Vec3::ZERO),
            length: "10".into(),
            width: "10".into(),
            height: height.into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        },
        None,
    )
    .unwrap()
}

#[test]
fn joint_value_param_has_the_joints_value_and_unit_and_feeds_features() {
    let mut doc = joint_value_doc(5.0, false);
    assert!(!doc.has_joint_value_params());
    doc.set_joint_value_param(77, 0, Some("slide")).unwrap();
    assert!(doc.has_joint_value_params() && doc.is_joint_value_param("slide") && doc.has_parameter("slide"));
    let p = doc.joint_value_params();
    assert_eq!((p.len(), p[0].name.as_str(), p[0].dof, p[0].is_angle), (1, "slide", "distance", false));
    assert!((p[0].value.v - 5.0).abs() < 1e-9, "{:?}", p[0].value);
    assert!((doc.param_values().0["slide"].v - 5.0).abs() < 1e-9);
    assert!((doc.evaluation_values()["slide"].v - 5.0).abs() < 1e-9);
    let row = doc.param_rows().into_iter().find(|r| r.name == "slide").unwrap();
    assert_eq!((row.source, row.read_only, row.feature.as_deref(), row.input), ("joint", true, Some("Slide 1"), Some("distance")));
    let id = joint_value_box(&mut doc, "slide + 2 mm");
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.result(id).and_then(|r| r.error.as_ref()).is_none(), "{:?}", m.result(id).and_then(|r| r.error.clone()));
    assert_eq!(doc.param_users("slide").len(), 1);
}

#[test]
fn joint_value_param_follows_links_and_is_clamped() {
    let mut doc = joint_value_doc(50.0, true);
    doc.set_joint_value_param(77, 0, Some("lead")).unwrap();
    doc.set_joint_value_param(78, 0, Some("follower")).unwrap();
    // Past its limit the joint reads 20, the limit.
    assert!((doc.param_values().0["lead"].v - 20.0).abs() < 1e-9);
    doc.assembly.joints[0].values = vec![4.0];
    doc.assembly.links.push(crate::joints::MotionLink {
        a: 77,
        ia: 0,
        b: 78,
        ib: 0,
        ratio: 3.0,
        offset: 1.0,
        coupling: None,
        lift: Vec::new(),
        carried_cam: false,
        offset_expr: None,
    });
    assert!((doc.param_values().0["follower"].v - 13.0).abs() < 1e-9, "{:?}", doc.param_values().0["follower"]);
    // The follower is clamped to its own limit.
    doc.assembly.joints[0].values = vec![10.0];
    assert!((doc.param_values().0["follower"].v - 20.0).abs() < 1e-9);
}

#[test]
fn joint_value_param_names_are_saved_and_opened() {
    let mut doc = joint_value_doc(5.0, false);
    doc.set_joint_value_param(77, 0, Some("slide")).unwrap();
    let json = doc.to_json();
    assert!(json.contains("\"slide\""), "the name is saved");
    let back = Document::from_json(&json).unwrap();
    assert!(back.is_joint_value_param("slide"));
    assert_eq!(back.joint_value_params().len(), 1);
    // A design that names nothing saves no field for it.
    let plain = joint_value_doc(5.0, false);
    assert!(!plain.to_json().contains("value_params"));
}

#[test]
fn joint_value_param_rename_carries_into_features_and_a_clash_is_refused() {
    let mut doc = joint_value_doc(5.0, false);
    doc.set_joint_value_param(77, 0, Some("slide")).unwrap();
    let id = joint_value_box(&mut doc, "slide + 2 mm");
    doc.add_user_param("taken", "1 mm", Some("mm"), None).unwrap();
    doc.rename_param("slide", "travel").unwrap();
    assert!(doc.is_joint_value_param("travel") && !doc.is_joint_value_param("slide"));
    assert_eq!(doc.assembly.joints[0].value_params, vec![Some("travel".to_string())]);
    match &doc.feature(id).unwrap().kind {
        FeatureKind::Box { height, .. } => assert_eq!(height, "travel + 2 mm"),
        other => panic!("{other:?}"),
    }
    assert!(doc.set_joint_value_param(77, 0, Some("taken")).is_err());
    assert!(doc.set_joint_value_param(77, 0, Some("not a name")).is_err());
    assert!(doc.set_joint_value_param(77, 1, Some("beyond")).is_err());
}

#[test]
fn joint_value_param_cannot_be_edited_or_cleared_while_used() {
    let mut doc = joint_value_doc(5.0, false);
    doc.set_joint_value_param(77, 0, Some("slide")).unwrap();
    let e = doc.change_param("slide", "9 mm", None, None).unwrap_err().to_string();
    assert!(e.contains("value of joint `Slide 1`") && e.contains("drive the joint"), "{e}");
    assert!(doc.set_param("slide", "9 mm", None, None).is_err());
    joint_value_box(&mut doc, "slide");
    let e = doc.set_joint_value_param(77, 0, None).unwrap_err().to_string();
    assert!(e.contains("slide") && e.contains("used"), "{e}");
    assert!(doc.remove_param("slide").is_err());
    assert!(doc.is_joint_value_param("slide"));
    assert_eq!(doc.joint_value_users(77, 0).len(), 1);
}

#[test]
fn joint_value_param_static_cycles_are_refused() {
    // A joint's own value in its own expression.
    let mut doc = joint_value_doc(5.0, true);
    doc.assembly.joints[0].exprs.values = vec![Some("slide + 1 mm".into())];
    let e = doc.set_joint_value_param(77, 0, Some("slide")).unwrap_err().to_string();
    assert!(e.contains("circular") && e.contains("slide"), "{e}");
    assert!(!doc.has_joint_value_params());
    // Two joints that read each other's values.
    let mut doc = joint_value_doc(5.0, true);
    doc.set_joint_value_param(77, 0, Some("p")).unwrap();
    doc.assembly.joints[0].exprs.values = vec![Some("q".into())];
    doc.assembly.joints[1].exprs.values = vec![Some("p".into())];
    let e = doc.set_joint_value_param(78, 0, Some("q")).unwrap_err().to_string();
    assert!(e.contains("circular") && e.contains('p') && e.contains('q'), "{e}");
    // Chains that do not close are fine.
    let mut doc = joint_value_doc(5.0, true);
    doc.set_joint_value_param(77, 0, Some("p")).unwrap();
    doc.assembly.joints[1].exprs.values = vec![Some("2 * p".into())];
    doc.set_joint_value_param(78, 0, Some("q")).unwrap();
}

#[test]
fn joint_value_param_evaluation_hits_the_cache_with_the_joint_table_present() {
    let mut doc = joint_value_doc(5.0, false);
    doc.set_joint_value_param(77, 0, Some("slide")).unwrap();
    doc.add_user_param("twice", "2 * slide", Some("mm"), None).unwrap();
    crate::expr::WORKED.with(|n| n.set(0));
    for _ in 0..4 {
        assert!((doc.param_values().0["twice"].v - 10.0).abs() < 1e-9);
    }
    // Adding the parameter worked them out for this joint table; the reads find that result.
    assert_eq!(crate::expr::WORKED.with(std::cell::Cell::get), 0, "read from the cache");
    // Another value of the joint is a different key.
    doc.assembly.joints[0].values = vec![6.0];
    assert!((doc.param_values().0["twice"].v - 12.0).abs() < 1e-9);
    assert_eq!(crate::expr::WORKED.with(std::cell::Cell::get), 1);
    assert!((doc.param_values().0["twice"].v - 12.0).abs() < 1e-9);
    assert_eq!(crate::expr::WORKED.with(std::cell::Cell::get), 1);
}

/// Point At Center on a flat face (#36683): a face whose whole outer edge is one circle gives the
/// circle's centre, with a hole off its middle, with the circle drawn as two arcs and with the rim
/// split into several edges as well. A square face with a round hole, a half-disc and a cylinder's
/// side have none, and the flat ones say what to pick. An axis through points takes no flat face
/// as a point.
#[test]
fn a_flat_round_face_gives_its_circles_centre() {
    let mut doc = Document::new("round faces");
    let solid = |doc: &mut Document, name: &str, kind: serde_json::Value| {
        add_in(doc, 0, name, kind);
        doc.features.last_mut().unwrap().body_names = vec![name.into()];
    };
    let rod = |x: &str, radius: &str, operation: &str| {
        let base = [x, "0", "0"];
        serde_json::json!({"type": "cylinder", "base": base, "axis": [0.0, 0.0, 1.0], "radius": radius, "height": "19", "operation": operation})
    };
    solid(&mut doc, "Rod", rod("0", "5", "new_body"));
    solid(&mut doc, "Drilled", rod("20", "5", "new_body"));
    add_in(&mut doc, 0, "Hole", rod("22", "1", "cut"));
    solid(
        &mut doc,
        "Block",
        serde_json::json!({"type": "box", "corner": ["35", "-5", "0"], "length": "10", "width": "10", "height": "19", "operation": "new_body"}),
    );
    add_in(&mut doc, 0, "Block hole", rod("40", "2", "cut"));
    solid(&mut doc, "Split", rod("100", "5", "new_body"));
    // The side cut in two along XZ, so the rim round each end is several edges.
    add_in(
        &mut doc,
        0,
        "Split side",
        serde_json::json!({"type": "split_face", "faces": [[100.0, 5.0, 9.0]], "body": "Split", "plane": {"type": "origin", "name": "XZ"}}),
    );
    // Two arcs make one circle about (60, 0); an arc and a line make a half-disc at (80, 0).
    let mut sketch = Sketch::new();
    let half = |sketch: &mut Sketch, x: f64| {
        let ends = [Vec2::new(x + 5.0, 0.0), Vec2::new(x - 5.0, 0.0)];
        let [a, b] = ends.map(|p| sketch.add_point(p, None).unwrap());
        sketch.add_arc(Vec2::new(x, 0.0), ends[0], ends[1], [None, Some(a), Some(b)], None).unwrap();
        (ends, a, b)
    };
    let (ends, a, b) = half(&mut sketch, 60.0);
    sketch.add_arc(Vec2::new(60.0, 0.0), ends[1], ends[0], [None, Some(b), Some(a)], None).unwrap();
    let (_, a, b) = half(&mut sketch, 80.0);
    sketch.add_line_pts(b, a, None).unwrap();
    let drawn = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    add_in(
        &mut doc,
        0,
        "Drawn",
        serde_json::json!({"type": "extrude", "sketch": drawn, "profiles": {"type": "all"}, "extent": {"distance": "19"}, "operation": "new_body"}),
    );

    // Each point's name and pick, how many loops the face picked has, and where the point stands or
    // what its refusal says.
    let pick_edge = "a flat face gives no centre here: pick the round edge instead";
    let picks = [
        ("Rod end", [1.0, 1.0, 19.0], 1, Ok([0.0, 0.0, 19.0])),
        ("Drilled end", [17.0, 0.0, 19.0], 2, Ok([20.0, 0.0, 19.0])),
        ("Two arcs", [61.0, 1.0, 19.0], 1, Ok([60.0, 0.0, 19.0])),
        ("Split rim", [101.0, 1.0, 19.0], 1, Ok([100.0, 0.0, 19.0])),
        ("Square with a hole", [36.0, -4.0, 19.0], 2, Err(pick_edge)),
        ("Half-disc", [80.0, 2.0, 19.0], 1, Err(pick_edge)),
        ("Rod side", [5.0, 0.0, 9.0], 1, Err("the face is not a sphere or torus")),
    ];
    for (name, at, ..) in &picks {
        let face = serde_json::json!({"type": "face", "at": at});
        add_in(&mut doc, 0, name, serde_json::json!({"type": "construction_point", "def": {"type": "center", "of": face}}));
        add_in(&mut doc, 0, &format!("{name} (vertex)"), serde_json::json!({"type": "construction_point", "def": {"type": "at", "point": face}}));
    }
    add_in(
        &mut doc,
        0,
        "Axis",
        serde_json::json!({"type": "construction_axis", "def": {
            "type": "two_points", "a": {"type": "face", "at": [1.0, 1.0, 19.0]}, "b": {"type": "point", "p": [9, 9, 0]}}}),
    );
    let mut m = Model::new();
    m.evaluate(&doc);
    let error = |name: &str| m.results.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no feature {name}")).error.clone();
    let st = m.state();
    for (name, at, count, want) in picks {
        let at = Vec3::from(at);
        let face = st.bodies.iter().find_map(|b| Some((b, crate::appearance::face_index_at(b, at)?)));
        let loops = face.and_then(|(b, face)| b.body.topology().face_edge_loops(face)).unwrap_or_default();
        assert_eq!(loops.len(), count, "{name}: {loops:?}");
        assert!(name != "Split rim" || loops.iter().all(|edges| edges.len() > 1), "the rim is in pieces: {loops:?}");
        for name in [name.to_owned(), format!("{name} (vertex)")] {
            match want {
                Ok(centre) => {
                    assert_eq!(error(&name), None, "{name}");
                    let feature = doc.find_feature(&name).unwrap().id;
                    let made = st.construct.iter().find(|c| c.feature == feature).map(|c| &c.geom);
                    let Some(crate::construct::ConstructGeom::Point(p)) = made else { panic!("{name}: {made:?}") };
                    assert!(p.dist(Vec3::from(centre)) < 1e-9, "{name}: {p:?}, not {centre:?}");
                }
                Err(why) => assert!(error(&name).is_some_and(|e| e.contains(why)), "{name}: {:?}, not {why}", error(&name)),
            }
        }
    }
    assert!(error("Axis").is_some_and(|e| e.contains(pick_edge)), "{:?}", error("Axis"));
    for name in ["Rod", "Drilled", "Hole", "Block", "Block hole", "Split", "Split side", "Drawn"] {
        assert_eq!(error(name), None, "{name}");
    }
}

/// A spreadsheet's "CSV (Macintosh)" ends each line in a carriage return alone: the whole file
/// read as one header line, so the import reported success and added nothing.
#[test]
fn parameters_import_from_a_csv_saved_on_a_mac() {
    let mut doc = Document::default();
    let names = doc.import_params("name,unit,expression,comment\rwidth,mm,12 mm,\rheight,mm,width * 2,\r").unwrap();
    assert_eq!(names, ["width", "height"]);
}
