//! The standard parts library's families: what `parts.library` lists of a family, and the part
//! `parts.insert` and `parts.resize` build from its table.

use serde_json::{Value, json};
use solidcraft_geom::MeshGeom;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The world bounds `(min, max)` of the bodies of the component named `name`.
fn bounds(s: &Session, name: &str) -> ([f64; 3], [f64; 3]) {
    let world = s.world_state().unwrap();
    let comp = s.doc.components.iter().find(|c| c.name == name).map(|c| c.id).unwrap();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for b in world.bodies.iter().filter(|b| s.doc.model_body_component(b) == comp) {
        let bb = b.mesh().bounds();
        for (i, (min, max)) in [(bb.min.x, bb.max.x), (bb.min.y, bb.max.y), (bb.min.z, bb.max.z)].into_iter().enumerate() {
            lo[i] = lo[i].min(min);
            hi[i] = hi[i].max(max);
        }
    }
    (lo, hi)
}

/// The part number a standard part's component was given.
fn part_number(s: &Session, component: &Value) -> Option<String> {
    let comp = component.as_u64()?;
    s.doc.components.iter().find(|c| c.id == comp).and_then(|c| c.metadata.text(solidcraft_doc::metadata::PART_NUMBER)).map(str::to_string)
}

/// ISO 4035 thin hex nuts (jam nuts) and ISO 2338 unhardened parallel pins are ISO families of
/// their own, listed beside the ISO hex nut and the ISO 8734 (hardened) pin: only their GOST
/// counterparts were in the library.
#[test]
fn iso_thin_nuts_and_unhardened_parallel_pins_follow_their_tables() {
    let all = run(&mut crate::session(), "parts.library", json!({}));
    let ids: Vec<&str> = all["families"].as_array().map(|a| a.iter().filter_map(|f| f["family"].as_str()).collect()).unwrap_or_default();
    let at = |id: &str| ids.iter().position(|f| *f == id);
    assert!(at("hex_nut_thin").is_some_and(|i| Some(i) == at("hex_nut").map(|n| n + 1)), "{ids:?}");
    assert!(at("parallel_pin_unhardened").is_some_and(|i| Some(i) == at("dowel_pin").map(|n| n + 1)), "{ids:?}");
    // Their standard, sizes and lengths, asked for by their standards' names.
    for (family, asked, standard, sizes, lengths) in [
        ("hex_nut_thin", "iso_4035", "ISO 4035", ("M3", "M36", 17), None),
        ("parallel_pin_unhardened", "ISO_2338", "ISO 2338", ("0.6", "50", 20), Some((2.0, 200.0, 37))),
    ] {
        let l = run(&mut crate::session(), "parts.library", json!({"family": asked}));
        let listed: Vec<&str> = l["sizes"].as_array().map(|a| a.iter().filter_map(|x| x["size"].as_str()).collect()).unwrap_or_default();
        let ladder: Vec<f64> = l["lengths"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        assert_eq!((l["family"].as_str(), l["standard"].as_str(), l["system"].as_str()), (Some(family), Some(standard), Some("metric")), "{l}");
        assert_eq!((listed.first().copied(), listed.last().copied(), listed.len()), (Some(sizes.0), Some(sizes.1), sizes.2), "{family}");
        assert_eq!(ladder.first().zip(ladder.last()).map(|(a, b)| (*a, *b, ladder.len())), lengths, "{family}");
        let expected_materials =
            if family == "parallel_pin_unhardened" { vec!["Steel", "A1", "A4"] } else { vec!["8.8", "10.9", "12.9", "A2", "A4", "Aluminium"] };
        let got_materials: Vec<&str> = l["materials"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        assert_eq!(got_materials, expected_materials, "{family}: {l}");
    }
    let nuts = run(&mut crate::session(), "parts.library", json!({"family": "hex_nut_thin"}));
    let m6 = nuts["sizes"].as_array().and_then(|a| a.iter().find(|x| x["size"] == "M6")).cloned().unwrap_or_default();
    assert_eq!(
        (m6["d"].as_f64(), m6["pitch"].as_f64(), m6["across_flats"].as_f64(), m6["height"].as_f64()),
        (Some(6.0), Some(1.0), Some(10.0), Some(3.2)),
        "{m6}"
    );
    // An M6 thin nut: 10 across flats and 3.2 high, with its cosmetic M6 thread. Resized, an M8
    // one: 13 across flats and 4 high.
    let across_corners = |af: f64| 2.0 * af / 3.0_f64.sqrt();
    let mut n = crate::session();
    let out = run(&mut n, "parts.insert", json!({"family": "hex_nut_thin", "size": "M6"}));
    assert_eq!((out["name"].as_str(), out["thread"].as_str()), (Some("Thin Hex Nut M6"), Some("cosmetic")), "{out}");
    assert_eq!(part_number(&n, &out["component"]).as_deref(), Some("ISO 4035 M6"));
    assert!(n.model.state().threads.iter().any(|t| t.designation == "M6"), "{:?}", n.model.state().threads);
    let (lo, hi) = bounds(&n, "Thin Hex Nut M6");
    let (w, h) = ((hi[0] - lo[0]).max(hi[1] - lo[1]), hi[2] - lo[2]);
    assert!((w - across_corners(10.0)).abs() < 1e-6 && (h - 3.2).abs() < 1e-6 && lo[2].abs() < 1e-6, "{lo:?} {hi:?}");
    let r = run(&mut n, "parts.resize", json!({"component": out["component"], "size": "M8"}));
    assert_eq!(r["name"], "Thin Hex Nut M8", "{r}");
    assert_eq!(part_number(&n, &r["component"]).as_deref(), Some("ISO 4035 M8"));
    let (lo, hi) = bounds(&n, "Thin Hex Nut M8");
    let (w, h) = ((hi[0] - lo[0]).max(hi[1] - lo[1]), hi[2] - lo[2]);
    assert!((w - across_corners(13.0)).abs() < 1e-6 && (h - 4.0).abs() < 1e-6, "{lo:?} {hi:?}");
    // A 2 x 10 pin: a rod of Ø2 under the seating plane. Left out, the length is the standard's
    // first at or above 4 d.
    let mut p = crate::session();
    let out = run(&mut p, "parts.insert", json!({"family": "parallel_pin_unhardened", "size": "2", "length": 10}));
    assert_eq!(out["name"], "Dowel Pin 2x10", "{out}");
    assert_eq!(part_number(&p, &out["component"]).as_deref(), Some("ISO 2338 2x10"));
    let (lo, hi) = bounds(&p, "Dowel Pin 2x10");
    assert!((hi[0] - lo[0] - 2.0).abs() < 1e-6 && (lo[2] + 10.0).abs() < 1e-6 && hi[2].abs() < 1e-6, "{lo:?} {hi:?}");
    let default = run(&mut crate::session(), "parts.insert", json!({"family": "parallel_pin_unhardened", "size": "2"}));
    assert_eq!(default["name"], "Dowel Pin 2x8", "{default}");
    // Built and resized, every sketch is fully defined and every feature builds.
    for (family, size, resized) in [("hex_nut_thin", "M6", "M8"), ("parallel_pin_unhardened", "6", "8")] {
        let mut s = crate::session();
        let part = run(&mut s, "parts.insert", json!({"family": family, "size": size}));
        for step in ["inserted", "resized"] {
            let st = s.model.state();
            let free: Vec<_> =
                st.sketches.iter().filter(|k| k.report.dof != 0 || !k.report.fully_constrained()).map(|k| (&k.name, k.report.dof)).collect();
            assert!(!st.sketches.is_empty() && free.is_empty(), "{family} {step}: {free:?}");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{family} {step}");
            run(&mut s, "parts.resize", json!({"component": part["component"], "size": resized}));
        }
    }
    // Sizes the tables do not have are refused.
    for (family, size) in [("hex_nut_thin", "M2"), ("hex_nut_thin", "M3.5"), ("hex_nut_thin", "M42"), ("parallel_pin_unhardened", "7")] {
        assert!(crate::session().execute("parts.insert", &json!({"family": family, "size": size})).is_err(), "{family} {size}");
    }
}

#[test]
fn unhardened_parallel_pin_canonicalizes_size_aliases_on_insert_and_resize() {
    for raw_size in ["2.0", "Ø2", " 2 ", " Ø2", "⌀2", " ⌀2"] {
        let mut s = crate::session();
        let inserted = run(&mut s, "parts.insert", json!({"family": "parallel_pin_unhardened", "size": raw_size, "length": 10}));
        assert_eq!(inserted["name"], "Dowel Pin 2x10", "raw_size={raw_size}: {inserted}");
        assert_eq!(part_number(&s, &inserted["component"]).as_deref(), Some("ISO 2338 2x10"));
        run(&mut s, "parts.resize", json!({"component": inserted["component"], "size": "2"}));
        let listed = run(&mut s, "component.list", json!({}));
        let renamed = listed["components"].as_array().unwrap().iter().find(|c| c["id"] == inserted["component"]).unwrap();
        assert_eq!(renamed["name"], "Dowel Pin 2x10", "resize from {raw_size} to 2 must preserve length 10");
        assert_eq!(part_number(&s, &inserted["component"]).as_deref(), Some("ISO 2338 2x10"));
    }
}

/// #42887: screws inserted while a sub-assembly that was moved and turned after it was built is the
/// active component (an aligned one, in the report) stood away from their holes by that placement
/// once more: the seat took the screw to stand at the design's origin, while a new part stands where
/// the component it is made in does. The holes' rims are at (110, 30, 2) and (110, 50, -38), facing
/// +X; an M5 x 16 cap screw reaches 16 mm into the hole and its head stands 5 mm out, 8.5 mm wide.
/// The screw is where it is when it is inserted at the root, whichever component it goes into, by
/// `parent` too, with its head on either side, on a flat face and in the hole, and goes with the
/// sub-assembly from then on.
#[test]
fn a_screw_inserted_into_a_moved_and_turned_sub_assembly_seats_in_its_hole() {
    let near = |a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3]), within: f64| {
        a.0.iter().chain(&a.1).zip(b.0.iter().chain(&b.1)).all(|(x, y)| (x - y).abs() < within)
    };
    let mut s = crate::session();
    let mut made = Vec::new();
    for name in ["Axis", "Sub", "Plate"] {
        let r = run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        made.push((r["component"].clone(), r["occurrence"].clone()));
    }
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "body_name": "Block"}));
    for at in [[10, 10, 10], [50, 30, 10]] {
        run(&mut s, "solid.hole", json!({"position": at, "direction": [0, 0, -1], "diameter": 5.5}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    let (axis, sub) = (made[0].1.clone(), made[1].1.clone());
    run(&mut s, "occurrence.move", json!({"occurrence": axis, "translate": [0, 0, 7], "space": "world"}));
    run(&mut s, "occurrence.move", json!({"occurrence": sub, "axis": [0, 1, 0], "angle": "90 deg", "origin": [0, 0, 7], "space": "world"}));
    run(&mut s, "occurrence.move", json!({"occurrence": sub, "translate": [100, 20, 5], "space": "world"}));

    let holes = json!([[110, 30, 2], [110, 50, -38]]);
    let cap = json!({"family": "socket_head_cap_screw", "size": "M5", "length": 16, "at": holes});
    let seated = ([94.0, 25.75, -42.25], [115.0, 54.25, 6.25]);
    let kinds = [
        ("Cap", cap.clone()),
        ("Flipped", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 16, "at": holes, "flip": true})),
        ("Countersunk", json!({"family": "countersunk_socket_screw", "size": "M5", "length": 16, "at": holes})),
        ("On the face", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 16, "at": [110, 40, -18]})),
    ];
    for (kind, params) in kinds {
        let mut at_root = None;
        for (into, active, parent) in [
            ("the root", json!(0), None),
            ("the axis", made[0].0.clone(), None),
            ("the sub-assembly", made[1].0.clone(), None),
            ("the sub-assembly by name", json!(0), Some("Sub")),
        ] {
            run(&mut s, "component.activate", json!({"component": active}));
            let name = format!("{kind} in {into}");
            let mut params = params.clone();
            params["name"] = json!(name);
            if let Some(parent) = parent {
                params["parent"] = json!(parent);
            }
            run(&mut s, "parts.insert", params);
            let got = bounds(&s, &name);
            let want = *at_root.get_or_insert(got);
            assert!(near(got, want, 0.05), "{name}: {got:?}, at the root {want:?}");
            if kind == "Cap" {
                assert!(near(got, seated, 0.1), "{name}: {got:?}, by hand {seated:?}");
            }
            // The next screw finds the holes empty: at a hole's centre, one would seat on the last.
            run(&mut s, "edit.undo", json!({}));
        }
    }
    run(&mut s, "component.activate", json!({"component": made[1].0}));
    let mut kept = cap;
    kept["name"] = json!("Kept");
    run(&mut s, "parts.insert", kept);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": sub, "translate": [0, 0, 100], "space": "world"}));
    let moved = bounds(&s, "Kept");
    let want = ([94.0, 25.75, 57.75], [115.0, 54.25, 106.25]);
    assert!(near(moved, want, 0.1), "moved with the sub-assembly: {moved:?}, by hand {want:?}");
}
