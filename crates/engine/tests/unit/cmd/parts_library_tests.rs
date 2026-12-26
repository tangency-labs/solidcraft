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
