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

/// ISO 7093-1 and ISO 7094 washers and DIN 6334 coupling nuts stand beside their neighbours, are
/// found by their standards' names, and hold the standards' figures, those of the large sizes too
/// (GOST 6958-78 has smaller holes there, and tables on the web give M33 another thickness).
#[test]
fn large_washers_and_coupling_nuts_are_listed_by_their_standards() {
    let all = run(&mut crate::session(), "parts.library", json!({}));
    let ids: Vec<&str> = all["families"].as_array().map(|a| a.iter().filter_map(|f| f["family"].as_str()).collect()).unwrap_or_default();
    for order in [["hex_nut", "hex_nut_thin", "coupling_nut"], ["washer_narrow", "washer_large", "washer_extra_large"]] {
        assert!(ids.windows(3).any(|w| w == order), "{order:?} in {ids:?}");
    }
    for (family, names, standard, first, last, count) in [
        ("washer_large", &["iso_7093", "din_9021", "Fender_Washer"][..], "ISO 7093-1 / DIN 9021", "M3", "M36", 18),
        ("washer_extra_large", &["ISO_7094"][..], "ISO 7094", "M5", "M36", 15),
        ("coupling_nut", &["din_6334"][..], "DIN 6334", "M6", "M36", 12),
    ] {
        for asked in names.iter().chain([&family]) {
            let l = run(&mut crate::session(), "parts.library", json!({"family": asked}));
            let sizes: Vec<&str> = l["sizes"].as_array().map(|a| a.iter().filter_map(|x| x["size"].as_str()).collect()).unwrap_or_default();
            assert_eq!(
                (l["family"].as_str(), l["standard"].as_str(), l["system"].as_str()),
                (Some(family), Some(standard), Some("metric")),
                "{asked}"
            );
            assert_eq!((sizes.first().copied(), sizes.last().copied(), sizes.len()), (Some(first), Some(last), count), "{asked}");
            assert!(l["lengths"].as_array().is_none_or(Vec::is_empty), "{asked}: {l}");
        }
    }
    let row = |family: &str, size: &str, keys: [&str; 3]| {
        let l = run(&mut crate::session(), "parts.library", json!({"family": family}));
        let row = l["sizes"].as_array().and_then(|a| a.iter().find(|x| x["size"] == size)).cloned().unwrap_or_default();
        keys.map(|k| row[k].as_f64().unwrap_or_default())
    };
    for (family, size, figures) in [
        ("washer_large", "M5", [5.3, 15.0, 1.0]),
        ("washer_large", "M6", [6.4, 18.0, 1.6]),
        ("washer_large", "M20", [21.0, 60.0, 4.0]),
        ("washer_large", "M27", [30.0, 85.0, 6.0]),
        ("washer_large", "M33", [36.0, 105.0, 6.0]),
        ("washer_large", "M36", [39.0, 110.0, 8.0]),
        ("washer_extra_large", "M5", [5.5, 18.0, 2.0]),
        ("washer_extra_large", "M12", [13.5, 44.0, 4.0]),
        ("washer_extra_large", "M33", [36.0, 115.0, 8.0]),
    ] {
        assert_eq!(row(family, size, ["inner", "outer", "thickness"]), figures, "{family} {size}");
    }
    for (size, figures) in [("M6", [1.0, 10.0, 18.0]), ("M10", [1.5, 17.0, 30.0]), ("M22", [2.5, 32.0, 66.0]), ("M36", [4.0, 55.0, 108.0])] {
        assert_eq!(row("coupling_nut", size, ["pitch", "across_flats", "height"]), figures, "{size}");
    }
}

/// Every size of the three families is built at the size its row lists, with its name and part
/// number, and is resized; a size its standard does not have is refused.
#[test]
fn large_washers_and_coupling_nuts_are_built_in_every_size() {
    for (family, name, number) in [
        ("washer_large", "Large Washer", "ISO 7093-1"),
        ("washer_extra_large", "Extra Large Washer", "ISO 7094"),
        ("coupling_nut", "Coupling Nut", "DIN 6334"),
    ] {
        let l = run(&mut crate::session(), "parts.library", json!({"family": family}));
        for row in l["sizes"].as_array().unwrap() {
            let size = row["size"].as_str().unwrap();
            let mut s = crate::session();
            let out = run(&mut s, "parts.insert", json!({"family": family, "size": size}));
            let named = format!("{name} {size}");
            assert_eq!(out["name"], named, "{out}");
            assert_eq!(part_number(&s, &out["component"]), Some(format!("{number} {size}")));
            let (lo, hi) = bounds(&s, &named);
            let (across, height) = if family == "coupling_nut" {
                (row["across_flats"].as_f64().unwrap() * 2.0 / 3.0_f64.sqrt(), row["height"].as_f64().unwrap())
            } else {
                (row["outer"].as_f64().unwrap(), row["thickness"].as_f64().unwrap())
            };
            let w = (hi[0] - lo[0]).max(hi[1] - lo[1]);
            assert!((w - across).abs() < 1e-6 && lo[2].abs() < 1e-6 && (hi[2] - height).abs() < 1e-6, "{named}: {lo:?} {hi:?}");
            let threaded = s.model.state().threads.iter().any(|t| t.designation == size);
            assert_eq!(threaded, family == "coupling_nut", "{named}");
        }
        // Resized, it is the other size of the same family, fully defined.
        let mut s = crate::session();
        let part = run(&mut s, "parts.insert", json!({"family": family, "size": "M6"}));
        let r = run(&mut s, "parts.resize", json!({"component": part["component"], "size": "M8"}));
        assert_eq!(r["name"], format!("{name} M8"), "{r}");
        assert_eq!(part_number(&s, &r["component"]), Some(format!("{number} M8")));
        assert!(s.model.state().sketches.iter().all(|k| k.report.fully_constrained()), "{family}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{family}");
        for size in ["M2", "M7", "M42"] {
            let e = crate::session().execute("parts.insert", &json!({"family": family, "size": size})).unwrap_err().to_string();
            assert!(e.contains(size), "{family} {size}: {e}");
        }
    }
    // The washers get wider from series to series, over the same M6 screw.
    let outer = |family: &str| {
        let mut s = crate::session();
        let out = run(&mut s, "parts.insert", json!({"family": family, "size": "M6"}));
        let (lo, hi) = bounds(&s, out["name"].as_str().unwrap());
        (hi[0] - lo[0]).round()
    };
    assert_eq!(["washer_narrow", "washer", "washer_large", "washer_extra_large"].map(outer), [11.0, 12.0, 18.0, 22.0]);
}

/// A coupling nut's thread runs through its whole height, and it can be cut into the body.
#[test]
fn a_coupling_nut_takes_a_modelled_thread() {
    let volume = |thread: &str| {
        let mut s = crate::session();
        let out = run(&mut s, "parts.insert", json!({"family": "coupling_nut", "size": "M6", "thread": thread}));
        assert_eq!(out["thread"], thread, "{out}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{thread}");
        s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum::<f64>()
    };
    let (plain, cut) = (volume("cosmetic"), volume("modeled"));
    assert!(plain > 0.0 && cut > 0.0 && (plain - cut).abs() > 1.0, "{plain} {cut}");
}

/// Two bodies in one place, with holes of the same width on one axis: a clearance hole for M6, 0.2 mm
/// wider, in the upper one and an M8 tap drill in the lower. A nut picked by the centre of the lower
/// hole's rim, with a bolt in it, takes its size from that hole, though the other's wall is there too.
#[test]
fn a_nut_picked_by_the_centre_of_one_of_two_holes_on_an_axis_is_sized_by_that_one() {
    let mut s = crate::session();
    for (name, height) in [("Upper", 12), ("Lower", 6)] {
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": height, "body_name": name, "operation": "new_body"}),
        );
        let mut hole = json!({"position": [20, 20, height], "direction": [0, 0, -1], "targets": [name]});
        if name == "Upper" {
            hole["clearance"] = json!("M6");
            hole["allowance"] = json!(0.2);
        } else {
            hole["diameter"] = json!(6.8);
        }
        run(&mut s, "solid.hole", hole);
    }
    run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M6", "length": 30, "at": [[20, 20, 12]]}));
    let nut = run(&mut s, "parts.insert", json!({"family": "hex_nut", "at": [[20, 20, 6]]}));
    assert_eq!(nut["size"], "M8", "{nut}");
}

/// A nut for a hole that already holds its bolt, picked by the centre of the hole's far rim: the part
/// nearest that point is the bolt, and the nut was refused with "no cylindrical face there". It sits
/// under the plate as with the rim picked, on the narrow bore's rim in a counterbored hole, and a pick
/// beside the axis is still refused.
#[test]
fn a_nut_picked_by_the_centre_of_a_hole_with_its_bolt_sits_under_the_plate() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Plate", "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 120, "width": 40, "height": 12, "body_name": "Block"}));
    for x in [12, 52] {
        run(&mut s, "solid.hole", json!({"position": [x, 12, 12], "direction": [0, 0, -1], "diameter": 8.4}));
    }
    // from below, so that the wide bore is on the nut's side: its floor is 4 mm up
    run(&mut s, "solid.cylinder", json!({"base": [52, 12, 0], "radius": 10, "height": 4, "operation": "cut"}));
    let bolt = |at: Value| json!({"family": "hex_bolt", "size": "M8", "length": 30, "at": [at]});
    run(&mut s, "component.activate", json!({"component": 0}));
    for x in [12, 52] {
        run(&mut s, "parts.insert", bolt(json!([x, 12, 12])));
    }
    // 1 mm beside the axis, inside the shank: no hole is centred there
    let beside = json!({"family": "hex_nut", "size": "M8", "at": [[13, 12, 0]]});
    let refused = s.execute("parts.insert", &beside).map_err(|e| e.to_string());
    assert!(refused.as_ref().is_err_and(|e| e.contains("no cylindrical face there")), "{refused:?}");
    // An M8 hex nut is 6.8 mm high (ISO 4032), below the rim it is picked at.
    for (name, x, rim) in [("Plain", 12.0, 0.0), ("Stepped", 52.0, 4.0)] {
        // no size: the hole gives it, as it does by its rim
        let nut = run(&mut s, "parts.insert", json!({"family": "hex_nut", "at": [[x, 12.0, rim]], "name": name}));
        assert_eq!(nut["size"], "M8", "{name}");
        let (lo, hi) = bounds(&s, name);
        assert!((hi[2] - rim).abs() < 1e-3 && (lo[2] - (rim - 6.8)).abs() < 1e-3, "{name}: {lo:?} to {hi:?}");
        assert!((lo[0] + hi[0] - 2.0 * x).abs() < 1e-3 && (lo[1] + hi[1] - 24.0).abs() < 1e-3, "{name}: {lo:?} to {hi:?}");
        run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": "M8", "at": [[x + 4.2, 12.0, rim]], "name": format!("{name} by its rim")}));
        let by_rim = bounds(&s, &format!("{name} by its rim"));
        assert!([lo, hi].iter().flatten().zip([by_rim.0, by_rim.1].iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-3), "{name}: {by_rim:?}");
    }
}

/// An M4 bolt's shank has a radius of 2 mm, the longest step the search for a hole takes from the
/// point, so a nut picked by the centre of the hole's far rim took the bolt for the hole: it sat at
/// an end of the bolt, as M3 where no size was given. It sits under the plate, as with the rim picked,
/// also where the point is a little beside the axis.
#[test]
fn an_m4_nut_picked_by_the_centre_of_a_hole_with_its_bolt_sits_under_the_plate() {
    for (thick, length) in [(6.0, 16), (9.0, 25), (25.0, 40)] {
        let mut s = crate::session();
        run(&mut s, "component.create", json!({"name": "Rail", "grounded": false}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 26, "height": thick, "body_name": "Block"}));
        for x in [17, 30, 43] {
            run(&mut s, "solid.hole", json!({"position": [x, 11, thick], "direction": [0, 0, -1], "diameter": 4.5}));
        }
        run(&mut s, "component.activate", json!({"component": 0}));
        for x in [17.0, 30.0, 43.0] {
            run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M4", "length": length, "at": [[x + 2.25, 11.0, thick]]}));
        }
        // An M4 hex nut is 3.2 mm high (ISO 4032).
        for (name, x, off, size) in [("Unsized", 17.0, 0.0, None), ("Sized", 43.0, 0.0, Some("M4")), ("Beside", 30.0, 0.05, None)] {
            let nut = |at: Value, name: &str| json!({"family": "hex_nut", "size": size, "at": [at], "name": name});
            let inserted = run(&mut s, "parts.insert", nut(json!([x + off, 11.0, 0.0]), name));
            assert_eq!(inserted["size"], "M4", "{thick} mm, {name}");
            let (lo, hi) = bounds(&s, name);
            assert!(hi[2].abs() < 1e-3 && (lo[2] + 3.2).abs() < 1e-3, "{thick} mm, {name}: {lo:?} to {hi:?}");
            assert!((lo[0] + hi[0] - 2.0 * x).abs() < 1e-3 && (lo[1] + hi[1] - 22.0).abs() < 1e-3, "{thick} mm, {name}: {lo:?} to {hi:?}");
        }
    }
}

/// A pick beside a shaft still seats the part on the shaft. Only a pick deep inside it does not.
#[test]
fn a_pick_beside_a_shaft_still_finds_the_shaft() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 2, "height": 20, "body_name": "Shaft"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let washer = |x: f64| json!({"family": "washer", "size": "M4", "at": [[x, 0.0, 15.0]]});
    run(&mut s, "parts.insert", washer(2.5));
    let refused = s.execute("parts.insert", &washer(0.0)).map_err(|e| e.to_string());
    assert!(refused.as_ref().is_err_and(|e| e.contains("no cylindrical face there")), "{refused:?}");
}

/// The hexalobular (Torx) screws of ISO 14579, ISO 14583 and ISO 14581 stand together after the
/// cross recess pan head, are found by their standards' names, and hold the standards' figures.
#[test]
fn hexalobular_screws_are_listed_by_their_standards() {
    let all = run(&mut crate::session(), "parts.library", json!({}));
    let ids: Vec<&str> = all["families"].as_array().map(|a| a.iter().filter_map(|f| f["family"].as_str()).collect()).unwrap_or_default();
    let order = ["pan_head_screw", "socket_head_cap_screw_hexalobular", "pan_head_screw_hexalobular", "countersunk_screw_hexalobular"];
    assert!(ids.windows(4).any(|w| w == order), "{ids:?}");
    for (family, names, standard, last, count) in [
        ("socket_head_cap_screw_hexalobular", ["ISO_14579", "torx_socket_head_cap_screw"], "ISO 14579", "M20", 13),
        ("pan_head_screw_hexalobular", ["iso_14583", "Torx_Pan_Head_Screw"], "ISO 14583", "M10", 9),
        ("countersunk_screw_hexalobular", ["iso_14581", "torx_countersunk_screw"], "ISO 14581", "M10", 9),
    ] {
        for asked in names.iter().chain([&family]) {
            let l = run(&mut crate::session(), "parts.library", json!({"family": asked}));
            let sizes: Vec<&str> = l["sizes"].as_array().map(|a| a.iter().filter_map(|x| x["size"].as_str()).collect()).unwrap_or_default();
            assert_eq!((l["family"].as_str(), l["standard"].as_str()), (Some(family), Some(standard)), "{asked}");
            assert_eq!((sizes.first().copied(), sizes.last().copied(), sizes.len()), (Some("M2"), Some(last), count), "{asked}");
        }
    }
    for (family, size, head, drive, depth) in [
        ("socket_head_cap_screw_hexalobular", "M3", [5.5, 3.0], "T10", 1.01),
        ("socket_head_cap_screw_hexalobular", "M8", [13.0, 8.0], "T45", 2.92),
        ("socket_head_cap_screw_hexalobular", "M20", [30.0, 20.0], "T90", 8.69),
        ("pan_head_screw_hexalobular", "M3.5", [7.0, 2.6], "T15", 1.07),
        ("pan_head_screw_hexalobular", "M10", [20.0, 7.5], "T50", 3.62),
        ("countersunk_screw_hexalobular", "M4", [9.4, 2.7], "T20", 1.14),
        ("countersunk_screw_hexalobular", "M6", [12.6, 3.3], "T30", 1.39),
    ] {
        let l = run(&mut crate::session(), "parts.library", json!({"family": family}));
        let row = l["sizes"].as_array().and_then(|a| a.iter().find(|x| x["size"] == size)).cloned().unwrap_or_default();
        assert_eq!(["head_diameter", "head_height"].map(|k| row[k].as_f64().unwrap_or_default()), head, "{family} {size}");
        assert_eq!((row["drive"].as_str(), row["socket_depth"].as_f64()), (Some(drive), Some(depth)), "{family} {size}");
    }
}

/// Every size of the three families is built at its table's head, with its thread, name and part
/// number, and is resized. The volumes are worked out from the standards' dimensions, not from this
/// code: the shank with its tip chamfer and the head, less the socket, whose outline (a lobe of
/// radius Re on every 60°, tangent to the curves between them) is integrated by angle.
#[test]
fn hexalobular_screws_are_built_in_every_size() {
    let volume = |s: &Session| s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum::<f64>();
    for (family, name, number, volumes) in [
        ("socket_head_cap_screw_hexalobular", "Torx SHCS", "ISO 14579", [("M3", 10.0, 136.7331), ("M6", 20.0, 995.7009)]),
        ("pan_head_screw_hexalobular", "Torx Pan Head", "ISO 14583", [("M3", 10.0, 115.0001), ("M6", 20.0, 940.7850)]),
        ("countersunk_screw_hexalobular", "Torx CSK", "ISO 14581", [("M3", 10.0, 84.6926), ("M6", 20.0, 678.1315)]),
    ] {
        let countersunk = family == "countersunk_screw_hexalobular";
        let l = run(&mut crate::session(), "parts.library", json!({"family": family}));
        for row in l["sizes"].as_array().unwrap() {
            let size = row["size"].as_str().unwrap();
            let mut s = crate::session();
            let out = run(&mut s, "parts.insert", json!({"family": family, "size": size, "length": 30}));
            let named = format!("{name} {size}x30");
            assert_eq!(out["name"], named, "{out}");
            assert_eq!(part_number(&s, &out["component"]), Some(format!("{number} {size}x30")));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{named}");
            let (lo, hi) = bounds(&s, &named);
            let (dk, k) = (row["head_diameter"].as_f64().unwrap(), row["head_height"].as_f64().unwrap());
            assert!((hi[0] - lo[0] - dk).abs() < 1e-6 && (lo[2] + 30.0).abs() < 1e-6, "{named}: {lo:?} {hi:?}");
            // A pan head's crown is open at the top, where the socket takes its highest point off.
            let top = if countersunk { 0.0 } else { k };
            let below = if family == "pan_head_screw_hexalobular" { 0.2 * k } else { 1e-6 };
            assert!(hi[2] < top + 1e-6 && hi[2] > top - below, "{named}: {hi:?}");
            assert!(s.model.state().threads.iter().any(|t| t.designation == size), "{named}");
        }
        for (size, len, expected) in volumes {
            let mut s = crate::session();
            run(&mut s, "parts.insert", json!({"family": family, "size": size, "length": len}));
            let got = volume(&s);
            assert!((got - expected).abs() < 1e-2, "{family} {size}x{len}: {got} against {expected}");
        }
        let mut s = crate::session();
        let part = run(&mut s, "parts.insert", json!({"family": family, "size": "M6", "length": 20}));
        let r = run(&mut s, "parts.resize", json!({"component": part["component"], "size": "M8"}));
        assert_eq!(r["name"], format!("{name} M8x20"), "{r}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{family}");
        for size in ["M1.6", "M7", "M24"] {
            let e = crate::session().execute("parts.insert", &json!({"family": family, "size": size})).unwrap_err().to_string();
            assert!(e.contains(size), "{family} {size}: {e}");
        }
    }
    let e = crate::session().execute("parts.insert", &json!({"family": "iso_14581", "size": "M6", "length": 3})).unwrap_err().to_string();
    assert!(e.contains("counts its head"), "{e}");
}

/// The thread of a hexalobular screw can be cut into its body, and in a hole the screw takes the
/// size the hole was made for.
#[test]
fn a_hexalobular_screw_takes_a_modelled_thread_and_a_holes_size() {
    for family in ["socket_head_cap_screw_hexalobular", "pan_head_screw_hexalobular", "countersunk_screw_hexalobular"] {
        let mut s = crate::session();
        let out = run(&mut s, "parts.insert", json!({"family": family, "size": "M4", "length": 10, "thread": "modeled"}));
        assert_eq!(out["thread"], "modeled", "{out}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{family}");
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10}));
        run(&mut s, "solid.hole", json!({"position": [15, 15, 10], "direction": [0, 0, -1], "diameter": 5.5}));
        let out = run(&mut s, "parts.insert", json!({"family": family, "length": 20, "at": [17.75, 15, 10]}));
        assert!(out["name"].as_str().is_some_and(|n| n.ends_with("M5x20")), "{out}");
    }
}
