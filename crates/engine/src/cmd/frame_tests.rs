#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;
use cad_values::{Vec2, Vec3};
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::frame::Anchor;
use solidcraft_geom::prelude::*;
use std::f64::consts::PI;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

fn new_sketch() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s
}

/// The areas of the active sketch's profiles, largest first.
fn profile_areas(s: &Session) -> Vec<f64> {
    let id = s.active_sketch.unwrap();
    let mut a: Vec<f64> = s.model.state().sketch(id).unwrap().profiles.iter().map(|p| p.area).collect();
    a.sort_by(|x, y| y.total_cmp(x));
    a
}

#[test]
fn list_gives_every_kind_with_a_working_example() {
    let mut s = Session::default();
    let out = run(&mut s, "frame.profile.list", json!({}));
    let kinds = out["kinds"].as_array().unwrap();
    let ids: Vec<&str> = kinds.iter().filter_map(|k| k["kind"].as_str()).collect();
    assert_eq!(ids, ["bar", "round_bar", "rect_tube", "round_tube", "angle", "channel", "i_beam"]);
    for k in kinds {
        let r = run(&mut s, "frame.profile.properties", json!({"profile": k["example"]}));
        assert!(f(&r["area"]) > 0.0, "{}", k["kind"]);
    }
}

#[test]
fn properties_fill_defaults_and_give_mass_per_metre() {
    let mut s = Session::default();
    let r = run(
        &mut s,
        "frame.profile.properties",
        json!({"profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 0}, "density": 7850}),
    );
    let area = 40.0 * 40.0 - 34.0 * 34.0;
    assert!(rel(f(&r["area"]), area) < 1e-12, "{r}");
    assert!(rel(f(&r["mass_per_m"]), area * 1e-6 * 7850.0) < 1e-12, "{r}");
    assert!(rel(f(&r["ixx"]), (40f64.det_powi(4) - 34f64.det_powi(4)) / 12.0) < 1e-12, "{r}");
    let r = run(&mut s, "frame.profile.properties", json!({"profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}}));
    assert_eq!(r["profile"]["outer_radius"], json!(6.0), "{r}");
    assert!(r.get("mass_per_m").is_none(), "{r}");
}

#[test]
fn bad_profiles_are_refused_with_the_reason() {
    let mut s = new_sketch();
    for (p, why) in [
        (json!({}), "`profile` is required"),
        (json!({"profile": {"kind": "hexagon"}}), "`profile`"),
        (json!({"profile": {"kind": "rect_tube", "width": 10, "height": 10, "wall": 5}}), "wall"),
        (json!({"profile": {"kind": "round_bar", "diameter": -1}}), "diameter"),
        (json!({"profile": {"kind": "round_bar", "diameter": 10}, "density": -1}), "density"),
        (json!({"profile": {"kind": "round_bar", "diameter": 10}, "density": "steel"}), "density"),
    ] {
        let err = s.execute("frame.profile.properties", &p).unwrap_err().to_string();
        assert!(err.contains(why), "{p}: {err}");
    }
    for p in [
        json!({"profile": {"kind": "round_bar", "diameter": 10}, "at": [1e300, 0]}),
        json!({"profile": {"kind": "round_bar", "diameter": 10}, "at": "here"}),
        json!({"profile": {"kind": "round_bar", "diameter": 10}, "anchor": "middle"}),
        json!({"profile": {"kind": "round_bar", "diameter": 10}, "angle": "a lot"}),
        json!({"profile": {"kind": "round_bar", "diameter": 10}, "fixed": 3}),
    ] {
        assert!(s.execute("frame.profile.insert", &p).is_err(), "{p} is refused");
    }
    // Nothing was drawn.
    assert!(profile_areas(&s).is_empty());
}

#[test]
fn insert_needs_a_sketch() {
    let mut s = Session::default();
    assert!(s.execute("frame.profile.insert", &json!({"profile": {"kind": "round_bar", "diameter": 10}})).is_err());
}

#[test]
fn inserted_tube_is_one_profile_with_its_hole() {
    let mut s = new_sketch();
    let r = run(&mut s, "frame.profile.insert", json!({"profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}}));
    let area = f(&r["section"]["area"]);
    // Outer radius 6, inner radius 3.
    let want = (1600.0 - (4.0 - PI) * 36.0) - (34.0 * 34.0 - (4.0 - PI) * 9.0);
    assert!(rel(area, want) < 1e-12, "{r}");
    // Four lines and four arcs outside, the same inside.
    assert_eq!(r["created"]["curves"].as_array().unwrap().len(), 16, "{r}");
    // The sketch has the wall and, as a region of its own, the inside.
    let areas = profile_areas(&s);
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!(areas.iter().any(|a| rel(*a, want) < 1e-9), "the wall is the tube's section: {areas:?}");
}

#[test]
fn inserted_channel_extrudes_to_its_area_times_length() {
    let mut s = new_sketch();
    let r = run(
        &mut s,
        "frame.profile.insert",
        json!({"profile": {"kind": "channel", "height": 60, "width": 45, "web": 5, "flange": 6}, "at": [100, 50], "anchor": "bottom_left"}),
    );
    let area = f(&r["section"]["area"]);
    let areas = profile_areas(&s);
    assert!(areas.iter().any(|a| rel(*a, area) < 1e-9), "{areas:?} vs {area}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 500, "profiles": [{"point": [101.5, 51.5]}]}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let v = f(&m["total"]["volume_mm3"]);
    // The kernel measures arcs through their facets: within 1e-4.
    assert!(rel(v, area * 500.0) < 1e-4, "volume {v} vs {}", area * 500.0);
    // The bottom-left corner sits on (100, 50): the body spans 100…145 and 50…110.
    let bb = &m["bodies"][0]["bbox"];
    let near = |v: &Value, want: f64| (f(v) - want).abs() < 1e-6;
    assert!(near(&bb["min"][0], 100.0) && near(&bb["min"][1], 50.0) && near(&bb["max"][0], 145.0) && near(&bb["max"][1], 110.0), "{bb}");
}

#[test]
fn inserted_profile_turns_about_its_anchor_and_stays_fixed() {
    let mut s = new_sketch();
    let r = run(
        &mut s,
        "frame.profile.insert",
        json!({"profile": {"kind": "angle", "width": 60, "height": 40, "thickness": 5}, "anchor": "bottom_left", "angle": PI / 2.0}),
    );
    let id = s.active_sketch.unwrap();
    let sk = s.model.state().sketch(id).unwrap().sketch.clone();
    let created: Vec<&str> = r["created"]["curves"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(!created.is_empty());
    for c in sk.curves.iter().filter(|c| created.contains(&c.id.as_str())) {
        assert!(c.fixed, "{} is locked", c.id);
    }
    // Turned a quarter about the heel at the origin: the 60 mm leg runs up the y axis, the 40 mm
    // one along −x.
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in &sk.points {
        lo = [lo[0].min(p.pos.x), lo[1].min(p.pos.y)];
        hi = [hi[0].max(p.pos.x), hi[1].max(p.pos.y)];
    }
    assert!((lo[0] + 40.0).abs() < 1e-9 && hi[0].abs() < 1e-9 && lo[1].abs() < 1e-9 && (hi[1] - 60.0).abs() < 1e-9, "{lo:?} {hi:?}");
    // Unlocked on request.
    let r =
        run(&mut s, "frame.profile.insert", json!({"profile": {"kind": "round_tube", "diameter": 20, "wall": 2}, "at": [200, 0], "fixed": false}));
    assert_eq!(r["created"]["curves"].as_array().unwrap().len(), 2, "two circles: {r}");
    let sk = s.model.state().sketch(id).unwrap().sketch.clone();
    assert!(sk.curves.iter().filter(|c| r["created"]["curves"].as_array().unwrap().contains(&json!(c.id))).all(|c| !c.fixed));
}

#[test]
fn insert_is_one_undo_step() {
    let mut s = new_sketch();
    run(&mut s, "frame.profile.insert", json!({"profile": {"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7}}));
    assert_eq!(profile_areas(&s).len(), 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(profile_areas(&s).is_empty());
}

// ---------------------------------------------------------------------------------------------
// Members

/// How close a measured volume comes: the kernel measures curved faces through their facets.
const MEASURED: f64 = 1e-3;

/// The section area of a 40 × 40 × 3 rectangular tube (outer radius 6, inner 3).
fn tube_area() -> f64 {
    (1600.0 - (4.0 - PI) * 36.0) - (34.0 * 34.0 - (4.0 - PI) * 9.0)
}

fn tube() -> Value {
    json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3})
}

/// A body's name, volume, bounding box and centre of mass.
type Measured = (String, f64, [f64; 3], [f64; 3], [f64; 3]);

fn bodies(s: &mut Session) -> Vec<Measured> {
    let m = run(s, "inspect.measure", json!({}));
    let v3 = |v: &Value| [f(&v[0]), f(&v[1]), f(&v[2])];
    m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            (b["name"].as_str().unwrap().to_string(), f(&b["volume_mm3"]), v3(&b["bbox"]["min"]), v3(&b["bbox"]["max"]), v3(&b["center_of_mass"]))
        })
        .collect()
}

fn total_volume(s: &mut Session) -> f64 {
    bodies(s).iter().map(|b| b.1).sum()
}

fn near3(got: [f64; 3], want: [f64; 3]) -> bool {
    got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6)
}

/// A 600 × 400 rectangle on XY, as the frame sketch `Frame`.
fn rectangle_frame(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]}));
    run(s, "sketch.finish", json!({}));
}

#[test]
fn members_follow_every_line_of_a_rectangle() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let r = run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube()}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 4, "{r}");
    let names: Vec<&str> = bs.iter().map(|b| b.0.as_str()).collect();
    assert_eq!(names, ["Rect Tube 40x40x3", "Rect Tube 40x40x3 (2)", "Rect Tube 40x40x3 (3)", "Rect Tube 40x40x3 (4)"]);
    // Each member is the section run the length of its line: 2 × 600 + 2 × 400.
    let v = total_volume(&mut s);
    assert!(rel(v, tube_area() * 2000.0) < MEASURED, "{v} vs {}", tube_area() * 2000.0);
    // The bottom line runs along +X: the profile is centred on it, square to it.
    assert!(bs.iter().any(|b| near3(b.2, [0.0, -20.0, -20.0]) && near3(b.3, [600.0, 20.0, 20.0])), "{bs:?}");
    // The right line runs along Y at x = 600.
    assert!(bs.iter().any(|b| near3(b.2, [580.0, 0.0, -20.0]) && near3(b.3, [620.0, 400.0, 20.0])), "{bs:?}");
}

/// A member's body name counts characters, as the refusal says: a hundred `ł` (200 bytes) is
/// taken, 129 characters are not.
#[test]
fn member_body_names_count_characters_not_bytes() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let long = "ł".repeat(100);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "body_name": long}));
    assert_eq!(bodies(&mut s)[0].0, long);
    let error = s.execute("frame.member", &json!({"sketch": "Frame", "profile": tube(), "body_name": "ł".repeat(129)})).unwrap_err().to_string();
    assert!(error.contains("1…128 characters"), "{error}");
    // So does each name in `names`.
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "names": {"l1": long}}));
    let error = s.execute("frame.member", &json!({"sketch": "Frame", "profile": tube(), "names": {"l1": "ł".repeat(129)}})).unwrap_err().to_string();
    assert!(error.contains("1…128 characters"), "{error}");
}

#[test]
fn members_are_made_of_a_standard_size_by_name() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": {"size": "RSC 203x89"}}));
    let bs = bodies(&mut s);
    let names: Vec<&str> = bs.iter().map(|b| b.0.as_str()).collect();
    assert_eq!(names, ["RSC 203x89", "RSC 203x89 (2)", "RSC 203x89 (3)", "RSC 203x89 (4)"]);
    // Each member is the size's section, 37.9 cm² in the BS 4 table, the length of its line.
    let props = run(&mut s, "frame.profile.properties", json!({"profile": {"size": "RSC 203x89"}}));
    let area = f(&props["area"]);
    assert!(rel(area, 3790.0) < 0.005, "{props}");
    assert_eq!(props["size"], json!("RSC 203x89"));
    assert_eq!(props["profile"]["flange_slope"], json!(5.0), "{props}");
    let v = total_volume(&mut s);
    assert!(rel(v, area * 2000.0) < MEASURED, "{v} vs {}", area * 2000.0);
    // The bottom line runs along +X: the channel, 88.9 wide and 203.2 deep, is centred on it.
    assert!(bs.iter().any(|b| near3(b.2, [0.0, -44.45, -101.6]) && near3(b.3, [600.0, 44.45, 101.6])), "{bs:?}");
    // The design keeps the size's name and dimensions, and reopens to the same members.
    let saved = s.doc.to_json();
    assert!(saved.contains("RSC 203x89") && saved.contains("5 deg"), "{saved}");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    let after = bodies(&mut reopened);
    assert_eq!(after.iter().map(|b| b.0.as_str()).collect::<Vec<_>>(), names);
    assert!(rel(total_volume(&mut reopened), v) < 1e-9);
    // The reported profile, slope in degrees, is the same section given by its dimensions.
    let again = run(&mut s, "frame.profile.properties", json!({"profile": props["profile"]}));
    assert!(rel(f(&again["area"]), area) < 1e-12 && rel(f(&again["iyy"]), f(&props["iyy"])) < 1e-12, "{again}");
    // In an inch design the size is still in millimetres.
    run(&mut s, "document.units", json!({"units": "in"}));
    let inch = run(&mut s, "frame.profile.properties", json!({"profile": {"size": "SHS 100x100x5"}}));
    assert!((f(&inch["width"]) - 100.0).abs() < 1e-9, "{inch}");
}

#[test]
fn standard_sizes_are_listed_and_refused_with_the_reason() {
    let mut s = Session::default();
    let out = run(&mut s, "frame.profile.list", json!({}));
    let sizes = out["sizes"].as_array().unwrap();
    for family in sizes {
        let names = family["names"].as_array().unwrap();
        assert!(!names.is_empty() && !family["source"].as_str().unwrap_or_default().is_empty(), "{family}");
        // The first and last size of each family make a section of their kind.
        for name in [&names[0], &names[names.len() - 1]] {
            let r = run(&mut s, "frame.profile.properties", json!({"profile": {"size": name}}));
            assert_eq!(r["profile"]["kind"], family["kind"], "{r}");
        }
    }
    let rsc = sizes.iter().find(|f| f["family"] == "RSC").unwrap();
    for name in ["RSC 203x89", "RSC 152x76"] {
        assert!(rsc["names"].as_array().unwrap().contains(&json!(name)), "{rsc}");
    }
    let only = run(&mut s, "frame.profile.list", json!({"family": "SHS"}));
    assert_eq!(only["sizes"].as_array().map(Vec::len), Some(1));
    assert!(s.execute("frame.profile.list", &json!({"family": "XYZ"})).unwrap_err().to_string().contains("`family`"));
    rectangle_frame(&mut s);
    for (profile, why) in [
        (json!({"size": "RSC 203x89", "height": 200}), "brings its own dimensions"),
        (json!({"size": "RSC 999x99"}), "unknown size"),
        (json!({"size": "RSC 203x89", "kind": "rect_tube"}), "is a channel profile"),
    ] {
        let err = s.execute("frame.member", &json!({"sketch": "Frame", "profile": profile})).unwrap_err().to_string();
        assert!(err.contains(why), "{profile}: {err}");
    }
    assert!(bodies(&mut s).is_empty());
}

#[test]
fn members_follow_a_parameter_edit() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "600 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], ["W", 0], ["W", 400], [0, 400]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube()}));
    assert!(rel(total_volume(&mut s), tube_area() * 2000.0) < MEASURED);
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "800 mm"}));
    // The two 600 mm members are 800 mm now.
    let v = total_volume(&mut s);
    assert!(rel(v, tube_area() * 2400.0) < MEASURED, "{v} vs {}", tube_area() * 2400.0);
}

#[test]
fn members_along_3d_sketch_lines() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tower"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 1500], [600, 0, 1500]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Tower", "profile": tube()}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    // The upright: square to Z, the profile's x along world X.
    assert!(bs.iter().any(|b| near3(b.2, [-20.0, -20.0, 0.0]) && near3(b.3, [20.0, 20.0, 1500.0])), "{bs:?}");
    // The rail along X at the top.
    assert!(bs.iter().any(|b| near3(b.2, [0.0, -20.0, 1480.0]) && near3(b.3, [600.0, 20.0, 1520.0])), "{bs:?}");
    let v = total_volume(&mut s);
    assert!(rel(v, tube_area() * 2100.0) < MEASURED, "{v} vs {} {bs:?}", tube_area() * 2100.0);
}

#[test]
fn a_profile_sketch_is_the_section() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tube section"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 17}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Post"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [1000, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    // The material: the ring between the circles (nested loops alternate).
    run(&mut s, "frame.member", json!({"sketch": "Post", "profile_sketch": "Tube section"}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 1);
    assert_eq!(bs[0].0, "Tube section");
    let ring = PI * (400.0 - 289.0) * 1000.0;
    assert!(rel(bs[0].1, ring) < MEASURED, "{} vs {ring}", bs[0].1);
    // Picked: the inner disc alone.
    run(&mut s, "frame.member", json!({"sketch": "Post", "profile_sketch": "Tube section", "profiles": [{"point": [0, 0]}]}));
    // A second feature of the same profile numbers on from the first.
    let disc = bodies(&mut s).into_iter().find(|b| b.0 != "Tube section").unwrap();
    assert_eq!(disc.0, "Tube section (2)");
    assert!(rel(disc.1, PI * 289.0 * 1000.0) < MEASURED, "{disc:?}");
}

#[test]
fn anchor_angle_and_mirror_place_the_profile() {
    let place = |extra: Value| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [1000, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "Rail", "profile": {"kind": "angle", "width": 60, "height": 40, "thickness": 5}, "anchor": "bottom_left"});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        run(&mut s, "frame.member", p);
        bodies(&mut s).remove(0)
    };
    // Along +X the profile's x is world +Y and its y world +Z: the heel on the line, the legs
    // running +Y (60) and +Z (40).
    let plain = place(json!({}));
    assert!(near3(plain.2, [0.0, 0.0, 0.0]) && near3(plain.3, [1000.0, 60.0, 40.0]), "{plain:?}");
    // Turned a quarter: the 60 mm leg up, the 40 mm one toward −Y.
    let b = place(json!({"angle": "90 deg"}));
    assert!(near3(b.2, [0.0, -40.0, 0.0]) && near3(b.3, [1000.0, 0.0, 60.0]), "{b:?}");
    // Mirrored: the same box, the heel at the far side (the mass sits past the middle).
    let m = place(json!({"mirror": true}));
    assert!(near3(m.2, [0.0, 0.0, 0.0]) && near3(m.3, [1000.0, 60.0, 40.0]), "{m:?}");
    assert!(plain.4[1] < 30.0 && m.4[1] > 30.0, "{plain:?} {m:?}");
}

/// A part drawn with Y up (as parts read from other CAD often are) gives its members `up: "Y"`:
/// they stand as a Z-up part's do with no `angle`, a line along Y is a vertical member and a line
/// along Z a horizontal one. The axis is saved only when it is not Z, and survives a save.
#[test]
fn members_of_a_y_up_part_stand_on_y() {
    let angle = json!({"kind": "angle", "width": 60, "height": 40, "thickness": 5});
    let place = |plane: &str, to: [f64; 2], up: Option<&str>| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "Rail"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], to]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "Rail", "profile": angle, "anchor": "bottom_left"});
        if let Some(up) = up {
            p["up"] = json!(up);
        }
        run(&mut s, "frame.member", p);
        let b = bodies(&mut s).remove(0);
        (s, b)
    };
    // Along +X on the XZ plane (a floor with Y up): the profile's y is world +Y and its x
    // y × d = −Z, so the 60 mm leg runs −Z and the 40 mm one +Y.
    let (s, flat) = place("XZ", [1000.0, 0.0], Some("Y"));
    assert!(near3(flat.2, [0.0, 0.0, -60.0]) && near3(flat.3, [1000.0, 40.0, 0.0]), "{flat:?}");
    // Saved with the member, and read back the same.
    let saved = s.doc.to_json();
    assert!(saved.contains("\"up\": \"Y\""), "{saved}");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(bodies(&mut reopened).remove(0), flat);
    // A line along Y is a post: its x is world X and its y d × x = −Z.
    let (_, post) = place("XY", [0.0, 500.0], Some("Y"));
    assert!(near3(post.2, [0.0, 0.0, -40.0]) && near3(post.3, [60.0, 500.0, 0.0]), "{post:?}");
    // With Z up (the default, and saved as nothing) the same line is a horizontal member.
    let (s, rail) = place("XY", [0.0, 500.0], None);
    assert!(near3(rail.2, [-60.0, 0.0, 0.0]) && near3(rail.3, [0.0, 500.0, 40.0]), "{rail:?}");
    assert!(!s.doc.to_json().contains("\"up\""));
    let (_, z) = place("XY", [0.0, 500.0], Some("Z"));
    assert_eq!(z, rail);
    // Anything but a world axis is refused with the choices.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    for bad in [json!("y"), json!("W"), json!(1), json!([0, 1, 0])] {
        let err = s.execute("frame.member", &json!({"sketch": "Frame", "profile": tube(), "up": bad})).unwrap_err().to_string();
        assert!(err.contains("`up` must be X, -X, Y, -Y, Z or -Z"), "{bad}: {err}");
    }
}

#[test]
fn the_section_view_shows_where_the_member_goes_and_its_anchors() {
    let rail = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [1000, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        s
    };
    let angle = json!({"kind": "angle", "width": 60, "height": 40, "thickness": 5});
    let s = rail();
    let v = super::member_section_view(&s, &json!({"sketch": "Rail", "profile": angle, "anchor": "bottom_left"})).unwrap();
    let w = |p: Vec2| {
        let q = v.world(p);
        [q.x, q.y, q.z]
    };
    // The anchored point sits on the line's start; the section's x runs world +Y, its y +Z.
    assert!(near3(w(v.at), [0.0, 0.0, 0.0]) && near3([v.end.x, v.end.y, v.end.z], [1000.0, 0.0, 0.0]), "{v:?}");
    let anchors = v.anchors();
    assert_eq!(anchors.len(), 11);
    let at = |a: Anchor| anchors.iter().find(|(k, _)| *k == a).map(|(_, p)| *p).unwrap();
    assert!(near3(w(at(Anchor::TopRight)), [0.0, 60.0, 40.0]), "{anchors:?}");
    assert!(near3(w(at(Anchor::Top)), [0.0, 30.0, 40.0]), "{anchors:?}");
    // A world point back to the section point it came from.
    let p = at(Anchor::Right);
    let back = v.section_point(v.world(p));
    assert!((back.x - p.x).abs() < 1e-9 && (back.y - p.y).abs() < 1e-9);

    // Mirrored, a picked section point turned into `locate` is the point the made member puts on
    // the line: its top right on the line, the member runs to −Y and −Z of it.
    let mut s = rail();
    let mirrored = json!({"sketch": "Rail", "profile": angle, "mirror": true});
    let v = super::member_section_view(&s, &mirrored).unwrap();
    let top_right = v.anchors().into_iter().find(|(k, _)| *k == Anchor::TopRight).map(|(_, p)| p).unwrap();
    let mut p = mirrored.clone();
    p["locate"] = json!(v.locate_of(top_right));
    let again = super::member_section_view(&s, &p).unwrap();
    assert!((again.at.x - top_right.x).abs() < 1e-9 && (again.at.y - top_right.y).abs() < 1e-9, "{again:?}");
    // And back: the section point a `locate` puts on the line, mirrored or not.
    for view in [&v, &again] {
        let back = view.locate_point(view.locate_of(top_right));
        assert!((back.x - top_right.x).abs() < 1e-9 && (back.y - top_right.y).abs() < 1e-9, "{back:?}");
    }
    let back = again.locate_point(v.locate_of(top_right));
    assert!((back.x - again.at.x).abs() < 1e-9 && (back.y - again.at.y).abs() < 1e-9, "{back:?}");
    run(&mut s, "frame.member", p);
    let b = bodies(&mut s).remove(0);
    assert!(near3(b.2, [0.0, -60.0, -40.0]) && near3(b.3, [1000.0, 0.0, 0.0]), "{b:?}");

    // What the command would refuse shows nothing, with the reason; nothing is added.
    let s = rail();
    for bad in [
        json!({}),
        json!({"sketch": "Rail"}),
        json!({"sketch": "Nope", "profile": tube()}),
        json!({"sketch": "Rail", "profile": {"kind": "angle", "width": -1}}),
    ] {
        assert!(super::member_section_view(&s, &bad).is_err(), "{bad}");
    }
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })));
}

#[test]
fn the_section_view_reads_bare_profile_numbers_in_the_design_units() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let v = super::member_section_view(&s, &json!({"sketch": "Rail", "profile": {"kind": "bar", "width": 2, "height": 1}})).unwrap();
    let anchors = v.anchors();
    let at = |a: Anchor| v.world(anchors.iter().find(|(k, _)| *k == a).map(|(_, p)| *p).unwrap());
    // The member made from these values is 2 in across (world Y) and 1 in up (world Z).
    let (lo, hi) = (at(Anchor::BottomLeft), at(Anchor::TopRight));
    assert!((hi.y - lo.y - 50.8).abs() < 1e-6 && (hi.z - lo.z - 25.4).abs() < 1e-6, "{anchors:?}");
}

#[test]
fn the_section_view_sits_at_the_active_occurrence_with_its_pending_move() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Frame parts"}));
    let component = c["component"].as_u64().unwrap();
    let first = c["occurrence"].as_u64().unwrap();
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [20, 30, 40], "capture": true}));
    run(&mut s, "component.activate", json!({"component": component, "occurrence": second, "path": [second]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [1000, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    // Not captured: shown where it was dragged, not yet stored.
    run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [5, 0, 0], "capture": false}));
    let v = super::member_section_view(&s, &json!({"sketch": "Rail", "profile": tube()})).unwrap();
    // The line as the second occurrence shows it: moved by [20, 30, 40] and then [5, 0, 0].
    assert!(near3([v.start.x, v.start.y, v.start.z], [25.0, 30.0, 40.0]), "{v:?}");
    assert!(near3([v.end.x, v.end.y, v.end.z], [1025.0, 30.0, 40.0]), "{v:?}");
}

/// Gives the first group with an `offset` in a saved design, or part of one, a `locate` of [0, 0]
/// too; whether there was one.
fn locate_beside_offset(v: &mut Value) -> bool {
    match v {
        Value::Object(o) if o.contains_key("offset") => {
            o.insert("locate".into(), json!([0, 0]));
            true
        }
        Value::Object(o) => o.values_mut().any(locate_beside_offset),
        Value::Array(a) => a.iter_mut().any(locate_beside_offset),
        _ => false,
    }
}

/// A member moved from its anchor by `offset` keeps that distance when a parameter changes its
/// section (#36638), mirrored and in a group too.
#[test]
fn an_offset_member_keeps_its_distance_from_the_anchor_when_a_parameter_changes_the_section() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "120 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [1000, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 500], [1000, 500]]}));
    run(&mut s, "sketch.finish", json!({}));
    let bar = json!({"kind": "bar", "width": "W", "height": "H"});
    // The first beam's top right corner is 10 inside its line and 30 below it; the second is
    // mirrored, its bottom 5 above its line.
    let groups = json!([
        {"lines": ["l1"], "anchor": "top_right", "offset": [-10, -30]},
        {"lines": ["l2"], "anchor": "bottom", "offset": [0, 5], "mirror": true}
    ]);
    run(&mut s, "frame.member", json!({"sketch": "Rail", "profile": bar, "groups": groups}));
    let check = |s: &mut Session, w: f64, h: f64| {
        let b = bodies(s);
        assert!(near3(b[0].2, [0.0, -10.0 - w, -30.0 - h]) && near3(b[0].3, [1000.0, -10.0, -30.0]), "{w} x {h}: {b:?}");
        assert!(near3(b[1].2, [0.0, 500.0 - w / 2.0, 5.0]) && near3(b[1].3, [1000.0, 500.0 + w / 2.0, 5.0 + h]), "{w} x {h}: {b:?}");
    };
    check(&mut s, 40.0, 120.0);
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "60 mm"}));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "200 mm"}));
    check(&mut s, 60.0, 200.0);

    // Saved and reopened, it still does.
    let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut s, 60.0, 200.0);

    // The last release can save a `locate` beside the offset it doesn't know: the `locate` counts.
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert!(locate_beside_offset(&mut file));
    let mut both = Session::new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
    let b = bodies(&mut both);
    assert!(near3(b[0].2, [0.0, 0.0, 0.0]) && near3(b[0].3, [1000.0, 60.0, 200.0]), "its lower left corner is on the line: {b:?}");

    // Bad offsets, and an offset beside a located point, are refused with the reason.
    for (bad, says) in [
        (json!({"offset": [1]}), "`offset`"),
        (json!({"offset": ["a", 0]}), "`offset`"),
        (json!({"offset": [0, 1e9]}), "`offset`"),
        (json!({"offset": [0, 0], "locate": [0, 0]}), "not both"),
    ] {
        let mut p = json!({"sketch": "Rail", "profile": {"kind": "bar", "width": 40, "height": 40}});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        let err = s.execute("frame.member", &p).unwrap_err().to_string();
        assert!(err.contains(says), "{bad}: {err}");
    }
}

#[test]
fn a_located_member_keeps_its_profile_point_on_the_line_when_the_section_changes() {
    let place = |width: f64, height: f64, locate: Value| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [1000, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        let p = json!({"sketch": "Rail", "profile": {"kind": "angle", "width": width, "height": height, "thickness": 5}, "locate": locate});
        run(&mut s, "frame.member", p);
        bodies(&mut s).remove(0)
    };
    // The angle is drawn about its heel: locate [0, 0] puts the heel on the line, as the
    // bottom_left anchor does, and it stays there when the legs grow.
    let small = place(60.0, 40.0, json!([0, 0]));
    assert!(near3(small.2, [0.0, 0.0, 0.0]) && near3(small.3, [1000.0, 60.0, 40.0]), "{small:?}");
    let large = place(80.0, 50.0, json!([0, 0]));
    assert!(near3(large.2, [0.0, 0.0, 0.0]) && near3(large.3, [1000.0, 80.0, 50.0]), "{large:?}");
    // A point 10 across and 5 up from the heel on the line moves the profile back by that much.
    let off = place(60.0, 40.0, json!([10, 5]));
    assert!(near3(off.2, [0.0, -10.0, -5.0]) && near3(off.3, [1000.0, 50.0, 35.0]), "{off:?}");
    // A bad point is refused with the reason.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    for bad in [json!([1]), json!(["a", 0]), json!([0, 1e9])] {
        let err = s.execute("frame.member", &json!({"sketch": "Frame", "profile": tube(), "locate": bad})).unwrap_err().to_string();
        assert!(err.contains("`locate`"), "{bad}: {err}");
    }
    // A design file with a point the command would refuse fails the feature, with the reason.
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "locate": [0, 0]}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    fn far(v: &mut Value) {
        match v {
            Value::Object(o) => {
                if let Some(l) = o.get_mut("locate") {
                    *l = json!([1e8, 0.0]);
                }
                o.values_mut().for_each(far);
            }
            Value::Array(a) => a.iter_mut().for_each(far),
            _ => {}
        }
    }
    far(&mut saved);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let fid = reopened.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    let failing = reopened.model.result(fid).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(failing.contains("`locate`"), "{failing}");
}

#[test]
fn bad_members_are_refused() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    let arc = run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "end": [100, 0], "through": [50, 30]}));
    let _arc_id = arc["created"]["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Points only"}));
    run(&mut s, "sketch.point", json!({"point": [7, 9]}));
    run(&mut s, "sketch.finish", json!({}));
    for (p, why) in [
        (json!({"sketch": "Frame"}), "`profile`"),
        (json!({"sketch": "Frame", "profile": tube(), "profile_sketch": "Frame"}), "one of them"),
        (json!({"sketch": "Frame", "profile_sketch": "Frame"}), "must not be the frame sketch"),
        (json!({"sketch": "Nowhere", "profile": tube()}), "no sketch"),
        (json!({"sketch": "Frame", "profile": {"kind": "rect_tube", "width": 10, "height": 10, "wall": 5}}), "wall"),
        (json!({"sketch": "Frame", "profile": tube(), "lines": []}), "`lines`"),
        (json!({"sketch": "Frame", "profile": tube(), "lines": ["nope"]}), "nope"),
        (json!({"sketch": "Arc", "profile": tube()}), "no lines"),
        (json!({"sketch": "Points only", "profile": tube()}), "no lines"),
        (json!({"sketch": "Frame", "profile": tube(), "anchor": "middle"}), "`anchor`"),
        (json!({"sketch": "Frame", "profile": tube(), "angle": "a lot"}), "angle"),
        (json!({"sketch": "Frame", "profile": tube(), "mirror": 3}), "`mirror`"),
        (json!({"sketch": "Frame", "profile": tube(), "names": ["Rail"]}), "`names`"),
        (json!({"sketch": "Frame", "profile": tube(), "names": {"l1": " "}}), "`names`"),
    ] {
        let err = s.execute("frame.member", &p).unwrap_err().to_string();
        assert!(err.contains(why), "{p}: {err}");
    }
    assert!(bodies(&mut s).is_empty(), "nothing was made");
    // Starting the member tool commits the open sketch first.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let reply = s.execute("frame.member", &json!({"sketch": "Frame", "profile": tube()})).unwrap();
    assert!(reply.get("finished_sketch").is_some());
    assert!(s.active_sketch.is_none());
}

#[test]
fn members_undo_and_survive_save_and_reopen() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Frame", "profile": tube(), "anchor": "bottom", "angle": "15 deg", "mirror": true, "body_name": "Rail"}),
    );
    let before = bodies(&mut s);
    assert_eq!(before.len(), 4);
    assert_eq!(before[0].0, "Rail");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let after = bodies(&mut reopened);
    assert_eq!(before.len(), after.len());
    for (b, a) in before.iter().zip(&after) {
        assert_eq!(b.0, a.0);
        assert!(rel(a.1, b.1) < 1e-9 && near3(a.2, b.2) && near3(a.3, b.3), "{b:?} vs {a:?}");
    }
    run(&mut s, "edit.undo", json!({}));
    assert!(bodies(&mut s).is_empty());
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(bodies(&mut s).len(), 4);
}

/// The first two lines of the rectangle frame, by id.
fn two_lines(s: &Session) -> (String, String) {
    let l = sketch_lines(s, "Frame");
    (l[0].0.clone(), l[1].0.clone())
}

#[test]
fn corner_settings_are_taken_and_saved() {
    use solidcraft_doc::frame::{CornerOverride, CornerType, MemberRef};
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (l1, l2) = two_lines(&s);
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Frame", "profile": tube(), "corner": "butt", "flip": true,
               "corners": [{"members": [l1, l2], "corner": "mitre", "flip": false}]}),
    );
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let kind = &reopened.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().kind;
    let solidcraft_doc::FeatureKind::FrameMember { corner, flip, corners, .. } = kind else { panic!("not a frame member") };
    assert_eq!((*corner, *flip), (CornerType::Butt, true));
    // Saved in the order today's rules lay them (the longer l1 runs through), with no `flip`.
    let members = vec![MemberRef { feature: None, line: l1 }, MemberRef { feature: None, line: l2 }];
    assert_eq!(*corners, [CornerOverride { members, kind: CornerType::Mitre, gap: None, coped: None }]);
}

#[test]
fn bad_corner_settings_are_refused() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (l1, l2) = two_lines(&s);
    let ok = json!({"members": [l1, l2], "corner": "mitre"});
    let many: Vec<Value> = (0..=solidcraft_doc::frame::MAX_MEMBERS).map(|_| ok.clone()).collect();
    let cases = [
        ("corner", json!({"corner": "round"})),
        ("flip", json!({"flip": "yes"})),
        ("corners", json!({"corners": "mitre"})),
        ("corners", json!({"corners": [{"members": [l1], "corner": "mitre"}]})),
        ("corners", json!({"corners": [{"members": [l1, "nope"], "corner": "mitre"}]})),
        ("corners", json!({"corners": [{"members": [l1, l1], "corner": "mitre"}]})),
        ("corners", json!({"corners": [ok, {"members": [l2, l1], "corner": "butt"}]})),
        ("corners", json!({"corners": many})),
    ];
    for (key, extra) in cases {
        let mut p = json!({"sketch": "Frame", "profile": tube()});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        let e = s.execute("frame.member", &p).unwrap_err().to_string();
        assert!(e.contains(&format!("`{key}`")), "{extra:.80}: {e}");
    }
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })));
}

#[test]
fn a_design_without_corner_settings_builds_as_before() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube()}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 4);
    assert!(bs.iter().any(|b| near3(b.2, [0.0, -20.0, -20.0]) && near3(b.3, [600.0, 20.0, 20.0])), "{bs:?}");
    let json = s.doc.to_json();
    for key in ["\"corner\"", "\"flip\"", "\"corners\""] {
        assert!(!json.contains(key), "{key} saved");
    }
}

/// A frame sketch `Y` of three lines from the origin, by id.
fn three_at_a_point(s: &mut Session) -> [String; 3] {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Y"}));
    for end in [[600, 0], [0, 400], [-300, -300]] {
        run(s, "sketch.line", json!({"points": [[0, 0], end]}));
    }
    run(s, "sketch.finish", json!({}));
    let l = sketch_lines(s, "Y");
    [l[0].0.clone(), l[1].0.clone(), l[2].0.clone()]
}

#[test]
fn auto_and_fit_ends_are_taken_and_saved() {
    use solidcraft_doc::frame::CornerType;
    let mut s = Session::default();
    let ids = three_at_a_point(&mut s);
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Y", "profile": tube(), "corner": "auto", "fit_ends": true,
               "corners": [{"members": ids, "corner": "auto", "flip": true}]}),
    );
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let kind = &reopened.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().kind;
    let solidcraft_doc::FeatureKind::FrameMember { corner, fit_ends, corners, .. } = kind else { panic!("not a frame member") };
    assert_eq!((*corner, *fit_ends), (CornerType::Auto, true));
    // Flip saved as the order: the corner's two laid first, the 600 and 424 long ones, swapped (the 424 one runs
    // through), the 400 one after them.
    assert_eq!(corners.len(), 1);
    assert_eq!((corners[0].lines().collect::<Vec<_>>(), corners[0].kind), (vec![&*ids[2], &*ids[0], &*ids[1]], CornerType::Auto));
}

#[test]
fn an_old_two_member_override_still_loads() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (l1, l2) = two_lines(&s);
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Frame", "profile": tube(), "corner": "butt", "corners": [{"members": [l1, l2], "corner": "butt"}]}),
    );
    // The design's override as a stage 1 build wrote it, by hand: two ids and no `flip`.
    let old: Value = serde_json::from_str(&format!(r#"[{{"members":["{l1}","{l2}"],"corner":"mitre"}}]"#)).unwrap();
    fn put(v: &mut Value, old: &Value) -> bool {
        match v {
            Value::Object(o) if o.contains_key("corners") => {
                o.insert("corners".into(), old.clone());
                true
            }
            Value::Object(o) => o.values_mut().any(|v| put(v, old)),
            Value::Array(a) => a.iter_mut().any(|v| put(v, old)),
            _ => false,
        }
    }
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert!(put(&mut doc, &old), "no corners in {doc}");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    let kind = &reopened.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().kind;
    let solidcraft_doc::FeatureKind::FrameMember { corners, .. } = kind else { panic!("not a frame member") };
    assert_eq!((corners[0].lines().collect::<Vec<_>>(), corners[0].kind), (vec![&*l1, &*l2], solidcraft_doc::frame::CornerType::Mitre));
    assert_eq!(bodies(&mut reopened).len(), 4);
}

#[test]
fn bad_auto_settings_are_refused() {
    let mut s = Session::default();
    let ids = three_at_a_point(&mut s);
    let many: Vec<String> = (0..=solidcraft_doc::frame::MAX_MEMBERS).map(|k| format!("l{k}")).collect();
    let cases = [
        ("fit_ends", json!({"fit_ends": "yes"})),
        ("corners", json!({"corners": [{"members": [ids[0]], "corner": "auto"}]})),
        ("corners", json!({"corners": [{"members": [ids[0], ids[1], ids[0]], "corner": "auto"}]})),
        ("corners", json!({"corners": [{"members": many, "corner": "auto"}]})),
        ("corner", json!({"corner": "automatic"})),
    ];
    for (key, extra) in cases {
        let mut p = json!({"sketch": "Y", "profile": tube()});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        let e = s.execute("frame.member", &p).unwrap_err().to_string();
        assert!(e.contains(&format!("`{key}`")), "{extra:.80}: {e}");
    }
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })));
}

#[test]
fn a_design_without_fit_ends_saves_without_it() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "fit_ends": false}));
    assert!(!s.doc.to_json().contains("fit_ends"));
}

#[test]
fn a_three_tube_override_on_a_mitre_frame_is_refused() {
    let mut s = Session::default();
    let ids = three_at_a_point(&mut s);
    let p = json!({"sketch": "Y", "profile": tube(), "corner": "mitre", "corners": [{"members": ids, "corner": "butt"}]});
    let e = s.execute("frame.member", &p).unwrap_err().to_string();
    assert!(e.contains("`corners`"), "{e}");
    run(&mut s, "frame.member", json!({"sketch": "Y", "profile": tube(), "corner": "auto", "corners": [{"members": ids, "corner": "butt"}]}));
}

#[test]
fn a_hand_edited_three_tube_override_on_a_mitre_frame_fails() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let l = sketch_lines(&s, "Frame");
    let (a, b, c) = (&l[0].0, &l[1].0, &l[2].0);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "corners": [{"members": [a, b], "corner": "butt"}]}));
    let member = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    let json = serde_json::from_str::<Value>(&s.doc.to_json()).unwrap().to_string();
    let from = format!(r#""members":[{{"line":"{a}"}},{{"line":"{b}"}}]"#);
    assert!(json.contains(&from), "{json}");
    let edited = json.replace(&from, &format!(r#""members":[{{"line":"{a}"}},{{"line":"{b}"}},{{"line":"{c}"}}]"#));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&edited).unwrap());
    let e = reopened.model.result(member).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(e.contains("A corner override is not at a corner of the frame"), "{e}");
}

/// A frame sketch `V` of the lines through `points` (one line per pair of neighbours), with tube
/// members finished `corner`.
fn polyline_frame(points: Value, corner: &str) -> (Session, Result<Value, String>) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "V"}));
    run(&mut s, "sketch.line", json!({"points": points}));
    run(&mut s, "sketch.finish", json!({}));
    let r = s.execute("frame.member", &json!({"sketch": "V", "profile": tube(), "corner": corner})).map_err(|e| e.to_string());
    (s, r)
}

#[test]
fn a_mitred_rectangle_meets_at_its_corners() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre"}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 4, "{bs:?}");
    // The bottom member runs out to the outer corners, and keeps its centreline's volume.
    let bottom = bs.iter().find(|b| near3(b.2, [-20.0, -20.0, -20.0]) && near3(b.3, [620.0, 20.0, 20.0])).unwrap_or_else(|| panic!("{bs:?}"));
    assert!(rel(bottom.1, tube_area() * 600.0) < MEASURED, "{bottom:?} vs {}", tube_area() * 600.0);
    assert!(bs.iter().any(|b| near3(b.2, [-20.0, -20.0, -20.0]) && near3(b.3, [20.0, 420.0, 20.0])), "{bs:?}");
    assert!(rel(total_volume(&mut s), tube_area() * 2000.0) < MEASURED);
}

#[test]
fn mitres_at_30_70_110_and_140_degrees() {
    for deg in [30.0f64, 70.0, 110.0, 140.0] {
        let (c, sn) = (deg.to_radians().det_cos(), deg.to_radians().det_sin());
        let (mut s, r) = polyline_frame(json!([[300, 0], [0, 0], [300.0 * c, 300.0 * sn]]), "mitre");
        r.unwrap_or_else(|e| panic!("{deg}: {e}"));
        let bs = bodies(&mut s);
        assert_eq!(bs.len(), 2, "{deg}: {bs:?}");
        for b in &bs {
            assert!(rel(b.1, tube_area() * 300.0) < MEASURED, "{deg}: {b:?} vs {}", tube_area() * 300.0);
        }
        // The member along X runs past the corner on its outer side, to where the mitre meets y = -20.
        let reach = -20.0 / (deg.to_radians() / 2.0).det_tan();
        assert!(bs.iter().any(|b| (b.2[0] - reach).abs() < 1e-6), "{deg}: {reach} {bs:?}");
    }
}

#[test]
fn a_corner_sharper_than_five_degrees_fails() {
    let a = 4.0f64.to_radians();
    let (mut s, r) = polyline_frame(json!([[300, 0], [0, 0], [300.0 * a.det_cos(), 300.0 * a.det_sin()]]), "mitre");
    let e = r.unwrap_err();
    assert!(e.contains("Corner at (0, 0, 0) is too sharp to finish"), "{e}");
    assert!(bodies(&mut s).is_empty());
}

#[test]
fn members_in_line_are_left_square() {
    let (mut s, r) = polyline_frame(json!([[0, 0], [300, 0], [600, 0]]), "mitre");
    r.unwrap();
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    assert!(bs.iter().any(|b| near3(b.2, [0.0, -20.0, -20.0]) && near3(b.3, [300.0, 20.0, 20.0])), "{bs:?}");
    assert!(bs.iter().any(|b| near3(b.2, [300.0, -20.0, -20.0]) && near3(b.3, [600.0, 20.0, 20.0])), "{bs:?}");
}

#[test]
fn the_third_member_at_a_point_is_fitted_to_the_first_two() {
    // Three tubes end at (300, 0): the two along X, laid first, make the corner, in line, so both stay square; the
    // upright, laid last, is fitted flat to their top faces at y = 20, A·280 of it left.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "T"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [300, 0], [600, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[300, 0], [300, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "T", "profile": tube(), "corner": "mitre"}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 3, "{bs:?}");
    for (lo, hi) in
        [([0.0, -20.0, -20.0], [300.0, 20.0, 20.0]), ([300.0, -20.0, -20.0], [600.0, 20.0, 20.0]), ([280.0, 20.0, -20.0], [320.0, 300.0, 20.0])]
    {
        assert!(bs.iter().any(|b| near3(b.2, lo) && near3(b.3, hi)), "{lo:?} {hi:?}: {bs:?}");
    }
    assert!(bs.iter().any(|b| b.2[1] > 1.0 && rel(b.1, tube_area() * 280.0) < MEASURED), "{bs:?}");
    assert!(overlap_all(&mut s) < 1e-3);
}

#[test]
fn an_end_cap_on_the_third_member_fitted_at_a_point_is_refused() {
    // The upright of `the_third_member_at_a_point_is_fitted_to_the_first_two`, in square tube: its fitted end lies
    // flat on the horizontals' top faces at y = 20, square to its line, and is no open end, as Auto's fitted ends.
    for corner in ["mitre", "butt", "coped_butt"] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "T"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [300, 0], [600, 0]]}));
        run(&mut s, "sketch.line", json!({"points": [[300, 0], [300, 300]], "ids": ["up"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "frame.member", json!({"sketch": "T", "profile": square_tube(), "corner": corner, "names": {"up": "Up"}}));
        let face = face_pick(&s, "Up", [281.5, 20.0, 0.0], [0.0, -1.0, 0.0]);
        let e = s.execute("frame.end_cap", &json!({"faces": [face], "thickness": 6})).unwrap_err().to_string();
        assert!(e.contains("not an open end"), "{corner}: {e}");
    }
}

#[test]
fn a_3d_sketch_corner_is_mitred() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tower"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 600], [400, 300, 900]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Tower", "profile": tube(), "corner": "mitre"}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    // The upright now reaches above its line's top, where the mitre's high side is.
    assert!(bs.iter().any(|b| b.3[2] > 600.0 + 1.0 && b.3[2] < 700.0 && rel(b.1, tube_area() * 600.0) < MEASURED), "{bs:?}");
    let slant = 340_000f64.sqrt();
    assert!(bs.iter().any(|b| rel(b.1, tube_area() * slant) < MEASURED), "{bs:?} vs {}", tube_area() * slant);
}

#[test]
fn mitred_members_keep_their_names() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre"}));
    let names: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    assert_eq!(names, ["Rect Tube 40x40x3", "Rect Tube 40x40x3 (2)", "Rect Tube 40x40x3 (3)", "Rect Tube 40x40x3 (4)"]);
}

/// #23812: a tube face keeps its name when the frame's rectangle is resized. The rectangle is the
/// issue's, 977.9 × 469.9 and then 1000 × 490, with mitred corners. The kernel numbers a rounded
/// tube's faces in an order that changes with the tube's length, so each tube once took new face
/// names at the new size, and an extrude stopping at a tube face lost its face.
#[test]
fn tube_faces_keep_their_names_when_the_frame_is_resized() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "977.9 mm"}));
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "469.9 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], ["W", 0], ["W", "H"], [0, "H"]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "fit_ends": true}));
    // The middle of each side of each tube: the four lines' midpoints, 20 out across the line in the
    // sketch plane and 20 up and down.
    let sides = |w: f64, h: f64| -> Vec<[f64; 3]> {
        // Each line's midpoint, and the sketch-plane direction across it (x across a vertical line, else y).
        let mids = [([w / 2.0, 0.0], [0.0, 1.0]), ([w, h / 2.0], [1.0, 0.0]), ([w / 2.0, h], [0.0, 1.0]), ([0.0, h / 2.0], [1.0, 0.0])];
        mids.iter()
            .flat_map(|&([x, y], [ax, ay])| [[x + 20.0 * ax, y + 20.0 * ay, 0.0], [x - 20.0 * ax, y - 20.0 * ay, 0.0], [x, y, 20.0], [x, y, -20.0]])
            .collect()
    };
    let names_at =
        |s: &Session, pts: &[[f64; 3]]| solidcraft_doc::naming::face_names_at(&s.model.state(), &pts.iter().map(|&p| p.into()).collect::<Vec<_>>());
    let before = names_at(&s, &sides(977.9, 469.9));
    assert!(before.iter().all(|n| n.contains("face:")), "{before:?}");
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "1000 mm"}));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "490 mm"}));
    let after = names_at(&s, &sides(1000.0, 490.0));
    assert_eq!(after, before);
}

/// The issue's rectangle, `W` × `H`, as the frame sketch `Frame`, with a Frame Member of 40 × 40 × 3 tube along it,
/// mitred, its ends fitted.
fn resizable_frame(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "W", "expression": "977.9 mm"}));
    run(s, "parameters.add", json!({"name": "H", "expression": "469.9 mm"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(s, "sketch.line", json!({"points": [[0, 0], ["W", 0], ["W", "H"], [0, "H"]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "fit_ends": true}));
}

/// Each feature's error, by name (none: it builds).
fn errors(s: &Session) -> Vec<(String, String)> {
    s.doc.features.iter().filter_map(|f| s.model.result(f.id).and_then(|r| r.error.clone()).map(|e| (f.name.clone(), e))).collect()
}

/// #23812: an extrude that stops at a tube face still stops there when the frame is resized and the tube moves. A
/// panel runs from the left tube's outer side to the right tube's inner side; the frame grows from 977.9 × 469.9
/// to 1000 × 490, so the right tube moves 22.1 out, off the point the face was picked at.
#[test]
fn an_extrude_to_a_tube_face_follows_the_tube_when_the_frame_is_resized() {
    let mut s = Session::default();
    resizable_frame(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-20, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Panel"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, -10], "p1": [300, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Panel", "to": [957.9, 200, 0], "operation": "join", "name": "Panel"}));
    assert_eq!(errors(&s), Vec::<(String, String)>::new());
    let v = total_volume(&mut s);
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "1000 mm"}));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "490 mm"}));
    assert_eq!(errors(&s), Vec::<(String, String)>::new());
    // The panel, 200 × 20 in section, now runs 22.1 further, to the right tube's inner side at x = 980.
    let grown = total_volume(&mut s) - v;
    let tubes = tube_area() * 2.0 * (22.1 + 20.1);
    assert!(rel(grown, tubes + 200.0 * 20.0 * 22.1) < 1e-3, "{grown} vs {}", tubes + 200.0 * 20.0 * 22.1);
}

/// The saved-baseline workflow of #23812: reopen before changing the frame dimensions.
#[test]
fn a_saved_extrude_to_a_tube_face_survives_reopening_and_resizing() {
    let mut s = Session::default();
    resizable_frame(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-20, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Panel"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, -10], "p1": [300, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Panel", "to": [957.9, 200, 0], "operation": "join", "name": "Panel"}));
    assert_eq!(errors(&s), Vec::<(String, String)>::new());
    let v = total_volume(&mut s);
    // CLI eval opens the saved baseline before changing its parameters. Face naming and
    // the extrusion's end reference must survive that round trip together.
    let saved = s.doc.to_json();
    let mut s = Session::new(solidcraft_doc::format::read(&saved).unwrap());
    assert_eq!(errors(&s), Vec::<(String, String)>::new());
    assert!(rel(total_volume(&mut s), v) < 1e-9);
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "1000 mm"}));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "490 mm"}));
    assert_eq!(errors(&s), Vec::<(String, String)>::new());
    // The panel, 200 × 20 in section, now runs 22.1 further, to the right tube's inner side at x = 980.
    let grown = total_volume(&mut s) - v;
    let tubes = tube_area() * 2.0 * (22.1 + 20.1);
    assert!(rel(grown, tubes + 200.0 * 20.0 * 22.1) < 1e-3, "{grown} vs {}", tubes + 200.0 * 20.0 * 22.1);
}

/// #23812, the issue's shape: a sketch on a tube's outer side, extruded (Join) to the same tube's inner side. The
/// top tube moves 20.1 when the frame is resized; the sketch stays on its face and the extrude stops at its face.
#[test]
fn a_sketch_and_extrude_on_a_moving_tube_keep_their_faces_when_the_frame_is_resized() {
    let mut s = Session::default();
    resizable_frame(&mut s);
    // The top tube's outer side, y = H + 20.
    run(&mut s, "sketch.create", json!({"plane": {"face": [400, 489.9, 0]}, "name": "OnTop"}));
    // A pin of radius 5 at x = 400, z = 0 on that side, in the sketch's own coordinates.
    let plane = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().plane;
    let ([ox, oy, oz], x, y): ([f64; 3], [f64; 3], [f64; 3]) = (plane.origin.into(), plane.x.into(), plane.y.into());
    let at = [400.0 - ox, 489.9 - oy, -oz];
    let dot = |d: [f64; 3]| at[0] * d[0] + at[1] * d[1] + at[2] * d[2];
    run(&mut s, "sketch.circle.center", json!({"center": [dot(x), dot(y)], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let frame = total_volume(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "OnTop", "to": [400, 449.9, 0], "operation": "join", "name": "Pin"}));
    assert_eq!(errors(&s), Vec::<(String, String)>::new());
    // The pin fills the tube's bore across it, 34 between its walls.
    let pin = PI * 25.0 * 34.0;
    let v = total_volume(&mut s);
    assert!(rel(v - frame, pin) < 1e-3, "{} vs {pin}", v - frame);
    let top = |s: &mut Session| bodies(s).into_iter().find(|b| b.3[1] > 480.0 && b.2[0] < 380.0 && b.3[0] > 420.0).map(|b| (b.2[1], b.3[1]));
    let before = top(&mut s);
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "1000 mm"}));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "490 mm"}));
    assert_eq!(errors(&s), Vec::<(String, String)>::new());
    // The top tube, with the pin across it, moved 20.1 along y; only the tubes grew.
    let after = top(&mut s);
    let (Some(b), Some(a)) = (before, after) else { panic!("{before:?} {after:?}") };
    assert!((a.0 - b.0 - 20.1).abs() < 1e-6 && (a.1 - b.1 - 20.1).abs() < 1e-6, "{before:?} {after:?}");
    let grown = total_volume(&mut s) - v;
    let tubes = tube_area() * 2.0 * (22.1 + 20.1);
    assert!(rel(grown, tubes) < 1e-3, "{grown} vs {tubes}");
}

/// #23812: every face of a Frame Member made now has a name no other body has, the pieces of a tube split where
/// another overlaps it too, so a reference finds its face by name alone, not by the point it was picked at (which
/// a resize can move off it). The brace of [`rail_and_brace`] is built whole and then cut where the rail overlaps it
/// (`resolve_overlaps`), into two pieces, `T (2)` and `T (2) · T`.
#[test]
fn every_piece_of_a_split_tube_has_face_names_of_its_own() {
    let mut s = rail_and_brace(0.0, "auto", json!({}));
    let faces = built(&mut s).1;
    assert_eq!(faces.keys().collect::<Vec<_>>(), ["T", "T (2)", "T (2) · T"]);
    // Each face named after its own tube: `F<n>:<member>:…`, never a bare `F<n>:face:…`, `F<n>:overlap:…` or
    // `F<n>:corner_…` that every tube of the frame can have.
    for (body, names) in &faces {
        for name in names {
            let own = name.split_once(':').map_or("", |(_, r)| r);
            assert!(!["face:", "overlap:", "corner_"].iter().any(|bare| own.starts_with(bare)), "{body}: `{name}` in {names:?}");
        }
    }
    let mut owner: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
    for (body, names) in &faces {
        for name in names.iter().filter(|n| !n.is_empty()) {
            if let Some(other) = owner.insert(name, body)
                && other != body
            {
                panic!("`{name}` names a face of both `{other}` and `{body}`");
            }
        }
    }
}

/// #23812: a reference to a face of each piece of a split tube still finds that piece after the tubes move. A rail
/// (0, 0)…(600, 0) and two braces across it at x = 200 and x = 400, from y = −200 to 200, all point pairs on the sketch
/// `Marks`: each brace is built whole and then cut where the rail overlaps it, into two pieces. A pin is extruded
/// (Join) through each of the four pieces, from a sketch on the piece's side x + 20 to its side x − 20. Then both
/// braces move 50 along the rail, off the points the faces were picked at. Without names of their own, the pieces
/// of the two braces shared their face names, and the pins lost their faces.
#[test]
fn references_on_the_pieces_of_split_tubes_follow_them_when_they_move() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    for (id, p) in [("r0", [0, 0]), ("r1", [600, 0]), ("a0", [200, -200]), ("a1", [200, 200]), ("b0", [400, -200]), ("b1", [400, 200])] {
        run(&mut s, "sketch.point", json!({"point": p, "id": id}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let mark = |a: &str, b: &str| json!({"a": {"sketch": "Marks", "point": a}, "b": {"sketch": "Marks", "point": b}});
    run(
        &mut s,
        "frame.member",
        json!({"profile": tube(), "pairs": [mark("r0", "r1"), mark("a0", "a1"), mark("b0", "b1")], "corner": "auto", "body_name": "T"}),
    );
    let names: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    assert_eq!(names, ["T", "T (2)", "T (2) · T", "T (3)", "T (3) · T"]);
    // A pin of radius 5 through each piece's bore, at y = ±110, from its side x + 20 to its side x − 20.
    for (k, (x, y)) in [(200.0, -110.0), (200.0, 110.0), (400.0, -110.0), (400.0, 110.0)].into_iter().enumerate() {
        run(&mut s, "sketch.create", json!({"plane": {"face": [x + 20.0, y, 0.0]}, "name": format!("Pin{k}")}));
        let plane = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().plane;
        let ([ox, oy, oz], u, v): ([f64; 3], [f64; 3], [f64; 3]) = (plane.origin.into(), plane.x.into(), plane.y.into());
        let at = [x + 20.0 - ox, y - oy, -oz];
        let dot = |d: [f64; 3]| at[0] * d[0] + at[1] * d[1] + at[2] * d[2];
        run(&mut s, "sketch.circle.center", json!({"center": [dot(u), dot(v)], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": format!("Pin{k}"), "to": [x - 20.0, y, 0.0], "operation": "join", "name": format!("Pin{k}")}));
    }
    assert_eq!(errors(&s), Vec::<(String, String)>::new());
    let volumes = |s: &mut Session| bodies(s).into_iter().map(|b| (b.0, b.1)).collect::<Vec<_>>();
    let before = volumes(&mut s);
    // Each piece holds its pin: 34 of bore filled, radius 5.
    let pin = PI * 25.0 * 34.0;
    let piece = tube_area() * 180.0;
    for (name, v) in &before {
        if name != "T" {
            assert!(rel(*v, piece + pin) < 1e-3, "{name}: {v} vs {}", piece + pin);
        }
    }
    // Both braces move 50 along the rail.
    run(&mut s, "sketch.edit", json!({"sketch": "Marks"}));
    for (id, to) in [("a0", [250, -200]), ("a1", [250, 200]), ("b0", [450, -200]), ("b1", [450, 200])] {
        run(&mut s, "sketch.move_point", json!({"point": id, "to": to}));
    }
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(errors(&s), Vec::<(String, String)>::new());
    // Every piece still holds its own pin, and moved with it.
    let after = volumes(&mut s);
    assert_eq!(after.iter().map(|b| &b.0).collect::<Vec<_>>(), before.iter().map(|b| &b.0).collect::<Vec<_>>());
    for ((name, a), (_, b)) in after.iter().zip(&before) {
        assert!(rel(*a, *b) < 1e-6, "{name}: {a} vs {b}");
    }
    for b in bodies(&mut s).into_iter().filter(|b| b.0 != "T") {
        let x = (b.2[0] + b.3[0]) / 2.0;
        assert!((x - 250.0).abs() < 1e-6 || (x - 450.0).abs() < 1e-6, "{b:?}");
    }
}

/// Edit Feature keeps how a Frame Member names its faces (#23812): one made now keeps `section_face_order` and its
/// tubes' own names when a setting changes, and one of an older design keeps neither, so its stored names keep their
/// meaning.
#[test]
fn edit_feature_keeps_a_frame_members_face_naming() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "name": "Member1"}));
    let mut older = as_older_design(&s);
    let marked = |s: &Session| s.doc.find_feature("Member1").unwrap().section_face_order;
    // Each tube's names after its own line (`F2:l1:face:0`), or the shared kernel names (`F2:face:0`).
    let own_names = |s: &mut Session| {
        built(s).1.values().flatten().all(|n| n.strip_prefix("F2:").is_some_and(|r| !r.starts_with("face:") && !r.starts_with("corner_")))
    };
    assert!(marked(&s) && own_names(&mut s));
    assert!(!marked(&older) && !own_names(&mut older));
    for s in [&mut s, &mut older] {
        run(s, "timeline.edit", json!({"feature": "Member1", "set": {"corner": "butt"}}));
        assert_eq!(errors(s), Vec::<(String, String)>::new());
    }
    assert!(marked(&s) && own_names(&mut s));
    assert!(!marked(&older) && !own_names(&mut older));
    // Saved and opened again, each keeps it.
    for (s, mark) in [(&s, true), (&older, false)] {
        let reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        assert_eq!(marked(&reopened), mark);
    }
}

/// A frame member given whole to `timeline.add` without `section_face_order` (a replay of a design an older
/// build made, as in #23812) keeps the kernel's face numbering, which the face names stored with it mean: a sketch
/// on one of its tubes still finds its face, and the tubes' faces keep their names.
#[test]
fn an_older_frame_member_given_to_timeline_add_keeps_its_face_names() {
    let mut made = Session::default();
    rectangle_frame(&mut made);
    run(&mut made, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre"}));
    let mut older = as_older_design(&made);
    // A sketch on the bottom tube's outer side, y = -20.
    run(&mut older, "sketch.create", json!({"plane": {"face": [300, -20, 0]}, "name": "OnTube"}));
    run(&mut older, "sketch.finish", json!({}));
    let file: Value = serde_json::from_str(&older.doc.to_json()).unwrap();
    let features = file["features"].as_array().unwrap();
    assert!(features.iter().all(|f| f.get("section_face_order").is_none()), "{file}");
    let on_tube = features.iter().find(|f| f["name"] == "OnTube").unwrap();
    assert!(on_tube.to_string().contains("F2:face:"), "the sketch keeps its face by name: {on_tube}");
    let mut replayed = Session::default();
    for f in features {
        run(&mut replayed, "timeline.add", json!({"feature": f}));
    }
    for f in &replayed.doc.features {
        assert!(!f.section_face_order, "{}", f.name);
        assert_eq!(replayed.model.result(f.id).and_then(|r| r.error.clone()), None, "{}", f.name);
    }
    assert_eq!(built(&mut replayed).1, built(&mut older).1);
}

/// The rectangle frame's bottom (600) and left (400) members, by their boxes.
fn bottom_and_left(s: &mut Session) -> (Measured, Measured) {
    let bs = bodies(s);
    let bottom = bs.iter().find(|b| b.3[0] > 500.0 && b.3[1] < 200.0).unwrap_or_else(|| panic!("{bs:?}")).clone();
    let left = bs.iter().find(|b| b.3[0] < 200.0 && b.3[1] > 300.0).unwrap_or_else(|| panic!("{bs:?}")).clone();
    (bottom, left)
}

#[test]
fn a_butted_rectangle_runs_its_long_sides_through() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "butt"}));
    let (bottom, left) = bottom_and_left(&mut s);
    // The 600 members run out to the 400s' outer faces; the 400s stop at their near faces.
    assert!((bottom.2[0] + 20.0).abs() < 1e-6 && (bottom.3[0] - 620.0).abs() < 1e-6, "{bottom:?}");
    assert!(rel(bottom.1, tube_area() * 640.0) < MEASURED, "{bottom:?} vs {}", tube_area() * 640.0);
    assert!((left.2[1] - 20.0).abs() < 1e-6 && (left.3[1] - 380.0).abs() < 1e-6, "{left:?}");
    assert!(rel(left.1, tube_area() * 360.0) < MEASURED, "{left:?} vs {}", tube_area() * 360.0);
    // Each cut face is named for the end it finishes.
    let st = s.model.state();
    let names = solidcraft_doc::naming::face_names(st.body(&bottom.0).unwrap());
    for role in ["corner_start", "corner_end"] {
        assert!(names.iter().any(|n| n.contains(role)), "{role} in {names:?}");
    }
}

#[test]
fn flip_runs_the_short_sides_through() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "butt", "flip": true}));
    let (bottom, left) = bottom_and_left(&mut s);
    assert!((left.2[1] + 20.0).abs() < 1e-6 && (left.3[1] - 420.0).abs() < 1e-6, "{left:?}");
    assert!((bottom.2[0] - 20.0).abs() < 1e-6 && (bottom.3[0] - 580.0).abs() < 1e-6, "{bottom:?}");
}

#[test]
fn which_member_runs_through_follows_drawing_order_not_pick_order() {
    // A diamond: every side equally long and at 45° to X, so only drawing order can choose.
    let build = |reverse: bool| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "D"}));
        run(&mut s, "sketch.line", json!({"points": [[0, -200], [200, 0], [0, 200], [-200, 0], [0, -200]]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut lines: Vec<String> = sketch_lines(&s, "D").into_iter().map(|l| l.0).collect();
        assert_eq!(lines.len(), 4);
        if reverse {
            lines.reverse();
        }
        let names: serde_json::Map<String, Value> = lines.iter().map(|l| (l.clone(), json!(l))).collect();
        run(&mut s, "frame.member", json!({"sketch": "D", "profile": tube(), "corner": "butt", "lines": lines, "names": names}));
        let faces: std::collections::BTreeMap<String, Vec<String>> = s
            .model
            .state()
            .bodies
            .iter()
            .map(|b| {
                let mut n = solidcraft_doc::naming::face_names(b).to_vec();
                n.sort();
                (b.name.clone(), n)
            })
            .collect();
        let measured: std::collections::BTreeMap<String, (f64, [f64; 3], [f64; 3])> =
            bodies(&mut s).into_iter().map(|b| (b.0, (b.1, b.2, b.3))).collect();
        (measured, faces)
    };
    let ((drawn, drawn_faces), (picked, picked_faces)) = (build(false), build(true));
    assert_eq!(drawn.keys().collect::<Vec<_>>(), picked.keys().collect::<Vec<_>>());
    for (line, (v, lo, hi)) in &drawn {
        let (pv, plo, phi) = picked[line];
        assert!(rel(pv, *v) < 1e-9 && near3(plo, *lo) && near3(phi, *hi), "{line}: drawn {drawn:?} picked {picked:?}");
    }
    assert_eq!(drawn_faces, picked_faces);
}

#[test]
fn a_coped_box_tube_keeps_slivers_in_the_through_member_radii() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let r = run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "butt", "coped": true}));
    let (bottom, left) = bottom_and_left(&mut s);
    // T as in Butt; U's slivers fill T's outer radius (6), down to 20 − 6.
    assert!((bottom.2[0] + 20.0).abs() < 1e-6 && (bottom.3[0] - 620.0).abs() < 1e-6, "{r} {bottom:?}");
    assert!((left.2[1] - 14.0).abs() < 1e-3, "{left:?}");
    assert!((left.3[1] - 386.0).abs() < 1e-3, "{left:?}");
    assert_eq!(bodies(&mut s).len(), 4);
}

/// One corner coped on its own: an override's `coped` copes that butt only, and on a coped frame
/// an override's `coped: false` leaves that butt plain. The left post meets the bottom rail at its
/// start: coped there, its slivers fill the rail's outer radius down to y = 14, while its top end
/// butts square at the top rail's near face (380); and the other way round.
#[test]
fn one_corner_is_coped_by_its_override() {
    for (frame_coped, corner_coped, want) in [(false, true, (14.0, 380.0)), (true, false, (20.0, 386.0))] {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        let (rails, posts) = rails_and_posts(&s);
        let corners = json!([{"members": [&rails[0], &posts[0]], "kind": "butt", "coped": corner_coped}]);
        let r =
            run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "butt", "coped": frame_coped, "corners": corners}));
        let (_, left) = bottom_and_left(&mut s);
        assert!((left.2[1] - want.0).abs() < 1e-3 && (left.3[1] - want.1).abs() < 1e-3, "frame coped {frame_coped}: {r} {left:?}");
        // frame.multi_trim sets the same corner's Coped in place.
        let fid = r["feature"].clone();
        run(&mut s, "frame.multi_trim", json!({"feature": fid, "members": [&rails[0], &posts[0]], "kind": "butt", "coped": frame_coped}));
        let (_, left) = bottom_and_left(&mut s);
        let back = if frame_coped { 14.0 } else { 20.0 };
        assert!((left.2[1] - back).abs() < 1e-3, "multi_trim coped {frame_coped}: {left:?}");
    }
}

/// Where three members end, their corner's own Coped goes for the third too (#36439): each member is built as on a
/// frame with that Coped, whatever this frame's is, in the sketch's plane and out of it. Without its own, or on a
/// mitre, which has none, the third follows the frame.
#[test]
fn the_third_member_at_a_corner_follows_the_corners_coped() {
    let build = |spatial: bool, frame_coped: bool, kind: &str, corner_coped: Option<bool>| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        for (id, end) in [("l1", [600, 0]), ("l2", [0, 400]), ("l3", [300, 300])] {
            if id != "l3" || !spatial {
                run(&mut s, "sketch.line", json!({"points": [[0, 0], end], "ids": [id]}));
            }
        }
        run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "o"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Up"}));
        run(&mut s, "sketch.point", json!({"point": [300, 300], "id": "u"}));
        run(&mut s, "sketch.finish", json!({}));
        let third = if spatial { "pair1" } else { "l3" };
        let mut corner = json!({"members": ["l1", "l2", third], "kind": kind});
        if let Some(c) = corner_coped {
            corner["coped"] = json!(c);
        }
        let mut p = json!({"sketch": "S", "profile": tube(), "corner": "auto", "coped": frame_coped, "corners": [corner]});
        if spatial {
            p["pairs"] = json!([{"a": {"sketch": "S", "point": "o"}, "b": {"sketch": "Up", "point": "u"}}]);
        }
        let r = run(&mut s, "frame.member", p);
        let built = bodies(&mut s);
        // frame.multi_trim takes the corner's own Coped away again: the frame's applies.
        run(&mut s, "frame.multi_trim", json!({"feature": r["feature"].clone(), "members": ["l1", "l2", third], "kind": kind}));
        (built, bodies(&mut s))
    };
    for spatial in [false, true] {
        for kind in ["auto", "butt"] {
            let [plain, coped] = [false, true].map(|c| build(spatial, c, kind, None).0);
            assert_eq!((plain.len(), coped.len()), (3, 3));
            assert!((coped[2].1 - plain[2].1).abs() > 100.0, "the third member shows its Coped: {plain:?} {coped:?}");
            for (frame, corner) in [(false, true), (true, false), (true, true), (false, false)] {
                let (own, back) = build(spatial, frame, kind, Some(corner));
                assert_eq!(&own, if corner { &coped } else { &plain }, "spatial {spatial}, {kind}, frame {frame}, corner {corner}");
                assert_eq!(&back, if frame { &coped } else { &plain }, "spatial {spatial}, {kind}, frame {frame}, corner {corner} taken back");
            }
        }
        let [plain, coped] = [false, true].map(|c| build(spatial, c, "mitre", None).0);
        assert_eq!(build(spatial, false, "mitre", Some(true)).0, plain, "a mitre has no Coped");
        assert_eq!(build(spatial, true, "mitre", Some(false)).0, coped, "a mitre has no Coped");
    }
}

/// Angle iron coped at a rectangle's butts fills each corner: an angle is open on one side, and a cope that stopped
/// halfway through the through member would leave its upright leg short of the other's. Each post runs on to both
/// rails' far faces (450 mm of section, 50 × 5 + 45 × 5) less what lies in each rail there: where both bottom legs
/// are (5 mm high) 50 × 50, above it the two upright legs' 5 × 5, 45 mm high. The rails run through, 650 mm whole.
#[test]
fn a_coped_angle_fills_the_corner_without_gaps() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let angle = json!({"kind": "angle", "width": 50, "height": 50, "thickness": 5, "root_radius": 0, "toe_radius": 0});
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": angle, "corner": "butt", "coped": true}));
    let area = 475.0;
    let corner = 50.0 * 50.0 * 5.0 + 5.0 * 5.0 * 45.0;
    let b = bodies(&mut s);
    for rail in [&b[0], &b[2]] {
        assert!(rel(rail.1, area * 650.0) < 1e-9, "{rail:?}");
    }
    for post in [&b[1], &b[3]] {
        assert!(rel(post.1, area * 450.0 - 2.0 * corner) < 1e-9, "the post fills each corner: {post:?}");
        // Its upright leg reaches the rails' upright legs (outer faces at y = -25 and 425, 5 mm thick).
        assert!((post.2[1] + 20.0).abs() < 1e-6 && (post.3[1] - 420.0).abs() < 1e-6, "{post:?}");
    }
}

/// An Auto override's own `coped: false` on a coped Auto frame fits that butt plain: the left post, short, fits
/// the bottom rail with the plain outline (its start squared at the rail's face, y = 20), while its top corner, left
/// to the frame, is coped (its slivers reach 386).
#[test]
fn an_auto_corner_fits_plain_by_its_own_coped() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (rails, posts) = rails_and_posts(&s);
    let corners = json!([{"members": [&rails[0], &posts[0]], "kind": "auto", "coped": false}]);
    let r = run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "coped": true, "corners": corners}));
    let (_, left) = bottom_and_left(&mut s);
    assert!((left.2[1] - 20.0).abs() < 1e-3 && (left.3[1] - 386.0).abs() < 1e-3, "{r} {left:?}");
}

#[test]
fn a_coped_round_tube_is_fishmouthed() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let profile = json!({"kind": "round_tube", "diameter": 40, "wall": 3});
    let r = run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": profile, "corner": "butt", "coped": true}));
    let (bottom, left) = bottom_and_left(&mut s);
    assert!((bottom.2[0] + 20.0).abs() < 1e-6 && (bottom.3[0] - 620.0).abs() < 1e-6, "{r} {bottom:?}");
    // U's tips reach T's centreline at its sides.
    assert!(left.2[1].abs() < 1e-3 && (left.3[1] - 400.0).abs() < 1e-3, "{left:?}");
    // A·360 + 2∫(20 − √(400 − z²)) dA over the annulus: each tip the depth T's outside leaves.
    assert!(rel(left.1, 129_458.17) < MEASURED, "{left:?} vs 129458.17");
}

/// The line of sketch `name` that rises off y = 0.
fn line_off_x_axis(s: &Session, name: &str) -> String {
    sketch_lines(s, name).into_iter().find(|(_, a, b)| a[1].max(b[1]) > 1.0).unwrap().0
}

#[test]
fn a_coped_member_too_short_to_reach_is_refused() {
    // 15 mm of U ends inside T: what is left of it lies on T's far side only.
    let (mut s, r) = polyline_frame(json!([[400, 0], [0, 0], [0, 15]]), "coped_butt");
    let u = line_off_x_axis(&s, "V");
    let e = r.unwrap_err();
    assert!(e.contains(&format!("the member on line `{u}` was cut away completely")), "{e}");
    assert!(bodies(&mut s).is_empty());
}

#[test]
fn a_short_coped_brace_keeps_its_own_side() {
    let deg = 30.0f64.to_radians();
    let (mut s, r) = polyline_frame(json!([[400, 0], [0, 0], [70.0 * deg.det_cos(), 70.0 * deg.det_sin()]]), "coped_butt");
    r.unwrap_or_else(|e| panic!("{e}"));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    // U is the one that does not run along T; it stays above T's near face, less T's radius.
    let u = bs.iter().find(|b| b.3[0] - b.2[0] < 300.0).unwrap_or_else(|| panic!("{bs:?}"));
    assert!(u.2[1] > 14.0 - 1e-3, "{u:?}");
}

#[test]
fn a_short_coped_round_tube_keeps_its_fishmouth() {
    // 25 mm of round U comes 5 mm out of T; its tips reach T's centreline.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "V"}));
    run(&mut s, "sketch.line", json!({"points": [[400, 0], [0, 0], [0, 25]]}));
    run(&mut s, "sketch.finish", json!({}));
    let profile = json!({"kind": "round_tube", "diameter": 40, "wall": 3});
    run(&mut s, "frame.member", json!({"sketch": "V", "profile": profile, "corner": "butt", "coped": true}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    let u = bs.iter().find(|b| b.3[0] - b.2[0] < 300.0).unwrap_or_else(|| panic!("{bs:?}"));
    assert!(u.2[1].abs() < 1e-3 && (u.3[1] - 25.0).abs() < 1e-3, "{u:?}");
}

#[test]
fn a_coped_butt_frame_matches_the_old_coped_corner_type() {
    // Coped (#17854) on a Butt rectangle: the bodies the old Coped corner type (`coped_butt`) made, recorded at
    // 4f4304424. The 600s run through to the 400s' outer faces; the 400s are coped to them, their slivers filling the
    // 600s' outer radii (6), down to y = 14 and up to 386.
    let base = [
        ("Rect Tube 40x40x3", 269_326.722_128_267, [-20.0, -20.0, -20.0], [620.0, 20.0, 20.0]),
        ("Rect Tube 40x40x3 (2)", 152_468.289_152_276, [580.0, 14.0, -20.0], [620.0, 386.0, 20.0]),
        ("Rect Tube 40x40x3 (3)", 269_326.722_128_268, [-20.0, 380.0, -20.0], [620.0, 420.0, 20.0]),
        ("Rect Tube 40x40x3 (4)", 152_468.289_152_276, [-20.0, 14.0, -20.0], [20.0, 386.0, 20.0]),
    ];
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "butt", "coped": true}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), base.len(), "{bs:?}");
    for (b, (name, volume, lo, hi)) in bs.iter().zip(base) {
        assert!(b.0 == name && rel(b.1, volume) < 1e-8 && near3(b.2, lo) && near3(b.3, hi), "{b:?} vs {name} {volume} {lo:?} {hi:?}");
    }
}

/// A plus `Plus`: h (0, 0)…(400, 0) and v (200, −100)…(200, 100), or with `tee` only v's top half, ending on h's
/// middle; in 40 tube (outer radius 6) finished Butt, with Coped or not, h named `H` and v `V`.
fn coped_or_not(tee: bool, coped: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plus"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]}));
    run(&mut s, "sketch.line", json!({"points": [[200, if tee { 0 } else { -100 }], [200, 100]], "ids": ["v"]}));
    run(&mut s, "sketch.finish", json!({}));
    let p = json!({"sketch": "Plus", "profile": tube(), "corner": "butt", "coped": coped, "names": {"h": "H", "v": "V"}});
    run(&mut s, "frame.member", p);
    s
}

#[test]
fn coped_fits_a_tee_to_the_through_tubes_shape() {
    // v ends on h's middle (ruling O1): Butt fits it to h's squared tool, flat on h's face at y = 20; Coped to h's
    // real shape, so v keeps what lies in h's outer radii, down to y = 14 where they are.
    let mut fitted = Vec::new();
    for coped in [false, true] {
        let mut s = coped_or_not(true, coped);
        let v = measured(&mut s, "V");
        let o = overlap_all(&mut s);
        assert!(o < 1e-3, "coped {coped}: the frame overlaps by {o} mm³");
        fitted.push(v);
    }
    let (butt, coped) = (&fitted[0], &fitted[1]);
    assert!((butt.2[1] - 20.0).abs() < 1e-6 && (coped.2[1] - 14.0).abs() < 1e-3, "{butt:?} {coped:?}");
    assert!(coped.1 > butt.1 + 1.0, "{butt:?} {coped:?}");
}

#[test]
fn a_tee_on_an_open_section_reaches_across_its_open_side_to_the_far_face() {
    // v ends on h's middle at (200, 0), in 50 x 50 x 6 angle and in 60 x 45 channel (web 5). Fitted to h, as Butt
    // and Coped frames fit a T, v's end reaches across h's open side to the face beyond h's line: the angle's far
    // leg (its inner face at y = -19; Coped follows the leg's rounded toe, to -22) and the channel's web (its inner
    // face at y = -17.5), not stopping at h's line (y = 0). Neither overlaps h, its root fillet included.
    let sections = [
        (json!({"kind": "angle", "width": 50, "height": 50, "thickness": 6}), [-19.0, -22.0]),
        (json!({"kind": "channel", "height": 60, "width": 45, "web": 5, "flange": 6}), [-17.5, -17.5]),
    ];
    // v square to h, and at 45° to it: its line leaves the box round h's section 1 / sin 45° further along v.
    for ((profile, lowest), top) in sections.iter().flat_map(|s| [(s, 200), (s, 300)]) {
        for (coped, want) in [false, true].into_iter().zip(*lowest) {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plus"}));
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]}));
            run(&mut s, "sketch.line", json!({"points": [[200, 0], [top, 100]], "ids": ["v"]}));
            run(&mut s, "sketch.finish", json!({}));
            let p = json!({"sketch": "Plus", "profile": profile, "corner": "butt", "coped": coped, "names": {"h": "H", "v": "V"}});
            run(&mut s, "frame.member", p);
            let v = measured(&mut s, "V");
            let o = overlap_all(&mut s);
            assert!(
                (v.2[1] - want).abs() < 1e-3 && o < 1e-3,
                "{} to x {top} coped {coped}: v from y = {}, not {want}; overlap {o} mm³",
                profile["kind"],
                v.2[1]
            );
        }
    }
}

#[test]
fn a_member_fitted_after_an_open_sections_tee_is_cut_to_the_tees_whole_reach() {
    // v ends on h's middle at (200, 0) and d ends there too, at 45° up to the left, in 50 x 50 x 6 angle and in
    // 60 x 45 channel. v is fitted first and reaches across h's open side to its far face; d, fitted after it, is cut
    // by v's tool, which must reach as far as v does. Stopping at v's line left d overlapping v there by 2364 mm³ in
    // angle and 1878 mm³ in channel.
    let sections = [
        json!({"kind": "angle", "width": 50, "height": 50, "thickness": 6}),
        json!({"kind": "channel", "height": 60, "width": 45, "web": 5, "flange": 6}),
    ];
    for profile in sections {
        for coped in [false, true] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plus"}));
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]}));
            run(&mut s, "sketch.line", json!({"points": [[200, 0], [200, 150]], "ids": ["v"]}));
            run(&mut s, "sketch.line", json!({"points": [[200, 0], [80, 120]], "ids": ["d"]}));
            run(&mut s, "sketch.finish", json!({}));
            let p = json!({"sketch": "Plus", "profile": profile, "corner": "butt", "coped": coped});
            run(&mut s, "frame.member", p);
            let o = overlap_all(&mut s);
            assert!(o < 1e-3, "{} coped {coped}: the members overlap by {o} mm³", profile["kind"]);
        }
    }
}

#[test]
fn coped_cuts_a_crossing_and_an_overlap_to_the_tubes_shape() {
    // v crosses h and is cut there into `V` and `V · H`, each fitted to h: under Coped to h's real shape, each
    // keeping what lies in h's outer radii, 6 nearer h's line.
    let pieces = |coped: bool| {
        let mut s = coped_or_not(false, coped);
        let o = overlap_all(&mut s);
        assert!(o < 1e-3, "coped {coped}: the frame overlaps by {o} mm³");
        ["V", "V · H"].map(|n| measured(&mut s, n))
    };
    let (butt, coped) = (pieces(false), pieces(true));
    for (b, c) in butt.iter().zip(&coped) {
        let near_h = |m: &Measured| m.2[1].abs().min(m.3[1].abs());
        assert!(c.1 > b.1 + 1.0 && (near_h(b) - 20.0).abs() < 1e-6 && (near_h(c) - 14.0).abs() < 1e-3, "{b:?} {c:?}");
    }
    // The brace 30 above the rail, pairs in no sketch plane: notched by the rail's real shape, it keeps what lies in
    // the rail's outer radii.
    let notched = |coped: bool| {
        let mut s = rail_and_brace(30.0, "butt", json!({"coped": coped}));
        let bs = bodies(&mut s);
        assert_eq!(bs.len(), 2, "{bs:?}");
        let o = overlap_all(&mut s);
        assert!(o < 1e-3, "coped {coped}: the tubes overlap by {o} mm³: {bs:?}");
        body_named(&bs, "T (2)").1
    };
    let (butt, coped) = (notched(false), notched(true));
    assert!(coped > butt + 1.0, "{butt} {coped}");
}

#[test]
fn coped_leaves_mitres_alone() {
    // A Mitre frame with Coped builds exactly as without: its tubes, volumes, boxes and face names.
    let build = |coped: bool| {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "coped": coped}));
        let faces: Vec<Vec<String>> = s.model.state().bodies.iter().map(|b| solidcraft_doc::naming::face_names(b).to_vec()).collect();
        (bodies(&mut s), faces)
    };
    let ((plain, plain_faces), (coped, coped_faces)) = (build(false), build(true));
    assert_eq!(plain.len(), 4);
    assert_eq!(plain, coped);
    assert_eq!(plain_faces, coped_faces);
}

#[test]
fn an_old_coped_butt_design_reads_as_butt_with_coped() {
    use solidcraft_doc::FeatureKind;
    use solidcraft_doc::frame::CornerType;
    // What the frame says: its type, Coped, and its override's type.
    fn read(doc: &solidcraft_doc::Document) -> (CornerType, bool, Vec<CornerType>) {
        let f = doc.features.iter().find(|f| matches!(f.kind, FeatureKind::FrameMember { .. })).unwrap();
        let FeatureKind::FrameMember { corner, coped, corners, .. } = &f.kind else { panic!("not a frame member") };
        (*corner, *coped, corners.iter().map(|o| o.kind).collect())
    }
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (l1, l2) = two_lines(&s);
    // A script: the frame's and an override's `coped_butt`.
    let corners = json!([{"members": [l1, l2], "corner": "coped_butt"}]);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "coped_butt", "corners": corners}));
    assert_eq!(read(&s.doc), (CornerType::Butt, true, vec![CornerType::Butt]));
    let saved = s.doc.to_json();
    assert!(!saved.contains("coped_butt") && saved.contains("\"coped\": true"), "{saved}");
    // A saved design: a Mitre frame with a Butt override, either of them `coped_butt`.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let corners = json!([{"members": [l1, l2], "corner": "butt"}]);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "corners": corners}));
    let json = s.doc.to_json();
    for (old, want) in
        [("\"butt\"", (CornerType::Mitre, true, vec![CornerType::Butt])), ("\"mitre\"", (CornerType::Butt, true, vec![CornerType::Butt]))]
    {
        assert!(json.contains(old), "{json}");
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&json.replace(old, "\"coped_butt\"")).unwrap());
        assert_eq!(read(&reopened.doc), want, "{old}");
        assert_eq!(bodies(&mut reopened).len(), 4, "{old}");
    }
    // An edit that sets `coped_butt` (an older script's `timeline.edit`): read the same way.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "corners": corners}));
    let fid = first_frame(&s);
    run(&mut s, "timeline.edit", json!({"feature": fid, "set": {"corner": "coped_butt"}}));
    assert_eq!(read(&s.doc), (CornerType::Butt, true, vec![CornerType::Butt]));
}

#[test]
fn a_coped_that_is_not_true_or_false_is_refused() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    for bad in [json!("yes"), json!(1), json!([true]), json!({"on": true})] {
        let e = s.execute("frame.member", &json!({"sketch": "Frame", "profile": tube(), "corner": "butt", "coped": bad})).unwrap_err().to_string();
        assert!(e.contains("`coped` must be true or false"), "{bad}: {e}");
    }
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })));
}

#[test]
fn butts_at_70_and_110_degrees_meet_flush() {
    for deg in [70.0f64, 110.0] {
        let (c, sn) = (deg.to_radians().det_cos(), deg.to_radians().det_sin());
        let (mut s, r) = polyline_frame(json!([[400, 0], [0, 0], [300.0 * c, 300.0 * sn]]), "butt");
        r.unwrap_or_else(|e| panic!("{deg}: {e}"));
        let bs = bodies(&mut s);
        assert_eq!(bs.len(), 2, "{deg}: {bs:?}");
        // T (the 400) runs h / sin φ past the corner to U's outer face; U stops that far short.
        let (t, u) = (tube_area() * (400.0 + 20.0 / sn), tube_area() * (300.0 - 20.0 / sn));
        assert!(bs.iter().any(|b| rel(b.1, t) < MEASURED), "{deg}: T {t} in {bs:?}");
        assert!(bs.iter().any(|b| rel(b.1, u) < MEASURED), "{deg}: U {u} in {bs:?}");
    }
}

#[test]
fn a_butt_at_150_degrees_is_flush() {
    let deg = 150.0f64.to_radians();
    let (mut s, r) = polyline_frame(json!([[400, 0], [0, 0], [300.0 * deg.det_cos(), 300.0 * deg.det_sin()]]), "butt");
    r.unwrap();
    let bs = bodies(&mut s);
    let t = bs.iter().find(|b| b.3[0] > 300.0).unwrap_or_else(|| panic!("{bs:?}"));
    let want = tube_area() * (400.0 + 20.0 / deg.det_sin());
    assert!(rel(t.1, want) < MEASURED, "{t:?} vs {want}");
    // T is cut on U's outer face: the plane 20 from the corner along m = (−sin 30°, −cos 30°),
    // facing −m. T's face y = +20 meets it furthest back: 0.5 (x + 10) + 0.866 (20 + 17.32) = 0,
    // so x = −20 (1 + cos 30°) / sin 150° = −74.641.
    let min_x = -20.0 * (1.0 + 30f64.to_radians().det_cos()) / deg.det_sin();
    assert!((t.2[0] - min_x).abs() < 1e-6, "{t:?} vs {min_x}");
}

#[test]
fn a_nearly_straight_butt_is_refused() {
    // At 175° T would run back 458 mm, past the far end of the 300 mm U.
    let deg = 175.0f64.to_radians();
    let (mut s, r) = polyline_frame(json!([[400, 0], [0, 0], [300.0 * deg.det_cos(), 300.0 * deg.det_sin()]]), "butt");
    let e = r.unwrap_err();
    assert!(e.contains("Corner at (0, 0, 0) is too flat to butt"), "{e}");
    assert!(bodies(&mut s).is_empty());
}

#[test]
fn an_override_changes_only_its_corner() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (bottom_line, left_line) = (line_at_y(&s, "Frame", 0.0), line_at_x(&s, "Frame", 0.0));
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Frame", "profile": tube(), "corner": "mitre",
               "corners": [{"members": [bottom_line, left_line], "corner": "butt", "flip": true}]}),
    );
    let (bottom, left) = bottom_and_left(&mut s);
    // Flipped, the shorter left member runs through at the bottom; the bottom's far end is mitred.
    assert!((left.2[1] + 20.0).abs() < 1e-6, "{left:?}");
    assert!((bottom.2[0] - 20.0).abs() < 1e-6 && (bottom.3[0] - 620.0).abs() < 1e-6, "{bottom:?}");
}

#[test]
fn an_override_follows_its_corner_through_a_dimension_edit() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "600 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], ["W", 0], ["W", 400], [0, 400]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let (bottom_line, left_line) = (line_at_y(&s, "Frame", 0.0), line_at_x(&s, "Frame", 0.0));
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Frame", "profile": tube(), "corner": "mitre",
               "corners": [{"members": [left_line, bottom_line], "corner": "butt", "flip": true}]}),
    );
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "800 mm"}));
    let bs = bodies(&mut s);
    let bottom = bs.iter().find(|b| b.3[0] > 700.0 && b.3[1] < 200.0).unwrap_or_else(|| panic!("{bs:?}"));
    let left = bs.iter().find(|b| b.3[0] < 200.0 && b.3[1] > 300.0).unwrap_or_else(|| panic!("{bs:?}"));
    assert!((left.2[1] + 20.0).abs() < 1e-6, "{left:?}");
    assert!((bottom.2[0] - 20.0).abs() < 1e-6 && (bottom.3[0] - 820.0).abs() < 1e-6, "{bottom:?}");
}

/// An L of `l1` (0, 0)…(300, 0) and `l2` (0, 0)…(0, H), H = 200 mm, in sketch `L`.
fn l_corner(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "H", "expression": "200 mm"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [300, 0]], "ids": ["l1"]}));
    run(s, "sketch.line", json!({"points": [[0, 0], [0, "H"]], "ids": ["l2"]}));
    run(s, "sketch.finish", json!({}));
}

/// The saved corner overrides of the session's Frame Member.
fn saved_corners(s: &Session) -> Vec<solidcraft_doc::frame::CornerOverride> {
    let f = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap();
    let solidcraft_doc::FeatureKind::FrameMember { corners, .. } = &f.kind else { panic!("not a frame member") };
    corners.clone()
}

#[test]
fn a_saved_order_fixes_the_through_member() {
    // l2 first runs through, the shorter one: its tube reaches past the corner to l1's outer face (y from -20), and
    // l1 stops at l2's near face (x from 20). Made longer than l1, it still runs through: the order is absolute.
    let mut s = Session::default();
    l_corner(&mut s);
    let corners = json!([{"members": ["l2", "l1"], "kind": "butt"}]);
    run(&mut s, "frame.member", json!({"sketch": "L", "profile": tube(), "corner": "butt", "corners": corners, "names": {"l1": "A", "l2": "B"}}));
    for h in [200.0, 400.0] {
        run(&mut s, "parameters.change", json!({"name": "H", "expression": format!("{h} mm")}));
        let (a, b) = (measured(&mut s, "A"), measured(&mut s, "B"));
        assert!(near3(b.2, [-20.0, -20.0, -20.0]) && near3(b.3, [20.0, h, 20.0]), "{h}: {b:?}");
        assert!(near3(a.2, [20.0, -20.0, -20.0]) && near3(a.3, [300.0, 20.0, 20.0]), "{h}: {a:?}");
        assert!(rel(b.1 / a.1, (h + 20.0) / 280.0) < 1e-6, "{h}: {a:?} {b:?}");
    }
}

#[test]
fn flip_is_turned_into_an_order() {
    // Today's rules run the longer l1 through; Flip runs l2 through, saved as the order l2, l1, never as `flip`.
    let mut s = Session::default();
    l_corner(&mut s);
    let corners = json!([{"members": ["l1", "l2"], "corner": "butt", "flip": true}]);
    run(&mut s, "frame.member", json!({"sketch": "L", "profile": tube(), "corner": "butt", "corners": corners}));
    let saved = saved_corners(&s);
    assert_eq!(saved.iter().map(|c| c.lines().collect::<Vec<_>>()).collect::<Vec<_>>(), [["l2", "l1"]]);
    let json = serde_json::to_string(&saved).unwrap();
    assert!(!json.contains("flip") && json.contains(r#""kind":"butt""#), "{json}");
}

#[test]
fn a_corner_member_of_another_frame_is_refused() {
    let mut s = Session::default();
    l_corner(&mut s);
    let corners = json!([{"members": [{"feature": "Other", "line": "l1"}, "l2"], "kind": "butt"}]);
    let e = s.execute("frame.member", &json!({"sketch": "L", "profile": tube(), "corner": "butt", "corners": corners})).unwrap_err().to_string();
    assert!(e.contains("not supported yet: a corner with a member of another frame"), "{e}");
}

#[test]
fn an_override_whose_corner_has_gone_fails() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "V"}));
    run(&mut s, "sketch.line", json!({"points": [[400, 0], [0, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 300]], "ids": ["b"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "V", "profile": tube(), "corners": [{"members": ["a", "b"], "corner": "butt"}]}));
    assert_eq!(bodies(&mut s).len(), 2);
    // Line b drawn again 50 mm up: a and b no longer meet.
    run(&mut s, "sketch.edit", json!({"sketch": "V"}));
    run(&mut s, "sketch.delete", json!({"entities": ["b"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 50], [0, 300]], "ids": ["b"]}));
    let finished = s.execute("sketch.finish", &json!({})).map_err(|e| e.to_string());
    let member = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    let e = finished.err().or_else(|| s.model.result(member).and_then(|r| r.error.clone())).unwrap_or_default();
    assert!(e.contains("A corner override is not at a corner of the frame"), "{e} {:?}", sketch_lines(&s, "V"));
}

#[test]
fn a_member_too_short_for_its_cuts_fails_by_name() {
    let (mut s, r) = polyline_frame(json!([[0, 300], [0, 0], [30, 0], [30, 300]]), "butt");
    let short = line_at_y(&s, "V", 0.0);
    let e = r.unwrap_err();
    assert!(e.contains(&format!("the member on line `{short}` was cut away completely")), "{e}");
    assert!(bodies(&mut s).is_empty());
}

#[test]
fn a_member_cut_into_pieces_fails_by_name() {
    // A 10 mm member mitred at both ends keeps only the section within 5 mm of its inner side:
    // a channel whose web is on its outer side keeps its two flanges, apart.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "V"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 300], [0, 0], [10, 0], [10, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    let short = line_at_y(&s, "V", 0.0);
    let channel = json!({"kind": "channel", "height": 60, "width": 45, "web": 5, "flange": 6});
    let e = s.execute("frame.member", &json!({"sketch": "V", "profile": channel, "mirror": true, "corner": "mitre"})).unwrap_err().to_string();
    assert!(e.contains(&format!("the member on line `{short}` is cut into pieces by its corners")), "{e}");
    assert!(bodies(&mut s).is_empty());
}

#[test]
fn a_bottom_left_anchor_butts_flush_with_the_placed_section() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "butt", "anchor": "bottom_left"}));
    let bs = bodies(&mut s);
    // The members sit off their lines: find them by their runs along X and Y.
    let t = bs.iter().find(|b| b.3[0] - b.2[0] > 500.0 && b.2[1] < 100.0).unwrap_or_else(|| panic!("{bs:?}"));
    let u = bs.iter().find(|b| b.3[1] - b.2[1] > 300.0 && b.2[0] < 100.0).unwrap_or_else(|| panic!("{bs:?}"));
    // T ends flush with U's outer face, and U ends on T's near face.
    assert!((t.2[0] - u.2[0]).abs() < 1e-6, "{t:?} {u:?}");
    assert!((u.2[1] - t.3[1]).abs() < 1e-6, "{t:?} {u:?}");
}

#[test]
fn a_hand_edited_override_list_is_refused_not_a_panic() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (bottom_line, left_line) = (line_at_y(&s, "Frame", 0.0), line_at_x(&s, "Frame", 0.0));
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Frame", "profile": tube(), "corner": "mitre",
               "corners": [{"members": [bottom_line, left_line], "corner": "butt"}]}),
    );
    let member = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    /// The saved override list: the array under `corners` beside `corner`.
    fn overrides(v: &mut Value) -> Option<&mut Vec<Value>> {
        if v.get("corner").is_some() && v.get("corners").is_some_and(Value::is_array) {
            return v.get_mut("corners")?.as_array_mut();
        }
        match v {
            Value::Object(m) => m.values_mut().find_map(overrides),
            Value::Array(a) => a.iter_mut().find_map(overrides),
            _ => None,
        }
    }
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let one = overrides(&mut saved.clone()).unwrap()[0].clone();
    for (edit, why) in [
        (vec![json!({"members": [bottom_line, "nope"], "corner": "butt"})], "A corner override is not at a corner of the frame"),
        (vec![json!({"members": [bottom_line, bottom_line], "corner": "butt"})], "A corner override is not at a corner of the frame"),
        (vec![one; solidcraft_doc::frame::MAX_MEMBERS + 1], "corner overrides"),
    ] {
        let mut file = saved.clone();
        *overrides(&mut file).unwrap() = edit;
        let reopened = Session::new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
        let e = reopened.model.result(member).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(e.contains(why), "{why}: {e}");
    }
}

// ---------------------------------------------------------------------------------------------
// Regressions from the adversarial review of #4003

/// The lines of sketch `name`, as (id, start, end) in sketch coordinates.
fn sketch_lines(s: &Session, name: &str) -> Vec<(String, [f64; 2], [f64; 2])> {
    let id = s.doc.find_feature(name).unwrap().id;
    let sk = s.doc.sketch(id).unwrap();
    sk.curves
        .iter()
        .filter_map(|c| match c.kind {
            solidcraft_sketch::CurveKind::Line { a, b } => {
                let (p, q) = (sk.points[a].pos, sk.points[b].pos);
                Some((c.id.clone(), [p.x, p.y], [q.x, q.y]))
            }
            _ => None,
        })
        .collect()
}

/// The id of the line of sketch `name` with both ends at x = `x`.
fn line_at_x(s: &Session, name: &str, x: f64) -> String {
    sketch_lines(s, name).into_iter().find(|(_, a, b)| (a[0] - x).abs() < 1e-9 && (b[0] - x).abs() < 1e-9).unwrap().0
}

/// The id of the line of sketch `name` with both ends at y = `y`.
fn line_at_y(s: &Session, name: &str, y: f64) -> String {
    sketch_lines(s, name).into_iter().find(|(_, a, b)| (a[1] - y).abs() < 1e-9 && (b[1] - y).abs() < 1e-9).unwrap().0
}

fn delete_line(s: &mut Session, sketch: &str, line: &str) {
    run(s, "sketch.edit", json!({"sketch": sketch}));
    run(s, "sketch.delete", json!({"entities": [line]}));
    run(s, "sketch.finish", json!({}));
}

/// Each body's bounding box by name.
fn boxes(s: &mut Session) -> std::collections::BTreeMap<String, ([f64; 3], [f64; 3])> {
    bodies(s).into_iter().map(|b| (b.0, (b.2, b.3))).collect()
}

// ---------------------------------------------------------------------------------------------
// Members between pairs of points (#15705)

/// A 600 × 400 × 400 box `Box` (feature `Box`) from the rectangle `Base` on XY: its corners are
/// the points the pairs join.
fn box_frame(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 400, "name": "Box", "body_name": "Box"}));
}

/// The upright at the box's corner (600, 0), as `pairs` takes it.
fn upright() -> Value {
    json!({"a": {"vertex": [600, 0, 0]}, "b": {"vertex": [600, 0, 400]}})
}

/// The rail along the box's top front edge, as `pairs` takes it.
fn top_rail() -> Value {
    json!({"a": {"vertex": [0, 0, 400]}, "b": {"vertex": [600, 0, 400]}})
}

/// The bounding boxes of the bodies other than the box, by name.
fn member_boxes(s: &mut Session) -> std::collections::BTreeMap<String, ([f64; 3], [f64; 3])> {
    boxes(s).into_iter().filter(|(name, _)| name != "Box").collect()
}

fn has_box(boxes: &std::collections::BTreeMap<String, ([f64; 3], [f64; 3])>, lo: [f64; 3], hi: [f64; 3]) -> bool {
    boxes.values().any(|(l, h)| near3(*l, lo) && near3(*h, hi))
}

/// The kind of the feature `id` (as a command's reply gives it).
fn member_kind(s: &Session, id: &Value) -> solidcraft_doc::FeatureKind {
    s.doc.feature(id.as_u64().unwrap()).unwrap().kind.clone()
}

#[test]
fn members_between_point_pairs() {
    let mut s = Session::default();
    box_frame(&mut s);
    let r = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [upright(), top_rail()]}));
    let members = member_boxes(&mut s);
    assert_eq!(members.len(), 2, "{members:?}");
    // The upright: square to Z, the profile's x along world X.
    assert!(has_box(&members, [580.0, -20.0, 0.0], [620.0, 20.0, 400.0]), "{members:?}");
    // The rail along +X: the profile's x along +Y, its y up.
    assert!(has_box(&members, [0.0, -20.0, 380.0], [600.0, 20.0, 420.0]), "{members:?}");
    let solidcraft_doc::FeatureKind::FrameMember { path_sketch, pairs, next_pair, .. } = member_kind(&s, &r["feature"]) else { panic!() };
    assert_eq!(path_sketch, None);
    assert_eq!(pairs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["pair1", "pair2"]);
    assert_eq!(next_pair, 3);
}

#[test]
fn point_pairs_and_sketch_lines_in_one_frame_member() {
    let mut s = Session::default();
    box_frame(&mut s);
    let bottom = line_at_y(&s, "Base", 0.0);
    let r = run(&mut s, "frame.member", json!({"sketch": "Base", "lines": [bottom], "profile": tube(), "pairs": [upright()]}));
    let members = member_boxes(&mut s);
    assert_eq!(members.len(), 2, "{members:?}");
    assert!(has_box(&members, [0.0, -20.0, -20.0], [600.0, 20.0, 20.0]), "{members:?}");
    assert!(has_box(&members, [580.0, -20.0, 0.0], [620.0, 20.0, 400.0]), "{members:?}");
    let ids = solidcraft_doc::frame::member_line_ids(&s.model.state(), &member_kind(&s, &r["feature"])).unwrap();
    assert_eq!(ids, [bottom, "pair1".to_string()]);
}

#[test]
fn a_pair_member_follows_its_point() {
    let mut s = Session::default();
    box_frame(&mut s);
    run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [upright()]}));
    run(&mut s, "timeline.edit", json!({"feature": "Box", "set": {"extent.distance": "500"}}));
    let members = member_boxes(&mut s);
    assert!(has_box(&members, [580.0, -20.0, 0.0], [620.0, 20.0, 500.0]), "the upright reaches the box's new top: {members:?}");
}

/// A pair on sketch points follows them when the sketch is edited.
#[test]
fn a_pair_member_follows_its_sketch_points() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut s, "sketch.point", json!({"point": [0, -100], "id": "m1"}));
    run(&mut s, "sketch.point", json!({"point": [600, -100], "id": "m2"}));
    run(&mut s, "sketch.finish", json!({}));
    let pair = json!({"a": {"sketch": "Marks", "point": "m1"}, "b": {"sketch": "Marks", "point": "m2"}});
    run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [pair]}));
    let members = member_boxes(&mut s);
    assert!(has_box(&members, [0.0, -120.0, -20.0], [600.0, -80.0, 20.0]), "{members:?}");
    run(&mut s, "sketch.edit", json!({"sketch": "Marks"}));
    run(&mut s, "sketch.move_point", json!({"point": "m2", "to": [800, -100]}));
    run(&mut s, "sketch.finish", json!({}));
    let members = member_boxes(&mut s);
    assert!(has_box(&members, [0.0, -120.0, -20.0], [800.0, -80.0, 20.0]), "{members:?}");
}

#[test]
fn a_pair_member_keeps_its_name_when_another_pair_goes() {
    let mut s = Session::default();
    box_frame(&mut s);
    let fid = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [upright(), top_rail()]}))["feature"].clone();
    let solidcraft_doc::FeatureKind::FrameMember { names, .. } = member_kind(&s, &fid) else { panic!() };
    assert_eq!(names.keys().collect::<Vec<_>>(), ["pair1", "pair2"]);
    let rail = member_boxes(&mut s).into_iter().find(|(_, (lo, _))| (lo[2] - 380.0).abs() < 1e-6).unwrap();
    assert_eq!(names["pair2"], rail.0);
    let mut kept = top_rail();
    kept["id"] = json!("pair2");
    let params = json!({"profile": tube(), "pairs": [kept], "next_pair": 3});
    run(&mut s, "timeline.redefine", json!({"feature": fid, "command": "frame.member", "params": params}));
    let after = member_boxes(&mut s);
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(after.get(&rail.0), Some(&rail.1), "the rail keeps its name and place: {after:?}");
    let solidcraft_doc::FeatureKind::FrameMember { pairs, next_pair, .. } = member_kind(&s, &fid) else { panic!() };
    assert_eq!(pairs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["pair2"]);
    assert_eq!(next_pair, 3);
}

#[test]
fn an_end_cap_closes_a_pair_member() {
    let mut s = Session::default();
    box_frame(&mut s);
    let fid = run(&mut s, "frame.member", json!({"profile": square_tube(), "pairs": [upright()], "body_name": "Post"}))["feature"].clone();
    let top = face_pick(&s, "Post", [618.5, 0.0, 400.0], [0.0, 0.0, 1.0]);
    let r = run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6}));
    let cap = measured(&mut s, "Post End Cap");
    assert!(near3(cap.2, [580.0, -20.0, 400.0]) && near3(cap.3, [620.0, 20.0, 406.0]), "{cap:?}");
    let solidcraft_doc::FeatureKind::FrameEndCap { ends, .. } = member_kind(&s, &r["feature"]) else { panic!() };
    assert_eq!(ends[0].member.line, "pair1");
    assert_eq!(ends[0].member.feature.0, fid.as_u64().unwrap());
}

#[test]
fn pairs_are_refused_when() {
    let mut s = Session::default();
    box_frame(&mut s);
    let same = json!({"a": {"vertex": [600, 0, 0]}, "b": {"vertex": [600, 0, 0]}});
    let fixed = json!({"a": {"point": [0, 0, 0]}, "b": {"vertex": [600, 0, 400]}});
    let edge = json!({"a": {"vertex": [600, 0, 0]}, "b": {"edge": [300, 0, 0]}});
    let many: Vec<Value> = (0..=1000).map(|_| upright()).collect();
    let with_id = |pair: Value, id: &str| {
        let mut pair = pair;
        pair["id"] = json!(id);
        pair
    };
    for (p, why) in [
        (json!({"profile": tube(), "pairs": [same]}), "no length"),
        (json!({"profile": tube(), "pairs": [fixed]}), "`pairs[0].a` must be a point"),
        (json!({"profile": tube(), "pairs": [upright(), edge]}), "`pairs[1].b` must be a point"),
        (json!({"profile": tube(), "pairs": many}), "at most 1000"),
        (json!({"profile": tube()}), "`sketch`"),
        (json!({"profile": tube(), "pairs": []}), "`pairs`"),
        (json!({"profile": tube(), "pairs": "pair1"}), "`pairs`"),
        (json!({"profile": tube(), "pairs": [{"a": {"vertex": [600, 0, 0]}}]}), "`pairs[0].b`"),
        (json!({"profile": tube(), "pairs": [with_id(upright(), "pair9")], "next_pair": 3}), "pair9"),
        (json!({"profile": tube(), "pairs": [with_id(upright(), "pair1"), with_id(top_rail(), "pair1")], "next_pair": 3}), "pair1"),
        (json!({"profile": tube(), "pairs": [with_id(upright(), "rail")]}), "rail"),
        (json!({"profile": tube(), "pairs": [upright()], "next_pair": -1}), "`next_pair`"),
    ] {
        let err = s.execute("frame.member", &p).unwrap_err().to_string();
        assert!(err.contains(why), "{why}: {err}");
    }
    assert!(member_boxes(&mut s).is_empty(), "nothing was made");
}

#[test]
fn a_pair_whose_point_is_gone_fails_the_feature_naming_it() {
    let mut s = Session::default();
    box_frame(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut s, "sketch.point", json!({"point": [600, 0], "id": "m1"}));
    run(&mut s, "sketch.finish", json!({}));
    let on_mark = json!({"a": {"sketch": "Marks", "point": "m1"}, "b": {"vertex": [600, 0, 400]}});
    let fid = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [on_mark, top_rail()]}))["feature"].as_u64().unwrap();
    let before = member_boxes(&mut s);
    assert_eq!(before.len(), 2, "{before:?}");
    run(&mut s, "sketch.edit", json!({"sketch": "Marks"}));
    run(&mut s, "sketch.delete", json!({"entities": ["m1"]}));
    run(&mut s, "sketch.finish", json!({}));
    let failing = s.model.result(fid).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(failing.contains("pair1"), "{failing}");
    assert!(member_boxes(&mut s).is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(member_boxes(&mut s), before);
}

#[test]
fn a_pair_member_in_a_rotated_component_turns_like_a_line_member() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Tilted", "grounded": false}))["component"].as_u64().unwrap();
    let o = s.doc.occurrence_of(c).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": o, "axis": [1, 0, 0], "angle": "30 deg", "capture": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let wire = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [600, 0, 0]]}))["created"]["wires"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let bar = json!({"kind": "bar", "width": 60, "height": 10});
    run(&mut s, "frame.member", json!({"sketch": "Path", "profile": bar, "body_name": "Line"}));
    let pair = json!({"a": {"sketch": "Path", "point": format!("{wire}:0")}, "b": {"sketch": "Path", "point": format!("{wire}:1")}});
    run(&mut s, "frame.member", json!({"profile": bar, "pairs": [pair], "body_name": "Pair"}));
    let (line, pair) = (measured(&mut s, "Line"), measured(&mut s, "Pair"));
    // Tilted 30° about X with its component: the bar's 60 mm width rises 30 mm out of the XY plane.
    assert!(line.3[2] - line.2[2] > 30.0, "{line:?}");
    assert!(near3(line.2, pair.2) && near3(line.3, pair.3), "{line:?} vs {pair:?}");
}

#[test]
fn a_pasted_frame_member_with_pairs_lands_with_its_source() {
    let mut s = Session::default();
    box_frame(&mut s);
    let fid = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [upright(), top_rail()]}))["feature"].clone();
    let source: Vec<_> = member_boxes(&mut s).into_values().collect();
    run(&mut s, "timeline.copy", json!({"features": [fid]}));
    run(&mut s, "timeline.paste", json!({}));
    let all: Vec<_> = member_boxes(&mut s).into_values().collect();
    assert_eq!(all.len(), 4, "{all:?}");
    for (lo, hi) in &source {
        assert_eq!(all.iter().filter(|(l, h)| near3(*l, *lo) && near3(*h, *hi)).count(), 2, "{all:?}");
    }
}

/// The stored `pairs` of a frame member, as JSON.
fn stored_pairs(s: &Session, id: &Value) -> Value {
    serde_json::to_value(&s.doc.feature(id.as_u64().unwrap()).unwrap().kind).unwrap()["pairs"].clone()
}

#[test]
fn editing_a_frame_member_keeps_pair_ids_and_never_reuses_one() {
    let mut s = Session::default();
    box_frame(&mut s);
    let fid = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [upright(), top_rail()]}))["feature"].clone();
    let before = stored_pairs(&s, &fid);
    let solidcraft_doc::FeatureKind::FrameMember { names, .. } = member_kind(&s, &fid) else { panic!() };
    // timeline.edit: the feature is edited in place, so a removed pair's id stays spent.
    run(&mut s, "timeline.edit", json!({"feature": fid, "set": {"pairs": [before[1].clone()]}}));
    let solidcraft_doc::FeatureKind::FrameMember { pairs, next_pair, names: after, .. } = member_kind(&s, &fid) else { panic!() };
    assert_eq!(pairs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["pair2"]);
    assert_eq!(serde_json::to_value(&pairs[0]).unwrap(), before[1]);
    assert_eq!(next_pair, 3);
    assert_eq!(after["pair2"], names["pair2"]);
    // timeline.redefine without `next_pair`: the same.
    let kept = json!({"id": "pair2", "a": top_rail()["a"], "b": top_rail()["b"]});
    let params = json!({"profile": tube(), "pairs": [kept, upright()]});
    run(&mut s, "timeline.redefine", json!({"feature": fid, "command": "frame.member", "params": params}));
    let solidcraft_doc::FeatureKind::FrameMember { pairs, next_pair, .. } = member_kind(&s, &fid) else { panic!() };
    assert_eq!(pairs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["pair2", "pair3"]);
    assert_eq!(next_pair, 4);
    // Dropping the newest pair and adding another still never reuses `pair3`.
    let params = json!({"profile": tube(), "pairs": [{"id": "pair2", "a": top_rail()["a"], "b": top_rail()["b"]}]});
    run(&mut s, "timeline.redefine", json!({"feature": fid, "command": "frame.member", "params": params}));
    let params = json!({"profile": tube(), "pairs": [{"id": "pair2", "a": top_rail()["a"], "b": top_rail()["b"]}, upright()]});
    run(&mut s, "timeline.redefine", json!({"feature": fid, "command": "frame.member", "params": params}));
    let solidcraft_doc::FeatureKind::FrameMember { pairs, next_pair, .. } = member_kind(&s, &fid) else { panic!() };
    assert_eq!(pairs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["pair2", "pair4"]);
    assert_eq!(next_pair, 5);
}

#[test]
fn a_member_id_used_twice_is_refused() {
    let mut s = Session::default();
    box_frame(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rails"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 500]], "ids": ["pair1"]}));
    run(&mut s, "sketch.finish", json!({}));
    let e =
        s.execute("frame.member", &json!({"sketch": "Rails", "lines": ["pair1"], "profile": tube(), "pairs": [upright()]})).unwrap_err().to_string();
    assert!(e.contains("`pair1` is used twice"), "{e}");
}

/// The rail along the box's bottom front edge, as `pairs` takes it.
fn bottom_rail() -> Value {
    json!({"a": {"vertex": [0, 0, 0]}, "b": {"vertex": [600, 0, 0]}})
}

fn remove(s: &mut Session, members: Value) -> Value {
    run(s, "frame.remove_member", json!({ "members": members }))
}

#[test]
fn removing_a_pair_member_takes_out_its_pair() {
    let mut s = Session::default();
    box_frame(&mut s);
    // The upright and the top rail share the corner (600, 0, 400).
    let fid = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [upright(), top_rail()]}))["feature"].clone();
    let solidcraft_doc::FeatureKind::FrameMember { names, .. } = member_kind(&s, &fid) else { panic!() };
    let rail = member_boxes(&mut s).into_iter().find(|(name, _)| *name == names["pair2"]).unwrap();
    let stored = stored_pairs(&s, &fid);
    let r = remove(&mut s, json!([{"feature": fid, "line": "pair1"}]));
    assert_eq!(r["feature"], fid, "{r}");
    let solidcraft_doc::FeatureKind::FrameMember { pairs, names: after, next_pair, .. } = member_kind(&s, &fid) else { panic!() };
    assert_eq!(pairs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["pair2"]);
    assert_eq!(stored_pairs(&s, &fid), json!([stored[1]]), "pair2, the shared point with it, is as it was");
    assert_eq!(after.keys().collect::<Vec<_>>(), ["pair2"]);
    assert_eq!(after["pair2"], names["pair2"]);
    assert_eq!(next_pair, 3, "a removed pair's id is never given again");
    let members = member_boxes(&mut s);
    assert_eq!(members.len(), 1, "{members:?}");
    assert_eq!(members.get(&rail.0), Some(&rail.1), "the rail keeps its name and place: {members:?}");
}

#[test]
fn removing_a_line_member_lists_the_other_lines() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let fid = run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube()}))["feature"].clone();
    let before = boxes(&mut s);
    let bottom = line_at_y(&s, "Frame", 0.0);
    remove(&mut s, json!([{"feature": fid, "line": bottom}]));
    let solidcraft_doc::FeatureKind::FrameMember { lines, names, path_sketch, .. } = member_kind(&s, &fid) else { panic!() };
    let others: Vec<String> = sketch_lines(&s, "Frame").into_iter().map(|l| l.0).filter(|id| *id != bottom).collect();
    assert_eq!(lines, others);
    assert!(path_sketch.is_some());
    assert!(!names.contains_key(&bottom), "{names:?}");
    let after = boxes(&mut s);
    assert_eq!(after.len(), 3, "{after:?}");
    for (name, bb) in &after {
        assert_eq!(before.get(name), Some(bb), "{name} moved or was renamed: {before:?} → {after:?}");
    }
    assert_eq!(sketch_lines(&s, "Frame").len(), 4, "the line stays in its sketch");
}

#[test]
fn removing_the_last_member_deletes_the_frame_member() {
    let mut s = Session::default();
    box_frame(&mut s);
    let made = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [upright()]}));
    let fid = made["feature"].clone();
    let kind = member_kind(&s, &fid);
    let undo_steps = s.undo.len();
    let r = remove(&mut s, json!([{"feature": made["name"], "line": "pair1"}]));
    assert_eq!(r["deleted"], made["name"], "{r}");
    assert_eq!(s.undo.len(), undo_steps + 1, "one undo step");
    assert!(s.doc.feature(fid.as_u64().unwrap()).is_none());
    assert!(member_boxes(&mut s).is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(member_kind(&s, &fid), kind, "one undo step brings it back, its member and name too");
    assert_eq!(member_boxes(&mut s).len(), 1);
}

#[test]
fn removing_every_line_of_a_mixed_frame_member_keeps_its_pairs() {
    let mut s = Session::default();
    box_frame(&mut s);
    let bottom = line_at_y(&s, "Base", 0.0);
    let fid = run(&mut s, "frame.member", json!({"sketch": "Base", "lines": [bottom], "profile": tube(), "pairs": [upright()]}))["feature"].clone();
    remove(&mut s, json!([{"feature": fid, "line": bottom}]));
    let solidcraft_doc::FeatureKind::FrameMember { lines, path_sketch, pairs, .. } = member_kind(&s, &fid) else { panic!() };
    assert!(lines.is_empty() && path_sketch.is_none(), "no lines left, not every line: {lines:?} {path_sketch:?}");
    assert_eq!(pairs.len(), 1);
    assert_eq!(member_boxes(&mut s).len(), 1);
}

#[test]
fn undo_and_redo_of_remove_tube() {
    let mut s = Session::default();
    box_frame(&mut s);
    let fid = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [upright(), top_rail()]}))["feature"].clone();
    let before = member_kind(&s, &fid);
    let undo_steps = s.undo.len();
    remove(&mut s, json!([{"feature": fid, "line": "pair1"}]));
    assert_eq!(s.undo.len(), undo_steps + 1, "one undo step");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(member_kind(&s, &fid), before, "both members, pair1's name back");
    assert_eq!(member_boxes(&mut s).len(), 2);
    run(&mut s, "edit.redo", json!({}));
    let solidcraft_doc::FeatureKind::FrameMember { pairs, .. } = member_kind(&s, &fid) else { panic!() };
    assert_eq!(pairs.len(), 1);
    assert_eq!(member_boxes(&mut s).len(), 1);
}

#[test]
fn an_end_cap_on_a_removed_member_reports_a_broken_reference() {
    let mut s = Session::default();
    box_frame(&mut s);
    let fid =
        run(&mut s, "frame.member", json!({"profile": square_tube(), "pairs": [upright(), bottom_rail()], "body_name": "Post"}))["feature"].clone();
    let top = face_pick(&s, "Post", [618.5, 0.0, 400.0], [0.0, 0.0, 1.0]);
    let cap = run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6}))["feature"].as_u64().unwrap();
    remove(&mut s, json!([{"feature": fid, "line": "pair1"}]));
    assert!(s.doc.feature(cap).is_some(), "the End Cap is not deleted");
    let error = s.model.result(cap).and_then(|r| r.error.clone());
    assert!(error.is_some(), "the End Cap shows its broken reference");
}

#[test]
fn remove_member_refuses() {
    let mut s = Session::default();
    box_frame(&mut s);
    let a = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [upright()]}))["feature"].clone();
    let b = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [top_rail()]}))["feature"].clone();
    let doc = s.doc.clone();
    let undo_steps = s.undo.len();
    let many: Vec<Value> = (0..=1000).map(|_| json!({"feature": a, "line": "pair1"})).collect();
    for (p, why) in [
        (json!({"members": [{"feature": "Nowhere", "line": "pair1"}]}), "Nowhere"),
        (json!({"members": [{"feature": "Box", "line": "pair1"}]}), "not a Frame Member"),
        (json!({"members": [{"feature": a, "line": "pair9"}]}), "pair9"),
        (json!({"members": [{"feature": a, "line": "pair1"}, {"feature": b, "line": "pair1"}]}), "one Frame Member"),
        (json!({"members": []}), "`members`"),
        (json!({}), "`members`"),
        (json!({"members": many}), "1000"),
        (json!({"members": [{"feature": a}]}), "`members[0]`"),
    ] {
        let err = s.execute("frame.remove_member", &p).unwrap_err().to_string();
        assert!(err.contains(why), "{why}: {err}");
    }
    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), serde_json::to_value(&*doc).unwrap(), "nothing changed");
    assert_eq!(s.undo.len(), undo_steps);
}

/// The bounding boxes of the bodies feature `fid` made, by name.
fn feature_boxes(s: &mut Session, fid: u64) -> std::collections::BTreeMap<String, ([f64; 3], [f64; 3])> {
    let made: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == fid).map(|b| b.name.clone()).collect();
    boxes(s).into_iter().filter(|(name, _)| made.contains(name)).collect()
}

/// A pasted Frame Member names its tubes by position: removing one, by Remove Tube or by Edit
/// Feature, leaves every other tube its name, so what refers to them stays on them.
#[test]
fn removing_a_tube_from_a_pasted_frame_member_keeps_the_other_tubes_names() {
    let mut s = Session::default();
    box_frame(&mut s);
    let fid = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [upright(), top_rail(), bottom_rail()]}))["feature"].clone();
    run(&mut s, "timeline.copy", json!({"features": [fid]}));
    let copy = run(&mut s, "timeline.paste", json!({}))["pasted"][0]["id"].as_u64().unwrap();
    assert!(!s.doc.feature(copy).unwrap().body_names.is_empty(), "a copy names its bodies by position");
    let before = feature_boxes(&mut s, copy);
    assert_eq!(before.len(), 3, "{before:?}");
    remove(&mut s, json!([{"feature": copy, "line": "pair1"}]));
    let after = feature_boxes(&mut s, copy);
    assert_eq!(after.len(), 2, "{after:?}");
    for (name, bb) in &after {
        assert_eq!(before.get(name), Some(bb), "{name} moved or was renamed: {before:?} → {after:?}");
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(feature_boxes(&mut s, copy), before);
    // Edit Feature dropping the first pair: the same.
    let kept = |pair: Value, id: &str| {
        let mut pair = pair;
        pair["id"] = json!(id);
        pair
    };
    let params = json!({"profile": tube(), "pairs": [kept(top_rail(), "pair2"), kept(bottom_rail(), "pair3")]});
    run(&mut s, "timeline.redefine", json!({"feature": copy, "command": "frame.member", "params": params}));
    let after = feature_boxes(&mut s, copy);
    assert_eq!(after.len(), 2, "{after:?}");
    for (name, bb) in &after {
        assert_eq!(before.get(name), Some(bb), "{name} moved or was renamed: {before:?} → {after:?}");
    }
}

/// #42185: so does one whose tube passes a crossing whole, its side not covered by the tube it crosses (`b`, 60 tall,
/// over `a` turned to 40).
#[test]
fn removing_a_tube_from_a_pasted_frame_with_a_notched_crossing_keeps_the_other_tubes_names() {
    let mut s = Session::default();
    crossing_and_one_apart(&mut s);
    let profile = json!({"kind": "rect_tube", "width": 40, "height": 60, "wall": 3});
    let fid = run(&mut s, "frame.member", json!({"sketch": "F", "profile": profile, "corner": "auto", "turns": {"a": 90}}))["feature"].clone();
    run(&mut s, "timeline.copy", json!({"features": [fid]}));
    let copy = run(&mut s, "timeline.paste", json!({}))["pasted"][0]["id"].as_u64().unwrap();
    let before = feature_boxes(&mut s, copy);
    assert_eq!(before.len(), 3, "{before:?}");
    remove(&mut s, json!([{"feature": copy, "line": "a"}]));
    let after = feature_boxes(&mut s, copy);
    assert_eq!(after.len(), 2, "{after:?}");
    for (name, bb) in &after {
        assert!(before.get(name).is_some_and(|b| near3(b.0, bb.0) && near3(b.1, bb.1)), "{name} moved or was renamed: {before:?} → {after:?}");
    }
}

/// The sketch `F` of the tests below: `b` crosses `a`, and `c` stands apart.
fn crossing_and_one_apart(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "F"}));
    for (id, a, b) in [("a", [0, 0], [600, 0]), ("b", [300, -200], [300, 200]), ("c", [800, 0], [800, 300])] {
        run(s, "sketch.line", json!({"points": [a, b], "ids": [id]}));
    }
    run(s, "sketch.finish", json!({}));
}

/// #42185: a later frame's end is fitted to the tubes after one that passes a crossing whole.
#[test]
fn an_end_is_fitted_to_an_earlier_tube_listed_after_a_notched_crossing() {
    let mut s = Session::default();
    crossing_and_one_apart(&mut s);
    let profile = json!({"kind": "rect_tube", "width": 40, "height": 60, "wall": 3});
    run(&mut s, "frame.member", json!({"sketch": "F", "profile": profile, "corner": "auto", "turns": {"a": 90}}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[800, 150], [1100, 150]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Rail", "profile": tube(), "corner": "auto", "fit_ends": true, "body_name": "Rail"}));
    let start = boxes(&mut s).into_iter().find(|(n, _)| n.starts_with("Rail")).unwrap().1.0[0];
    assert!((start - 820.0).abs() < 1e-6, "the rail starts at the side of `c`: {start}");
}

/// #42185: a pasted frame whose crossing tube was split keeps its other tubes' names when that tube becomes whole.
#[test]
fn a_pasted_frame_keeps_its_names_when_a_split_tube_becomes_whole() {
    let mut s = Session::default();
    crossing_and_one_apart(&mut s);
    let profile = json!({"kind": "rect_tube", "width": 40, "height": 60, "wall": 3});
    let params = json!({"sketch": "F", "profile": profile, "corner": "auto"});
    let fid = run(&mut s, "frame.member", params.clone())["feature"].clone();
    run(&mut s, "timeline.copy", json!({"features": [fid]}));
    let copy = run(&mut s, "timeline.paste", json!({}))["pasted"][0]["id"].as_u64().unwrap();
    let before = feature_boxes(&mut s, copy);
    assert_eq!(before.len(), 4, "{before:?}");
    // As a design saved while the tube was split is rebuilt.
    let feature = s.doc_mut().feature_mut(copy).unwrap();
    let solidcraft_doc::FeatureKind::FrameMember { turns, .. } = &mut feature.kind else { panic!() };
    turns.insert("a".into(), 90.0);
    s.refresh();
    let after = feature_boxes(&mut s, copy);
    assert_eq!(after.len(), 3, "{after:?}");
    let c = |all: &std::collections::BTreeMap<String, ([f64; 3], [f64; 3])>| all.iter().find(|(_, b)| b.0[0] > 700.0).unwrap().0.clone();
    assert_eq!(c(&after), c(&before), "{before:?} → {after:?}");
    // Removing a tube still finds each by its name.
    remove(&mut s, json!([{"feature": copy, "line": "a"}]));
    let left = feature_boxes(&mut s, copy);
    assert_eq!((left.len(), c(&left)), (2, c(&before)), "{left:?}");
}

/// #42812: a later tube that runs through an earlier one is cut where they cross and kept on both sides, however near
/// its ends are, the middle of its line inside the earlier tube included.
#[test]
fn a_later_tube_through_an_earlier_one_keeps_both_its_sides() {
    let square = json!({"kind": "rect_tube", "width": 60, "height": 60, "wall": 3, "outer_radius": 0});
    // Its line, and how far below and above the rail (y -30 to 30) the tube reaches.
    for (a, b) in [([200.0, -55.0], [200.0, 55.0]), ([200.0, -50.0], [200.0, 58.0]), ([270.0, -75.0], [130.0, 75.0]), ([110.0, 60.0], [290.0, -60.0])]
    {
        for corner in ["auto", "butt", "mitre"] {
            for gap in [0.0, 2.0] {
                let mut s = Session::default();
                for (name, p, q) in [("F", [0.0, 0.0], [400.0, 0.0]), ("G", a, b)] {
                    run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
                    run(&mut s, "sketch.line", json!({"points": [p, q]}));
                    run(&mut s, "sketch.finish", json!({}));
                }
                run(&mut s, "frame.member", json!({"sketch": "F", "profile": square, "corner": corner}));
                let later = json!({"sketch": "G", "profile": square, "corner": corner, "fit_ends": true, "gap": gap});
                let fid = run(&mut s, "frame.member", later)["feature"].as_u64().unwrap();
                let what = format!("{a:?} {b:?} {corner} gap {gap}");
                let made = feature_boxes(&mut s, fid);
                assert_eq!(made.len(), 2, "{what}: {made:?}");
                let side = 30.0 + gap;
                assert!(made.values().any(|b| (b.1[1] + side).abs() < 1e-3), "{what}: none below: {made:?}");
                assert!(made.values().any(|b| (b.0[1] - side).abs() < 1e-3), "{what}: none above: {made:?}");
            }
        }
    }
}

/// #42812: so is one that runs through a joint of two earlier tubes, clear of both at its ends.
#[test]
fn a_later_tube_through_an_earlier_joint_keeps_both_its_sides() {
    let square = |size: f64| json!({"kind": "rect_tube", "width": size, "height": size, "wall": 3, "outer_radius": 0});
    let corner = [([0.0, 0.0], [400.0, 0.0]), ([400.0, 0.0], [400.0, 300.0])];
    let tee = [([0.0, 0.0], [400.0, 0.0]), ([200.0, 0.0], [200.0, 300.0])];
    for (what, first, (a, b), (w, v)) in [
        ("corner", corner, ([468.8, -57.96], [311.2, 57.96]), (40.0, 60.0)),
        ("tee", tee, ([324.88, -61.83], [75.12, 61.83]), (25.0, 80.0)),
        ("tee, equal", tee, ([260.0, -60.0], [140.0, 60.0]), (40.0, 40.0)),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "F"}));
        for (p, q) in first {
            run(&mut s, "sketch.line", json!({"points": [p, q]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "G"}));
        run(&mut s, "sketch.line", json!({"points": [a, b]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "frame.member", json!({"sketch": "F", "profile": square(w), "corner": "auto"}));
        let later = json!({"sketch": "G", "profile": square(v), "corner": "auto", "fit_ends": true});
        let fid = run(&mut s, "frame.member", later)["feature"].as_u64().unwrap();
        let made = feature_boxes(&mut s, fid);
        let (low, high) = made.values().fold((0.0f64, 0.0f64), |(lo, hi), b| (lo.min(b.0[1]), hi.max(b.1[1])));
        assert!(low < a[1] && high > b[1], "{what}: {made:?}");
        assert!(overlap_all(&mut s) < 1e-3, "{what}: {made:?}");
    }
}

/// #42812: so is one deeper than the rail that crosses it away from the middle of its line.
#[test]
fn a_later_tube_crossing_off_its_middle_keeps_both_its_ends() {
    let tube = |w: f64, h: f64| json!({"kind": "rect_tube", "width": w, "height": h, "wall": 3, "outer_radius": 0});
    let bar = json!({"kind": "bar", "width": 60, "height": 60});
    for (rail, brace, corner, a, b) in [
        (tube(25.0, 25.0), bar, "butt", [107.09, -163.36], [362.92, 99.64]),
        (tube(25.0, 38.0), tube(60.0, 60.0), "auto", [281.34, -137.09], [160.9, 84.72]),
        // A slanted end just clear of the rail, its short side still beside it.
        (tube(40.0, 40.0), tube(60.0, 60.0), "auto", [100.0, -100.0], [225.0, 25.0]),
        // The rail ends in the later tube's bore.
        (tube(25.0, 25.0), tube(80.0, 80.0), "butt", [508.09, -123.84], [271.91, 123.84]),
    ] {
        let mut s = Session::default();
        for (name, p, q) in [("F", [0.0, 0.0], [400.0, 0.0]), ("G", a, b)] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
            run(&mut s, "sketch.line", json!({"points": [p, q]}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "frame.member", json!({"sketch": "F", "profile": rail, "corner": corner}));
        let later = json!({"sketch": "G", "profile": &brace, "corner": corner, "fit_ends": true});
        let fid = run(&mut s, "frame.member", later)["feature"].as_u64().unwrap();
        let made = feature_boxes(&mut s, fid);
        let (low, high) = made.values().fold((0.0f64, 0.0f64), |(lo, hi), b| (lo.min(b.0[1]), hi.max(b.1[1])));
        // Its square ends reach past its line's by half its width along the line's slope.
        let (dx, dy): (f64, f64) = (b[0] - a[0], b[1] - a[1]);
        let past = brace["width"].as_f64().unwrap() / 2.0 * dx.abs() / (dx * dx + dy * dy).sqrt();
        assert!((low - (a[1] - past)).abs() < 1e-3 && (high - (b[1] + past)).abs() < 1e-3, "{made:?}");
        assert!(overlap_all(&mut s) < 1e-3, "{made:?}");
    }
}

/// #42812: `frame-fit-ends-side-lost-0.75.0.sc`, saved by 0.75.0: a 60 mm tube over a 25 mm rail, both its ends lost. It
/// opens as saved and says that it came out differently, and Undo shows it rebuilt with both.
#[test]
fn a_frame_that_lost_its_sides_saved_by_0_75_0_is_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/frame-fit-ends-side-lost-0.75.0.sc");
    let mut s = Session::default();
    let reply = run(&mut s, "doc.open", json!({"path": path}));
    let reach = |s: &mut Session| boxes(s).values().fold(0.0f64, |hi, b| hi.max(b.1[1]));
    let saved = reach(&mut s);
    assert!(saved < 13.0, "as 0.75.0 saved it: {saved}");
    let said = format!("{reply} {}", s.settle_recheck(true).join(" "));
    assert!(said.contains("came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = reach(&mut s);
    assert!((rebuilt - (66.0 + 30.0 * std::f64::consts::FRAC_1_SQRT_2)).abs() < 1e-3, "{rebuilt}");
}

/// #42812: one deeper than the earlier tube it runs through is notched over it, and keeps both its ends.
#[test]
fn a_later_tube_deeper_than_the_one_it_runs_through_keeps_both_its_ends() {
    let square = |size: f64| json!({"kind": "rect_tube", "width": size, "height": size, "wall": 3, "outer_radius": 0});
    let mut s = Session::default();
    for (name, p, q) in [("F", [0.0, 0.0], [400.0, 0.0]), ("G", [134.0, -66.0], [266.0, 66.0])] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.line", json!({"points": [p, q]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "frame.member", json!({"sketch": "F", "profile": square(25.0), "corner": "auto"}));
    let fid =
        run(&mut s, "frame.member", json!({"sketch": "G", "profile": square(60.0), "corner": "auto", "fit_ends": true}))["feature"].as_u64().unwrap();
    let made = feature_boxes(&mut s, fid);
    let (low, high) = made.values().fold((0.0f64, 0.0f64), |(lo, hi), b| (lo.min(b.0[1]), hi.max(b.1[1])));
    let end = 66.0 + 30.0 * std::f64::consts::FRAC_1_SQRT_2;
    assert!((low + end).abs() < 1e-3 && (high - end).abs() < 1e-3, "{made:?}");
    assert!(overlap_all(&mut s) < 1e-3, "{made:?}");
}

/// A removed pair's id is never given again: not by an Edit Feature that names a lower
/// `next_pair`, not by a new Frame Member that names ids, and `timeline.edit` can't lower it.
#[test]
fn a_removed_pair_id_cannot_be_brought_back() {
    let mut s = Session::default();
    box_frame(&mut s);
    let fid = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [upright(), top_rail()]}))["feature"].clone();
    remove(&mut s, json!([{"feature": fid, "line": "pair1"}]));
    let kept = json!({"id": "pair2", "a": top_rail()["a"], "b": top_rail()["b"]});
    let params = json!({"profile": tube(), "pairs": [kept, upright()], "next_pair": 1});
    run(&mut s, "timeline.redefine", json!({"feature": fid, "command": "frame.member", "params": params}));
    let solidcraft_doc::FeatureKind::FrameMember { pairs, next_pair, .. } = member_kind(&s, &fid) else { panic!() };
    assert_eq!(pairs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["pair2", "pair3"]);
    assert_eq!(next_pair, 4);
    let mut given = upright();
    given["id"] = json!("pair1");
    let e = s.execute("frame.member", &json!({"profile": tube(), "pairs": [given]})).unwrap_err().to_string();
    assert!(e.contains("given by the command"), "{e}");
    let doc = s.doc.clone();
    let mut past = stored_pairs(&s, &fid)[1].clone();
    past["id"] = json!("pair4");
    for set in [json!({"next_pair": 2}), json!({"next_pair": 3}), json!({"pairs": [past]})] {
        let e = s.execute("timeline.edit", &json!({"feature": fid, "set": set})).unwrap_err().to_string();
        assert!(e.contains("next_pair"), "{set}: {e}");
    }
    // Nor by naming it: neither edit gives the removed `pair1` to another tube.
    let mut revived = stored_pairs(&s, &fid)[1].clone();
    revived["id"] = json!("pair1");
    let e = s.execute("timeline.edit", &json!({"feature": fid, "set": {"pairs": [revived]}})).unwrap_err().to_string();
    assert!(e.contains("`pair1` was removed"), "{e}");
    let params = json!({"profile": tube(), "pairs": [{"id": "pair1", "a": upright()["a"], "b": upright()["b"]}]});
    let e = s.execute("timeline.redefine", &json!({"feature": fid, "command": "frame.member", "params": params})).unwrap_err().to_string();
    assert!(e.contains("`pair1` was removed"), "{e}");
    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), serde_json::to_value(&*doc).unwrap(), "nothing changed");
}

/// A pair on a vertex of a body in another component follows that component when its
/// occurrence moves: the cached member is not served at its old place.
#[test]
fn a_pair_member_follows_a_vertex_in_a_moved_component() {
    let mut s = Session::default();
    let b = run(&mut s, "component.create", json!({"name": "B", "grounded": false}))["component"].as_u64().unwrap();
    box_frame(&mut s);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [upright()]}));
    let members = member_boxes(&mut s);
    assert!(has_box(&members, [580.0, -20.0, 0.0], [620.0, 20.0, 400.0]), "{members:?}");
    let o = s.doc.occurrence_of(b).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": o, "translate": [0, 0, 100]}));
    let members = member_boxes(&mut s);
    assert!(has_box(&members, [580.0, -20.0, 100.0], [620.0, 20.0, 500.0]), "the upright moved with B: {members:?}");
    let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(member_boxes(&mut cold), members, "as a model built from scratch");
}

/// In a rotated component a pair between two body vertices comes out as the 3D sketch line
/// member between the same points does, turned the same way.
#[test]
fn a_vertex_pair_in_a_rotated_component_turns_like_a_line_member() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Tilted", "grounded": false}))["component"].as_u64().unwrap();
    box_frame(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 400], [600, 0, 400]]}));
    run(&mut s, "sketch.finish", json!({}));
    let bar = json!({"kind": "bar", "width": 60, "height": 10});
    run(&mut s, "frame.member", json!({"sketch": "Path", "profile": bar, "body_name": "Line"}));
    run(&mut s, "frame.member", json!({"profile": bar, "pairs": [top_rail()], "body_name": "Pair"}));
    let o = s.doc.occurrence_of(c).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": o, "axis": [1, 0, 0], "angle": "30 deg"}));
    let (line, pair) = (measured(&mut s, "Line"), measured(&mut s, "Pair"));
    // Tilted 30° about X with its component: the bar's 60 mm width rises 30 mm out of the XY plane.
    assert!(line.3[2] - line.2[2] > 30.0, "{line:?}");
    assert!(near3(line.2, pair.2) && near3(line.3, pair.3), "{line:?} vs {pair:?}");
}

// ---------------------------------------------------------------------------------------------
// Corners of members between pairs of points (#4003, #15705)

/// The frame members' measures, the box left out.
fn members_measured(s: &mut Session) -> Vec<Measured> {
    bodies(s).into_iter().filter(|b| b.0 != "Box").collect()
}

/// The member whose bounding box is `lo`..`hi`.
fn member_at(bs: &[Measured], lo: [f64; 3], hi: [f64; 3]) -> Measured {
    bs.iter().find(|b| near3(b.2, lo) && near3(b.3, hi)).unwrap_or_else(|| panic!("{lo:?}..{hi:?} in {bs:?}")).clone()
}

#[test]
fn two_pair_members_meeting_at_a_point_are_mitred() {
    let mut s = Session::default();
    box_frame(&mut s);
    // The top rail and the upright end together at (600, 0, 400).
    run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [top_rail(), upright()], "corner": "mitre"}));
    let bs = members_measured(&mut s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    // Each runs out to the corner's outer side, where the 45° mitre meets x = 620 and z = 420, and
    // keeps its centreline's volume.
    let rail = member_at(&bs, [0.0, -20.0, 380.0], [620.0, 20.0, 420.0]);
    assert!(rel(rail.1, tube_area() * 600.0) < MEASURED, "{rail:?} vs {}", tube_area() * 600.0);
    let post = member_at(&bs, [580.0, -20.0, 0.0], [620.0, 20.0, 420.0]);
    assert!(rel(post.1, tube_area() * 400.0) < MEASURED, "{post:?} vs {}", tube_area() * 400.0);
}

#[test]
fn a_sketch_line_and_a_pair_member_butt_the_shorter_against_the_longer() {
    let mut s = Session::default();
    box_frame(&mut s);
    // The base's 600 bottom line and the 400 upright end together at (600, 0, 0).
    let bottom = line_at_y(&s, "Base", 0.0);
    let frame = |extra: Value| {
        let mut p = json!({"sketch": "Base", "lines": [bottom], "profile": tube(), "pairs": [upright()]});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    let fid = run(&mut s, "frame.member", frame(json!({"corner": "butt"})))["feature"].as_u64().unwrap();
    let bs = members_measured(&mut s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    // The longer line runs through to the upright's outer face; the upright stops on its top.
    let line = member_at(&bs, [0.0, -20.0, -20.0], [620.0, 20.0, 20.0]);
    assert!(rel(line.1, tube_area() * 620.0) < MEASURED, "{line:?} vs {}", tube_area() * 620.0);
    let post = member_at(&bs, [580.0, -20.0, 20.0], [620.0, 20.0, 400.0]);
    assert!(rel(post.1, tube_area() * 380.0) < MEASURED, "{post:?} vs {}", tube_area() * 380.0);
    // Flipped, by a Mitre frame's override named by the line's and the pair's ids, the pair runs through.
    run(&mut s, "timeline.delete", json!({"feature": fid}));
    let over = json!({"corner": "mitre", "corners": [{"members": ["pair1", bottom], "corner": "butt", "flip": true}]});
    run(&mut s, "frame.member", frame(over));
    let bs = members_measured(&mut s);
    member_at(&bs, [0.0, -20.0, -20.0], [580.0, 20.0, 20.0]);
    member_at(&bs, [580.0, -20.0, -20.0], [620.0, 20.0, 400.0]);
}

#[test]
fn a_tie_runs_the_sketch_line_through_then_the_first_pair() {
    let mut s = Session::default();
    box_frame(&mut s);
    // The 400 left line (along Y) and a 400 post (along Z) at the origin: equally long, equally far
    // from the sketch's X axis. The sketch's line comes before every pair.
    let left = line_at_x(&s, "Base", 0.0);
    let post = json!({"a": {"vertex": [0, 0, 0]}, "b": {"vertex": [0, 0, 400]}});
    run(&mut s, "frame.member", json!({"sketch": "Base", "lines": [left], "profile": tube(), "pairs": [post], "corner": "butt"}));
    let bs = members_measured(&mut s);
    member_at(&bs, [-20.0, -20.0, -20.0], [20.0, 400.0, 20.0]);
    member_at(&bs, [-20.0, -20.0, 20.0], [20.0, 20.0, 400.0]);
    // Two pairs alike (the upright and the 400 top side at (600, 0, 400)): the first runs through.
    let side = json!({"a": {"vertex": [600, 0, 400]}, "b": {"vertex": [600, 400, 400]}});
    for (pairs, through) in [
        (json!([upright(), side]), ([580.0, -20.0, 0.0], [620.0, 20.0, 420.0])),
        (json!([side, upright()]), ([580.0, -20.0, 380.0], [620.0, 400.0, 420.0])),
    ] {
        let fid = run(&mut s, "frame.member", json!({"profile": tube(), "pairs": pairs, "corner": "butt"}))["feature"].as_u64().unwrap();
        let bs = feature_boxes(&mut s, fid);
        assert!(bs.values().any(|b| near3(b.0, through.0) && near3(b.1, through.1)), "{pairs}: {bs:?}");
        run(&mut s, "timeline.delete", json!({"feature": fid}));
    }
}

#[test]
fn removing_a_tube_drops_the_corner_overrides_that_name_it() {
    let mut s = Session::default();
    box_frame(&mut s);
    let bottom = line_at_y(&s, "Base", 0.0);
    let p = json!({"sketch": "Base", "lines": [bottom], "profile": tube(), "pairs": [upright(), top_rail()], "corner": "mitre",
                   "corners": [{"members": [bottom, "pair1"], "corner": "butt"}, {"members": ["pair1", "pair2"], "corner": "butt"}]});
    let fid = run(&mut s, "frame.member", p)["feature"].clone();
    remove(&mut s, json!([{"feature": fid, "line": "pair1"}]));
    let solidcraft_doc::FeatureKind::FrameMember { corners, .. } = member_kind(&s, &fid) else { panic!() };
    assert!(corners.is_empty(), "{corners:?}");
    assert_eq!(member_boxes(&mut s).len(), 2, "the other tubes build: the overrides no longer point at a corner that has gone");
}

// ---------------------------------------------------------------------------------------------
// Auto corners (#4003 stage 2): each joint by its angle, and the frame's own tubes cut to fit

/// A `polyline_frame` of a 400 line along +X to the origin and a 300 line out of it at `theta` degrees, "auto".
fn auto_vee(theta: f64) -> (Session, Result<Value, String>) {
    let t = theta.to_radians();
    polyline_frame(json!([[400, 0], [0, 0], [300.0 * t.det_cos(), 300.0 * t.det_sin()]]), "auto")
}

/// The long (400, reaching x > 300) and the short member of an `auto_vee`.
fn long_and_short(s: &mut Session) -> (Measured, Measured) {
    let bs = bodies(s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    let long = bs.iter().find(|b| b.3[0] > 300.0).unwrap_or_else(|| panic!("{bs:?}")).clone();
    let short = bs.iter().find(|b| b.0 != long.0).unwrap().clone();
    (long, short)
}

#[test]
fn auto_at_20_degrees_is_an_angled_butt() {
    // The 300 leaves at 160°: 20° from running on in line with the 400 (along −X). The table's angled butt.
    let (mut s, r) = auto_vee(160.0);
    r.unwrap();
    let (long, short) = long_and_short(&mut s);
    // The long tube is cut square to its own line at the corner (x = 0), so its box runs x 0…400 and ±20
    // (the half-width) across: [0, −20, −20]…[400, 20, 20], and its volume stays A·400.
    assert!(near3(long.2, [0.0, -20.0, -20.0]) && near3(long.3, [400.0, 20.0, 20.0]), "{long:?}");
    assert!(rel(long.1, tube_area() * 400.0) < MEASURED, "{long:?} vs {}", tube_area() * 400.0);
    // The short tube is cut on that same plane x = 0, square to the long line, keeping x ≤ 0: it sits on the
    // long tube's square end, so its box ends at x = 0 (left square, it would reach 20·sin 20° = 6.84 past it).
    // The plane passes through its line at the corner, through the section's centroid, so its volume is A·300.
    assert!(short.3[0].abs() < 1e-6, "{short:?}");
    assert!(rel(short.1, tube_area() * 300.0) < MEASURED, "{short:?} vs {}", tube_area() * 300.0);
    // The 400 is drawn first, (400,0)→(0,0): the corner is its end and the 300's start.
    let st = s.model.state();
    for (b, role) in [(&long, "corner_end"), (&short, "corner_start")] {
        let names = solidcraft_doc::naming::face_names(st.body(&b.0).unwrap());
        assert!(names.iter().any(|n| n.contains(role)), "{role} in {names:?}");
    }
}

#[test]
fn auto_at_45_and_140_degrees_mitres() {
    for swing in [45.0f64, 140.0] {
        let (mut s, r) = auto_vee(180.0 - swing);
        r.unwrap_or_else(|e| panic!("{swing}: {e}"));
        let (long, short) = long_and_short(&mut s);
        // A mitre's plane passes through both lines at the corner: each keeps A × its line length.
        assert!(rel(long.1, tube_area() * 400.0) < MEASURED, "{swing}: {long:?} vs {}", tube_area() * 400.0);
        assert!(rel(short.1, tube_area() * 300.0) < MEASURED, "{swing}: {short:?} vs {}", tube_area() * 300.0);
        // The inside angle is 180 − swing; the 400 runs past the corner on its outer side (y = −20) to where the
        // bisecting plane meets it: x = −20 / tan(inside / 2): −8.284 at 45°, −54.950 at 140°.
        let reach = -20.0 / ((180.0 - swing).to_radians() / 2.0).det_tan();
        assert!((long.2[0] - reach).abs() < 1e-6, "{swing}: {reach} {long:?}");
    }
    // A swing of 176° (4° inside) is a mitre too sharp to finish, as stage 1 says.
    let (mut s, r) = auto_vee(4.0);
    let e = r.unwrap_err();
    assert!(e.contains("Corner at (0, 0, 0) is too sharp to finish"), "{e}");
    assert!(bodies(&mut s).is_empty());
}

#[test]
fn auto_at_70_90_110_degrees_butts_and_fits() {
    for swing in [70.0f64, 90.0, 110.0] {
        let (mut s, r) = auto_vee(180.0 - swing);
        r.unwrap_or_else(|e| panic!("{swing}: {e}"));
        let (long, short) = long_and_short(&mut s);
        // T, the 400, runs through to U's outer face: h / sin φ = 20 / sin φ past the corner along its line
        // (21.28 at 70° and 110°, 20 at 90°).
        let sn = swing.to_radians().det_sin();
        let t = tube_area() * (400.0 + 20.0 / sn);
        assert!(rel(long.1, t) < MEASURED, "{swing}: T {long:?} vs {t}");
        // U, the 300, is fitted to T's squared-off box: flat on T's near face, a plane 20 from T's line which meets
        // U's line 20 / sin φ from the corner. So U keeps A·(300 − 20 / sin φ).
        let u = tube_area() * (300.0 - 20.0 / sn);
        assert!(rel(short.1, u) < MEASURED, "{swing}: U {short:?} vs {u}");
    }
}

#[test]
fn auto_rectangle_runs_its_long_sides_through() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto"}));
    // As stage 1's Butt rectangle: the 600s run out to the 400s' outer faces (x −20…620, A·640), and the 400s
    // stop on the 600s' near faces (y 20…380, A·360), fitted flat to the squared box tube.
    let (bottom, left) = bottom_and_left(&mut s);
    assert!((bottom.2[0] + 20.0).abs() < 1e-6 && (bottom.3[0] - 620.0).abs() < 1e-6, "{bottom:?}");
    assert!(rel(bottom.1, tube_area() * 640.0) < MEASURED, "{bottom:?} vs {}", tube_area() * 640.0);
    assert!((left.2[1] - 20.0).abs() < 1e-6 && (left.3[1] - 380.0).abs() < 1e-6, "{left:?}");
    assert!(rel(left.1, tube_area() * 360.0) < MEASURED, "{left:?} vs {}", tube_area() * 360.0);
    let st = s.model.state();
    let names = solidcraft_doc::naming::face_names(st.body(&bottom.0).unwrap());
    for role in ["corner_start", "corner_end"] {
        assert!(names.iter().any(|n| n.contains(role)), "{role} in {names:?}");
    }
    // The left's fitted faces are named for the end they finish and the line they fit: (0,400)→(0,0) starts
    // against the top and ends against the bottom.
    let names = solidcraft_doc::naming::face_names(st.body(&left.0).unwrap());
    for (role, y) in [("corner_start", 400.0), ("corner_end", 0.0)] {
        let fits = format!("{role}:{}:face:", line_at_y(&s, "Frame", y));
        assert!(names.iter().any(|n| n.contains(&fits)), "{fits} in {names:?}");
    }
    // In round tube the 400s are fitted, not cut flat: a fishmouth whose tips reach the 600s' centrelines at
    // their sides (y 0…400), A·400 less, at each end, the part inside the 600: stage 1's coped value,
    // A·360 + 2∫(20 − √(400 − z²)) dA = 129458.17.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let round = json!({"kind": "round_tube", "diameter": 40, "wall": 3});
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": round, "corner": "auto"}));
    let (_, left) = bottom_and_left(&mut s);
    assert!(left.2[1].abs() < 1e-3 && (left.3[1] - 400.0).abs() < 1e-3, "{left:?}");
    assert!(rel(left.1, 129_458.17) < MEASURED, "{left:?} vs 129458.17");
}

/// `rectangle_frame` with the profile sketch `Ring`: circles of radius 20 and 17 about its origin.
fn ring_frame(s: &mut Session) {
    rectangle_frame(s);
    run(s, "sketch.create", json!({"plane": "YZ", "name": "Ring"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 17}));
    run(s, "sketch.finish", json!({}));
}

/// Mirror (or a half turn) puts a round section's seam on the frame's outer side, where each 600's flat end
/// touches the 400 fitted to it along the 400's outer side; SMLib's check refused the fitted 400 there ("Face Near
/// missing Seam"). Under Auto each section builds as the unmirrored, unturned one: a picked ring, a round tube and a
/// rectangular tube, with the values of `auto_rectangle_runs_its_long_sides_through`.
#[test]
fn auto_builds_a_mirrored_or_turned_section() {
    let ring = PI * (400.0 - 289.0);
    let picked = json!({"profile_sketch": "Ring", "profiles": [{"point": [18.5, 0]}]});
    let round = json!({"profile": {"kind": "round_tube", "diameter": 40, "wall": 3}});
    // (section, its area, the 400s' y range and volume): fishmouthed to the 600s' centrelines in a round section,
    // flat on their near faces in the rectangular tube.
    let sections = [
        (picked, ring, (0.0, 400.0), 129_458.17),
        (round, ring, (0.0, 400.0), 129_458.17),
        (json!({"profile": tube()}), tube_area(), (20.0, 380.0), tube_area() * 360.0),
    ];
    for (section, area, (y0, y1), short) in sections {
        for variant in [json!({"mirror": true}), json!({"angle": "180 deg"})] {
            let mut s = Session::default();
            ring_frame(&mut s);
            let mut p = json!({"sketch": "Frame", "corner": "auto"});
            for (k, v) in section.as_object().unwrap().iter().chain(variant.as_object().unwrap()) {
                p[k] = v.clone();
            }
            if let Err(e) = s.execute("frame.member", &p) {
                panic!("{p}: {e}");
            }
            assert_eq!(bodies(&mut s).len(), 4, "{p}");
            let (bottom, left) = bottom_and_left(&mut s);
            assert!(near3(bottom.2, [-20.0, -20.0, -20.0]) && near3(bottom.3, [620.0, 20.0, 20.0]), "{p}: {bottom:?}");
            assert!(rel(bottom.1, area * 640.0) < MEASURED, "{p}: {bottom:?} vs {}", area * 640.0);
            assert!((left.2[1] - y0).abs() < 1e-3 && (left.3[1] - y1).abs() < 1e-3, "{p}: {left:?}");
            assert!(rel(left.1, short) < MEASURED, "{p}: {left:?} vs {short}");
        }
    }
}

/// The New Frame Member dialog's picked ring, anchored at its bottom, turned 15° and mirrored (stage 1's dialog test
/// `a_picked_section_and_the_placement`), builds under Auto: a ring mirrored is the same ring, so each member is the
/// unmirrored one's, to the volume and the box.
#[test]
fn auto_builds_the_dialogs_mirrored_picked_ring() {
    let build = |mirror: bool| {
        let mut s = Session::default();
        ring_frame(&mut s);
        let p = json!({"sketch": "Frame", "profile_sketch": "Ring", "profiles": [{"point": [18.5, 0]}], "corner": "auto",
                       "anchor": "bottom", "angle": "15 deg", "mirror": mirror, "body_name": "Rail"});
        if let Err(e) = s.execute("frame.member", &p) {
            panic!("{p}: {e}");
        }
        bodies(&mut s)
    };
    let (mirrored, plain) = (build(true), build(false));
    let names: Vec<&str> = mirrored.iter().map(|b| b.0.as_str()).collect();
    assert_eq!(names, ["Rail", "Rail (2)", "Rail (3)", "Rail (4)"]);
    for (m, p) in mirrored.iter().zip(&plain) {
        assert!(m.0 == p.0 && rel(m.1, p.1) < MEASURED && near3(m.2, p.2) && near3(m.3, p.3), "{m:?} vs {p:?}");
    }
}

/// The 600 × 400 rectangle `Frame` with a cross-member from (300, 0) to (300, 400).
fn cross_member_frame(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]}));
    run(s, "sketch.line", json!({"points": [[300, 0], [300, 400]]}));
    run(s, "sketch.finish", json!({}));
}

/// #42185: where a crossing cuts a line, and at a T, its pieces end at the sides of a tube offset from its own line,
/// with Auto and with Butt.
#[test]
fn crossed_tubes_end_at_a_tube_offset_from_its_line() {
    let cross = [("a", [0.0, 0.0], [600.0, 0.0]), ("b", [300.0, -200.0], [300.0, 200.0])];
    let tee = [cross[0], ("b", [300.0, 0.0], [300.0, 200.0])];
    for corner in ["auto", "butt"] {
        for off in [0.0, 10.0, 25.0, 60.0, -25.0] {
            let (sides, what) = ([off - 20.0, off + 20.0], format!("{corner} {off}"));
            let (tubes, over) = offset_corner(corner, 40.0, [off, 0.0], &cross);
            let ends: Vec<[f64; 2]> = tubes.iter().skip(1).map(|t| [t.0[1], t.1[1]]).collect();
            assert!(over.abs() < 1e-3 && ends.len() == 2, "{what}: {over} {tubes:?}");
            for (got, want) in ends.as_flattened().iter().zip([-200.0, sides[0], sides[1], 200.0]) {
                assert!((got - want).abs() < 1e-6, "{what}: {ends:?}");
            }
            let (tubes, over) = offset_corner(corner, 40.0, [off, 0.0], &tee);
            assert!(over.abs() < 1e-3 && (tubes[1].0[1] - sides[1]).abs() < 1e-6, "{what}: {over} {tubes:?}");
        }
    }
}

/// #42185: a tube is cut where the offset tube crosses it, not where their lines cross: near its end, beside a third
/// tube, and past the end of the offset one, which it then doesn't meet. Lengths of wall per line, in order.
#[test]
fn a_crossing_cuts_a_tube_where_the_offset_tube_is() {
    let a = ("a", [0.0, 0.0], [600.0, 0.0]);
    let b = ("b", [300.0, -200.0], [300.0, 200.0]);
    type Case<'a> = (&'a str, f64, Vec<(&'a str, [f64; 2], [f64; 2])>, Vec<f64>);
    let cases: [Case; 6] = [
        ("control", 100.0, vec![a, b], vec![600.0, 280.0, 80.0]),
        ("short piece", 100.0, vec![a, ("b", [300.0, -30.0], [300.0, 200.0])], vec![600.0, 110.0, 80.0]),
        ("three tubes", 100.0, vec![a, b, ("c", [100.0, -200.0], [500.0, 200.0])], vec![600.0, 396.0, 171.7, 113.1, 80.0, 51.7]),
        ("past the end", 100.0, vec![a, ("c", [230.0, -200.0], [-170.0, 200.0])], vec![600.0, 565.7]),
        ("short tube at a corner", -100.0, vec![a, ("b", [600.0, 0.0], [600.0, 30.0])], vec![620.0, 110.0]),
        ("short tube at a side", -100.0, vec![a, ("b", [300.0, 0.0], [300.0, 30.0])], vec![600.0, 110.0]),
    ];
    for (name, off, lines, lengths) in &cases {
        for corner in ["auto", "butt"] {
            let (tubes, over) = offset_corner(corner, 40.0, [*off, 0.0], lines);
            let mut got: Vec<f64> = tubes.iter().map(|t| t.2 / 444.0).collect();
            got.sort_by(|p, q| q.total_cmp(p));
            let same = got.len() == lengths.len() && got.iter().zip(lengths).all(|(g, l)| (g - l).abs() < 0.1);
            assert!(same && over.abs() < 1e-3, "{name} {corner}: {got:?}, overlap {over}");
        }
    }
    // Beside the end of the offset tube, which covers only part of its side: notched.
    for corner in ["auto", "butt"] {
        let (tubes, over) = offset_corner(corner, 40.0, [25.0, 0.0], &[a, ("b", [10.0, -200.0], [10.0, 200.0])]);
        assert!(tubes.len() == 2 && over.abs() < 1e-3, "{corner}: {tubes:?}, overlap {over}");
    }
}

/// #42185: two in line stand off by the weld gap wherever they cross.
#[test]
fn a_crossing_with_an_offset_tube_keeps_its_gap() {
    let mut s = Session::default();
    crossing_and_one_apart(&mut s);
    let profile = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    let groups = json!([{"lines": ["a"], "offset": [60, 0]}, {"lines": ["b", "c"]}]);
    run(&mut s, "frame.member", json!({"sketch": "F", "profile": profile, "corner": "auto", "gap": 2, "groups": groups}));
    let mut ends: Vec<[f64; 2]> = boxes(&mut s).values().filter(|b| b.0[0] > 270.0 && b.1[0] < 330.0).map(|b| [b.0[1], b.1[1]]).collect();
    ends.sort_by(|p, q| p[0].total_cmp(&q[0]));
    let right = ends.len() == 2 && [ends[0][0] + 200.0, ends[0][1] - 38.0, ends[1][0] - 82.0, ends[1][1] - 200.0].iter().all(|d| d.abs() < 1e-6);
    assert!(right, "{ends:?}");
}

/// #42185: a tube another passes over, or only partly in line with it, stays one tube at their crossing: notched where
/// they overlap, whole where they are clear. One that covers its whole side cuts it in two, as ever.
#[test]
fn a_crossing_notches_a_tube_only_partly_in_line_and_leaves_a_clear_one_whole() {
    let cross = [("a", [0.0, 0.0], [600.0, 0.0]), ("b", [300.0, -200.0], [300.0, 200.0])];
    let solid = 400.0 * (40.0 * 40.0 - 34.0 * 34.0);
    for corner in ["auto", "butt", "mitre"] {
        for (side, up) in [(60.0, 4.0), (60.0, -4.0), (0.0, 0.5), (0.0, 38.0), (60.0, 45.0), (0.0, 40.0), (0.0, -45.0)] {
            let what = format!("{corner} {side} {up}");
            let (tubes, over) = offset_corner(corner, 40.0, [side, up], &cross);
            assert!(over.abs() < 1e-3 && tubes.len() == 2, "{what}: {over} {tubes:?}");
            let b = tubes[1];
            assert!((b.0[1] + 200.0).abs() < 1e-6 && (b.1[1] - 200.0).abs() < 1e-6, "{what}: {tubes:?}");
            let whole = (b.2 - solid).abs() < 1e-3;
            assert_eq!(whole, f64::abs(up) >= 40.0, "{what}: {tubes:?}");
        }
        assert_eq!(offset_corner(corner, 40.0, [60.0, 0.0], &cross).0.len(), 3, "{corner}");
        // A third tube through the point, level with the second: they still cross each other.
        let three = [cross[0], cross[1], ("c", [100.0, -200.0], [500.0, 200.0])];
        for up in [4.0, 45.0] {
            let (tubes, over) = offset_corner(corner, 40.0, [0.0, up], &three);
            assert!(over.abs() < 1e-3 && tubes.len() == 4, "{corner} {up}: {over} {tubes:?}");
        }
        // And one ending there.
        let ending = [cross[0], cross[1], ("c", [300.0, 0.0], [500.0, 200.0])];
        for up in [4.0, 45.0] {
            let (tubes, over) = offset_corner(corner, 40.0, [0.0, up], &ending);
            assert!(over.abs() < 1e-3 && tubes.len() == 3, "{corner} {up}: {over} {tubes:?}");
        }
    }
}

/// #42185: Flip at a crossing of tubes only partly in line notches the other one, a clear crossing keeps its override,
/// and the tubes keep their names as the offset moves them in and out of line.
#[test]
fn a_notched_crossing_flips_and_keeps_its_names() {
    for corner in ["auto", "butt"] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "F"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [600, 0]], "ids": ["a"]}));
        run(&mut s, "sketch.line", json!({"points": [[300, -200], [300, 200]], "ids": ["b"]}));
        run(&mut s, "sketch.finish", json!({}));
        let profile = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 0});
        let r = run(&mut s, "frame.member", json!({"sketch": "F", "profile": profile, "corner": corner}));
        let split = bodies(&mut s);
        assert_eq!(split.len(), 3, "{corner}: {split:?}");
        let (a, b) = (split[0].0.clone(), split[1].0.clone());
        // Moved up its profile by a Rotate step, the crossing tube is one tube.
        let face = face_pick(&s, &b, [320.0, -150.0, 0.0], [1.0, 0.0, 0.0]);
        let turn = run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "0 deg", "move_up": "10"}));
        let notched = bodies(&mut s);
        assert_eq!(notched.iter().map(|t| &t.0).collect::<Vec<_>>(), [&a, &b], "{corner}");
        assert!(overlap_all(&mut s).abs() < 1e-3, "{corner}");
        assert!((notched[0].1 - 600.0 * 444.0).abs() < 1e-3 && notched[1].1 < 400.0 * 444.0 - 1.0, "{corner}: {notched:?}");
        run(&mut s, "frame.multi_trim", json!({"feature": r["feature"], "members": ["a", "b"], "flip": true}));
        let flipped = bodies(&mut s);
        assert!(flipped.len() == 2 && overlap_all(&mut s).abs() < 1e-3, "{corner}: {flipped:?}");
        assert!((flipped[1].1 - 400.0 * 444.0).abs() < 1e-3 && flipped[0].1 < 600.0 * 444.0 - 1.0, "{corner}: {flipped:?}");
        let id = &turn["feature"];
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"move_up": "45"}}));
        let clear: Vec<f64> = bodies(&mut s).iter().map(|t| t.1).collect();
        assert!(clear.len() == 2 && (clear[0] - 600.0 * 444.0).abs() < 1e-3 && (clear[1] - 400.0 * 444.0).abs() < 1e-3, "{corner}: {clear:?}");
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"move_up": "0"}}));
        run(&mut s, "frame.multi_trim", json!({"feature": r["feature"], "members": ["a", "b"], "remove": true}));
        assert_eq!(bodies(&mut s), split, "{corner}");
    }
}

/// Two or more tubes that meet at (300, 0), the first line's (`a`) `offset` from it: their boxes and overlap.
fn offset_corner(corner: &str, size: f64, offset: [f64; 2], lines: &[(&str, [f64; 2], [f64; 2])]) -> (Vec<([f64; 3], [f64; 3], f64)>, f64) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "F"}));
    for (id, a, b) in lines {
        run(&mut s, "sketch.line", json!({"points": [a, b], "ids": [id]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let others: Vec<&str> = lines.iter().skip(1).map(|l| l.0).collect();
    let profile = json!({"kind": "rect_tube", "width": size, "height": size, "wall": 3, "outer_radius": 0});
    let groups = json!([{"lines": ["a"], "offset": offset}, {"lines": others}]);
    run(&mut s, "frame.member", json!({"sketch": "F", "profile": profile, "corner": corner, "groups": groups}));
    let boxes = bodies(&mut s).into_iter().map(|b| (b.2, b.3, b.1)).collect();
    (boxes, overlap_all(&mut s))
}

/// #41021: a tube offset so far that a piece of the other sticks out past it is still what that one ends at in an
/// Auto corner, as in a Butt one, a third tube there too; one offset away from it is reached (#42185).
#[test]
fn an_auto_corner_cuts_to_a_tube_offset_from_its_line() {
    let ell = [("a", [0.0, 0.0], [300.0, 0.0]), ("b", [300.0, 0.0], [300.0, 300.0])];
    for (size, off) in [
        (40.0, 0.0),
        (40.0, -10.0),
        (40.0, -25.0),
        (40.0, -60.0),
        (40.0, 25.0),
        (40.0, 60.0),
        (40.0, 100.0),
        (40.0, 200.0),
        (50.0, 30.0),
        (60.0, 40.0),
    ] {
        let (auto, over) = offset_corner("auto", size, [off, 0.0], &ell);
        let (butt, _) = offset_corner("butt", size, [off, 0.0], &ell);
        assert!(over.abs() < 1e-3, "{size} {off}: {over}");
        assert!(auto.len() == 2 && (auto[1].0[1] - (off + size / 2.0)).abs() < 1e-6, "{size} {off}: {auto:?}");
        for (a, b) in auto.iter().zip(&butt) {
            assert!(near3(a.0, b.0) && near3(a.1, b.1) && (a.2 - b.2).abs() < 1e-3, "{size} {off}: {a:?} vs {b:?}");
        }
    }
    let three = [ell[0], ell[1], ("c", [300.0, 0.0], [500.0, -200.0])];
    let (tubes, over) = offset_corner("auto", 40.0, [25.0, 0.0], &three);
    assert!(over.abs() < 1e-3 && (tubes[1].0[1] - 45.0).abs() < 1e-6, "{over} {tubes:?}");
}

#[test]
fn auto_fits_a_t_junction() {
    let mut s = Session::default();
    cross_member_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto"}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 5, "{bs:?}");
    // The bottom and top pass through x = 300: the cross-member's ends are fitted flat to their near faces,
    // y = 20 and y = 380, leaving 360 of it.
    let cross = bs.iter().find(|b| b.2[0] > 250.0 && b.3[0] < 350.0).unwrap_or_else(|| panic!("{bs:?}"));
    assert!(near3(cross.2, [280.0, 20.0, -20.0]) && near3(cross.3, [320.0, 380.0, 20.0]), "{cross:?}");
    assert!(rel(cross.1, tube_area() * 360.0) < MEASURED, "{cross:?} vs {}", tube_area() * 360.0);
}

/// The 600 × 400 rectangle `Frame` with both diagonals: `d1` (0, 0)…(600, 400) drawn first, then `d2` (0, 400)…(600, 0).
fn x_brace_frame(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]}));
    run(s, "sketch.line", json!({"points": [[0, 0], [600, 400]], "ids": ["d1"]}));
    run(s, "sketch.line", json!({"points": [[0, 400], [600, 0]], "ids": ["d2"]}));
    run(s, "sketch.finish", json!({}));
}

/// The overlap (mm³) between every two bodies.
fn overlap_all(s: &mut Session) -> f64 {
    let names: Vec<String> = bodies(s).into_iter().map(|b| b.0).collect();
    let i = run(s, "inspect.interference", json!({"bodies": names}));
    i["interferences"].as_array().map_or(0.0, |all| all.iter().map(|x| f(&x["volume_mm3"])).sum())
}

#[test]
fn an_auto_x_brace_keeps_one_diagonal_whole() {
    let mut s = Session::default();
    x_brace_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": square_tube(), "corner": "auto", "names": {"d1": "D1", "d2": "D2"}}));
    // The four sides, d1 whole, d2 in two pieces.
    assert_eq!(bodies(&mut s).len(), 7, "{:?}", bodies(&mut s));
    // The diagonals tie (same length, same angle off X): d1, drawn first, is laid first and stays whole; d2 is cut at
    // (300, 200), its first piece keeping its name, the later one named after it and the whole tube.
    let (d1, d2, d2_d1) = (measured(&mut s, "D1"), measured(&mut s, "D2"), measured(&mut s, "D2 · D1"));
    // Worked by hand. s along d1 (direction (3, 2)/√13), u across it (n = (−2, 3)/√13); L = √(600² + 400²) = 721.110.
    // Square tube, A = 40² − 34² = 444: material of height 40 at 17 < |u| ≤ 20, 6 (two walls) at |u| ≤ 17.
    // At (0, 0) d1 is fitted to the bottom tube (y ≤ 20 goes) and the left one (x ≤ 20): at u it starts at the larger
    // of s_x(u) = (20 + 0.5547u)/0.83205 and s_y(u) = (20 − 0.83205u)/0.5547, which cross at u = 5.547. That end
    // takes C = ∫ height(u)·max(s_x, s_y) du = 40·191.417 + 6·1006.616 + 6·361.380 + 40·109.111 = 20229.04 (each
    // piece of the integrand linear, so exact by the trapezium rule). The far corner is the same turned half round.
    // d1 = A·L − 2C = 320172.95 − 40458.08 = 279714.87; its box x 20…580, y 20…380.
    assert!(rel(d1.1, 279_714.873_823) < 1e-6, "{d1:?}");
    assert!(near3(d1.2, [20.0, 20.0, -20.0]) && near3(d1.3, [580.0, 380.0, 20.0]), "{d1:?}");
    // Each piece of d2 runs half of it, L/2 = 360.555, from its corner (fitted the same way: C) to d1's near face.
    // The diagonals cross at sin θ = 12/13, so that face is 20/(12/13) = 21.667 back along d2's centre line, and the
    // one plane cut takes A × 21.667 off: A·(360.555 − 21.667) − C = 130237.44. The first piece's corners on that
    // face are at x = 300 (u = 20 across d2) and y = 200 (u = −20): its box is x 20…300, y 200…380; the second
    // piece, turned half round about (300, 200), x 300…580, y 20…200.
    for (piece, lo, hi) in [(&d2, [20.0, 200.0, -20.0], [300.0, 380.0, 20.0]), (&d2_d1, [300.0, 20.0, -20.0], [580.0, 200.0, 20.0])] {
        assert!(rel(piece.1, 130_237.436_911) < 1e-6, "{piece:?}");
        assert!(near3(piece.2, lo) && near3(piece.3, hi), "{piece:?}");
    }
    // Nothing overlaps: each piece stops at d1, each end at a corner at the tubes laid there before it.
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the frame overlaps by {o} mm³");
    // The whole diagonal is exactly as it is without the other one.
    let mut alone = Session::default();
    run(&mut alone, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut alone, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]}));
    run(&mut alone, "sketch.line", json!({"points": [[0, 0], [600, 400]], "ids": ["d1"]}));
    run(&mut alone, "sketch.finish", json!({}));
    run(&mut alone, "frame.member", json!({"sketch": "Frame", "profile": square_tube(), "corner": "auto", "names": {"d1": "D1"}}));
    let lone = measured(&mut alone, "D1");
    assert!(rel(lone.1, d1.1) < 1e-9 && near3(lone.2, d1.2) && near3(lone.3, d1.3), "{lone:?} {d1:?}");
}

#[test]
fn adding_and_removing_a_crossing_keeps_other_names() {
    let mut s = Session::default();
    x_brace_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "names": {"d1": "D1", "d2": "D2"}}));
    let before = built(&mut s);
    assert_eq!(before.0.len(), 7, "{before:?}");
    // A brace up x = 150 between the rails: square to them, it is laid before the diagonals (33.7° off square), stays
    // whole and cuts d1 at (150, 100) and d2 at (150, 300). d1 is two pieces, d2 three: 4 + 1 + 2 + 3 bodies.
    run(&mut s, "sketch.edit", json!({"sketch": "Frame"}));
    run(&mut s, "sketch.line", json!({"points": [[150, 0], [150, 400]], "ids": ["brace"]}));
    run(&mut s, "sketch.finish", json!({}));
    let during = built(&mut s);
    assert_eq!(during.0.len(), 10, "{:?}", during.0.keys());
    // Every body keeps its name: a cut line's first piece keeps the line's, a new piece is named after its line and
    // the brace. The sides, untouched, keep their faces' names too.
    for name in before.0.keys() {
        assert!(during.0.contains_key(name), "{name} is gone: {:?}", during.0.keys());
    }
    for name in before.0.keys().filter(|n| !n.starts_with('D')) {
        assert_eq!(before.1[name], during.1[name], "{name}");
    }
    let brace = during.0.keys().find(|n| !before.0.contains_key(*n) && !n.contains('·')).unwrap().clone();
    for piece in [format!("D1 · {brace}"), format!("D2 · {brace}")] {
        assert!(during.0.contains_key(&piece), "no {piece}: {:?}", during.0.keys());
    }
    // Taking the brace out again brings back the same bodies, names and face names.
    delete_line(&mut s, "Frame", "brace");
    let after = built(&mut s);
    assert_eq!(before.0.keys().collect::<Vec<_>>(), after.0.keys().collect::<Vec<_>>());
    for (name, (v, lo, hi)) in &before.0 {
        let (av, alo, ahi) = after.0[name];
        assert!(rel(av, *v) < 1e-9 && near3(alo, *lo) && near3(ahi, *hi), "{name}: {:?} vs {:?}", before.0[name], after.0[name]);
    }
    assert_eq!(before.1, after.1);
}

/// A plus on `Plus`: h (0, 0)…(400, 0), the longer, laid first and whole; v (200, −100)…(200, `top`) cut at (200, 0),
/// its later piece `V · H` running from there to y = `top`. h's faces are at y = ±20. With the frame's feature.
fn short_plus(top: f64) -> (Session, Value) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plus"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]}));
    run(&mut s, "sketch.line", json!({"points": [[200.0, -100.0], [200.0, top]], "ids": ["v"]}));
    run(&mut s, "sketch.finish", json!({}));
    let fid =
        run(&mut s, "frame.member", json!({"sketch": "Plus", "profile": tube(), "corner": "auto", "names": {"h": "H", "v": "V"}}))["feature"].clone();
    (s, fid)
}

#[test]
fn a_short_piece_past_a_crossing_keeps_what_lies_past_the_tube() {
    // Ruling C4: an overhang past a crossing is an ordinary layout. The piece keeps what lies past h's far face, y = 20.
    for top in [10.0, 30.0, 50.0] {
        let (mut s, _) = short_plus(top);
        let (got, faces) = built(&mut s);
        // v's first piece runs from its free end to h's near face, y = −20, whatever the overhang.
        assert!(rel(got["V"].0, tube_area() * 80.0) < MEASURED, "{top}: {got:?}");
        assert!(near3(got["V"].1, [180.0, -100.0, -20.0]) && near3(got["V"].2, [220.0, -20.0, 20.0]), "{top}: {got:?}");
        if top < 20.0 {
            // Wholly inside h: no body for it, and nothing overlaps.
            assert_eq!(got.keys().collect::<Vec<_>>(), ["H", "V"], "{top}");
        } else {
            // Past h: y 20…top, fitted flat to h's face.
            let piece = &got["V · H"];
            assert!(rel(piece.0, tube_area() * (top - 20.0)) < MEASURED, "{top}: {piece:?}");
            assert!(near3(piece.1, [180.0, 20.0, -20.0]) && near3(piece.2, [220.0, top, 20.0]), "{top}: {piece:?}");
            assert!(faces["V · H"].iter().any(|n| n.contains("corner_start:h:face:")), "{top}: {:?}", faces["V · H"]);
        }
        let o = overlap_all(&mut s);
        assert!(o < 1e-3, "{top}: the tubes overlap by {o} mm³");
    }
}

#[test]
fn a_rename_keeps_names_pinned_when_a_piece_has_no_body() {
    // v's piece past h lies wholly inside h and has no body: a rename still pins each name to its member (the
    // piece keeps its own), rather than naming the frame's bodies by position from then on.
    let (mut s, fid) = short_plus(10.0);
    run(&mut s, "body.rename", json!({"body": "V", "name": "Post"}));
    let names = pinned_names(&s, &fid);
    assert_eq!(names.get("v").map(String::as_str), Some("Post"), "{names:?}");
    assert_eq!(names.get("h").map(String::as_str), Some("H"), "{names:?}");
    assert_eq!(names.get("v>h").map(String::as_str), Some("V · H"), "{names:?}");
    assert!(s.doc.feature(fid.as_u64().unwrap()).unwrap().body_names.is_empty());
    let made: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    assert_eq!(made, ["H", "Post"]);
}

#[test]
fn an_error_about_a_piece_names_its_line() {
    // The piece of v past h, (200, 0)…(200, 15), is the coped tube at its corner with w (200, 15)…(400, 15), which
    // runs through: it lies wholly inside w, and the error names it by its line and the tube it is past, never `v>h`.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plus"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]}));
    run(&mut s, "sketch.line", json!({"points": [[200, -100], [200, 15]], "ids": ["v"]}));
    run(&mut s, "sketch.line", json!({"points": [[200, 15], [400, 15]], "ids": ["w"]}));
    run(&mut s, "sketch.finish", json!({}));
    // w first: it runs through (an override's order is absolute, #17854).
    let corners = json!([{"members": ["w", "v"], "kind": "butt"}]);
    let p = json!({"sketch": "Plus", "profile": tube(), "corner": "auto", "coped": true, "corners": corners});
    let e = s.execute("frame.member", &p).unwrap_err().to_string();
    assert!(e.contains("the piece of `v` past `h` was cut away completely") && !e.contains("v>h"), "{e}");
}

#[test]
fn end_cap_goes_on_a_pieces_line_end_and_not_its_cut_end() {
    // A plus: h (0, 0)…(400, 0), the longer, laid first and whole; v (200, −100)…(200, 100) cut at (200, 0). Its
    // later piece `V · H` runs from h's near face y = 20 (fitted) to its line's end y = 100 (square, open).
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plus"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]}));
    run(&mut s, "sketch.line", json!({"points": [[200, -100], [200, 100]], "ids": ["v"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Plus", "profile": square_tube(), "corner": "auto", "names": {"h": "H", "v": "V"}}));
    let piece = measured(&mut s, "V · H");
    assert!(near3(piece.2, [180.0, 20.0, -20.0]) && near3(piece.3, [220.0, 100.0, 20.0]), "{piece:?}");
    // On its line's end: the profile's outside, 40 × 40, 6 thick, beyond y = 100.
    let top = face_pick(&s, "V · H", [218.5, 100.0, 0.0], [0.0, 1.0, 0.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6}));
    let cap = measured(&mut s, "V · H End Cap");
    assert!(near3(cap.2, [180.0, 100.0, -20.0]) && near3(cap.3, [220.0, 106.0, 20.0]), "{cap:?}");
    // Its cut end at the crossing is fitted to h: not an open end.
    let cut = face_pick(&s, "V · H", [218.5, 20.0, 0.0], [0.0, -1.0, 0.0]);
    let e = s.execute("frame.end_cap", &json!({"faces": [cut], "thickness": 6})).unwrap_err().to_string();
    assert!(e.contains("not an open end"), "{e}");
}

#[test]
fn a_crossing_tubes_far_end_override_still_applies() {
    // Review Focus 2: a (0, 0)…(600, 0) and b (600, 0)…(600, 400) meet at (600, 0), where an override may run b through
    // (Flip). A brace c (300, −400)…(300, 400), longer than a, is laid first and cuts a at (300, 0): a's far end is
    // now its piece `a>c`'s, and the override, naming the lines a and b, still finds it.
    let build = |flip: bool| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [600, 0]], "ids": ["a"]}));
        run(&mut s, "sketch.line", json!({"points": [[600, 0], [600, 400]], "ids": ["b"]}));
        run(&mut s, "sketch.line", json!({"points": [[300, -400], [300, 400]], "ids": ["c"]}));
        run(&mut s, "sketch.finish", json!({}));
        let corners = json!([{"members": ["a", "b"], "corner": "auto", "flip": flip}]);
        let names = json!({"a": "a", "b": "b", "c": "c"});
        run(&mut s, "frame.member", json!({"sketch": "L", "profile": tube(), "corner": "auto", "names": names, "corners": corners}));
        boxes(&mut s)
    };
    // Unflipped, the longer a (by its whole line) runs through: its piece out to b's outer face x = 620, b fitted
    // to its near face y = 20.
    let bs = build(false);
    assert!(near3(bs["a · c"].0, [320.0, -20.0, -20.0]) && near3(bs["a · c"].1, [620.0, 20.0, 20.0]), "{bs:?}");
    assert!(near3(bs["b"].0, [580.0, 20.0, -20.0]) && near3(bs["b"].1, [620.0, 400.0, 20.0]), "{bs:?}");
    // Flipped, b runs through to a's outer face y = −20, and a's piece is fitted to b's near face x = 580.
    let bs = build(true);
    assert!(near3(bs["a · c"].0, [320.0, -20.0, -20.0]) && near3(bs["a · c"].1, [580.0, 20.0, 20.0]), "{bs:?}");
    assert!(near3(bs["b"].0, [580.0, -20.0, -20.0]) && near3(bs["b"].1, [620.0, 400.0, 20.0]), "{bs:?}");
    // a's first piece runs from its free start to c's near face x = 280, either way.
    assert!(near3(bs["a"].0, [0.0, -20.0, -20.0]) && near3(bs["a"].1, [280.0, 20.0, 20.0]), "{bs:?}");
}

#[test]
fn three_tubes_through_a_point_and_one_ending_there_never_overlap() {
    // Review Focus 4: d (0, 0)…(600, 400), h (0, 200)…(600, 200) and v (300, 0)…(300, 400) all pass through
    // (300, 200), where e (300, 200)…(450, −100) ends. No closed shape: laid longest first, d (721), h, v, e. d stays
    // whole, h and v are cut there; every piece end and e's end is fitted to d and the ends laid before it, never to a
    // sibling: 1 + 2 + 2 + 1 bodies, none overlapping.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Star"}));
    for (id, points) in [("d", [[0, 0], [600, 400]]), ("h", [[0, 200], [600, 200]]), ("v", [[300, 0], [300, 400]]), ("e", [[300, 200], [450, -100]])]
    {
        run(&mut s, "sketch.line", json!({"points": points, "ids": [id]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Star", "profile": tube(), "corner": "auto", "names": {"d": "d", "h": "h", "v": "v", "e": "e"}}));
    let names: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    assert_eq!(names, ["d", "h", "h · d", "v", "v · d", "e"]);
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the tubes overlap by {o} mm³");
}

/// The 600 × 400 rectangle `Frame` and its diagonal `d` (0, 0)…(600, 400).
fn diagonal_frame(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]}));
    run(s, "sketch.line", json!({"points": [[0, 0], [600, 400]], "ids": ["d"]}));
    run(s, "sketch.finish", json!({}));
}

/// A body's volume and box.
type Tube = (f64, [f64; 3], [f64; 3]);

/// Each body's volume and box but `skip`'s, sorted by box.
fn volumes_and_boxes(s: &mut Session, skip: &[&str]) -> Vec<Tube> {
    let mut out: Vec<Tube> = bodies(s).into_iter().filter(|b| !skip.contains(&b.0.as_str())).map(|b| (b.1, b.2, b.3)).collect();
    out.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap().then(a.2.partial_cmp(&b.2).unwrap()));
    out
}

/// The plain 600 × 400 rectangle's four tubes finished `corner`: volume and box, sorted by box.
fn plain_rectangle(profile: Value, corner: &str) -> Vec<Tube> {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": profile, "corner": corner}));
    volumes_and_boxes(&mut s, &[])
}

fn assert_same_tubes(got: &[Tube], want: &[Tube], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: {got:?} vs {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(rel(g.0, w.0) < 1e-9 && near3(g.1, w.1) && near3(g.2, w.2), "{what}: {got:?} vs {want:?}");
    }
}

/// Square tube 40 × 40 × 3 (no radii): A = 40² − 34².
const SQUARE_TUBE_AREA: f64 = 444.0;
/// The diagonal (0, 0)…(600, 400) in square tube fitted at both ends to the tubes filling x ≤ 20 and y ≤ 20 round
/// (0, 0) (and x ≥ 580 and y ≥ 380 round (600, 400)), as worked by hand in `an_auto_x_brace_keeps_one_diagonal_whole`:
/// A·L − 2C.
const FITTED_DIAGONAL: f64 = 279_714.873_823;

#[test]
fn a_diagonal_into_a_mitred_rectangle_fits_the_corners() {
    // Three tubes end at (0, 0) and at (600, 400): two sides and d. The sides, laid first (outer tubes, longest
    // first), make the mitre exactly as the plain rectangle's (stage 1: the bottom runs -20…620 in x, A·600, the left
    // -20…420 in y, A·400); d is cut to fit them, whatever Fit Ends says. The mitred bottom (|y| ≤ 20, x ≥ y) and
    // left (|x| ≤ 20, y ≥ x) fill y ≤ 20 or x ≤ 20 round the corner, as Auto's butted sides do: d is the diagonal
    // Auto fits there, FITTED_DIAGONAL, its box x 20…580, y 20…380, and no tube overlaps another.
    let plain = plain_rectangle(square_tube(), "mitre");
    let a = SQUARE_TUBE_AREA;
    for (lo, hi, len) in [([-20.0, -20.0, -20.0], [620.0, 20.0, 20.0], 600.0), ([-20.0, -20.0, -20.0], [20.0, 420.0, 20.0], 400.0)] {
        assert!(plain.iter().any(|b| rel(b.0, a * len) < MEASURED && near3(b.1, lo) && near3(b.2, hi)), "{plain:?}");
    }
    for fit_ends in [false, true] {
        let mut s = Session::default();
        diagonal_frame(&mut s);
        let p = json!({"sketch": "Frame", "profile": square_tube(), "corner": "mitre", "fit_ends": fit_ends, "names": {"d": "D"}});
        run(&mut s, "frame.member", p);
        assert_same_tubes(&volumes_and_boxes(&mut s, &["D"]), &plain, &format!("fit_ends {fit_ends}"));
        let d = measured(&mut s, "D");
        assert!(rel(d.1, FITTED_DIAGONAL) < 1e-6, "fit_ends {fit_ends}: {d:?}");
        assert!(near3(d.2, [20.0, 20.0, -20.0]) && near3(d.3, [580.0, 380.0, 20.0]), "fit_ends {fit_ends}: {d:?}");
        let o = overlap_all(&mut s);
        assert!(o < 1e-3, "fit_ends {fit_ends}: the frame overlaps by {o} mm³");
    }
}

#[test]
fn a_diagonal_into_a_butted_or_coped_rectangle_fits_the_corners() {
    // As the mitre: the sides make the corner exactly as the plain rectangle's; d is fitted to them. The butted (or
    // coped) sides fill y ≤ 20 or x ≤ 20 round the corner too (a coped tube's tool runs to its line's end), so d's
    // box is x 20…580, y 20…380. An older `coped_butt` is Butt with Coped (#17854), which fits d to the sides' real
    // shape: d keeps what lies in their outer radii (6), its box x 14…586, y 14…386.
    for (corner, lo, hi) in [("butt", 20.0, 380.0), ("coped_butt", 14.0, 386.0)] {
        let plain = plain_rectangle(tube(), corner);
        let mut s = Session::default();
        diagonal_frame(&mut s);
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": corner, "names": {"d": "D"}}));
        assert_same_tubes(&volumes_and_boxes(&mut s, &["D"]), &plain, corner);
        let d = measured(&mut s, "D");
        assert!(near3(d.2, [lo, lo, -20.0]) && near3(d.3, [600.0 - lo, hi, 20.0]), "{corner}: {d:?}");
        let o = overlap_all(&mut s);
        assert!(o < 1e-3, "{corner}: the frame overlaps by {o} mm³");
    }
}

/// The X brace (`x_brace_frame`) in square tube finished `corner` (Mitre, Butt or Coped), d1 named `D1`, d2 `D2`,
/// crossings split as Auto splits them (#4003): the sides as the plain rectangle's (the diagonals' ends there are fitted
/// to them, the 3+-end rule), d1 whole and fitted into its corners, FITTED_DIAGONAL, box x 20…580, y 20…380, and d2 cut
/// at (300, 200) into `D2` and `D2 · D1`, each fitted to its corner and to d1, as worked by hand in
/// `an_auto_x_brace_keeps_one_diagonal_whole`: A·(360.555 − 21.667) − C = 130237.44, boxes x 20…300, y 200…380 and
/// x 300…580, y 20…200. No tube overlaps another.
fn assert_x_brace_split(corner: &str) {
    let mut s = Session::default();
    x_brace_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": square_tube(), "corner": corner, "names": {"d1": "D1", "d2": "D2"}}));
    assert_eq!(bodies(&mut s).len(), 7, "{corner}: {:?}", bodies(&mut s));
    assert_same_tubes(&volumes_and_boxes(&mut s, &["D1", "D2", "D2 · D1"]), &plain_rectangle(square_tube(), corner), corner);
    let d1 = measured(&mut s, "D1");
    assert!(rel(d1.1, FITTED_DIAGONAL) < 1e-6, "{corner}: {d1:?}");
    assert!(near3(d1.2, [20.0, 20.0, -20.0]) && near3(d1.3, [580.0, 380.0, 20.0]), "{corner}: {d1:?}");
    for (name, lo, hi) in [("D2", [20.0, 200.0, -20.0], [300.0, 380.0, 20.0]), ("D2 · D1", [300.0, 20.0, -20.0], [580.0, 200.0, 20.0])] {
        let piece = measured(&mut s, name);
        assert!(rel(piece.1, 130_237.436_911) < 1e-6, "{corner}: {piece:?}");
        assert!(near3(piece.2, lo) && near3(piece.3, hi), "{corner}: {piece:?}");
    }
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "{corner}: the frame overlaps by {o} mm³");
}

#[test]
fn a_mitre_x_brace_splits_one_diagonal() {
    assert_x_brace_split("mitre");
}

#[test]
fn a_butt_x_brace_splits_one_diagonal() {
    assert_x_brace_split("butt");
}

#[test]
fn a_coped_butt_x_brace_splits_one_diagonal() {
    assert_x_brace_split("coped_butt");
}

#[test]
fn a_crossing_override_with_flip_keeps_the_other_diagonal_whole_on_a_mitre_frame() {
    assert_d2_stays_whole(json!([{"members": ["d1", "d2"], "corner": "mitre", "flip": true}]));
}

#[test]
fn an_override_order_picks_the_crossing_line_that_stays_whole() {
    // The order alone, no Flip: d2, first, stays whole.
    assert_d2_stays_whole(json!([{"members": ["d2", "d1"], "kind": "mitre"}]));
}

fn assert_d2_stays_whole(corners: Value) {
    // A crossing override names the lines through the point; on a Mitre frame too only its order counts: d2 stays
    // whole and d1 is cut, `D1` and `D1 · D2`, the X brace turned over (d2 is d1 mirrored across x = 300): the same
    // volumes, d2's box x 20…580, y 20…380, d1's pieces x 20…300, y 20…200 and x 300…580, y 200…380.
    let mut s = Session::default();
    x_brace_frame(&mut s);
    let p = json!({"sketch": "Frame", "profile": square_tube(), "corner": "mitre", "corners": corners, "names": {"d1": "D1", "d2": "D2"}});
    run(&mut s, "frame.member", p);
    assert_eq!(bodies(&mut s).len(), 7, "{:?}", bodies(&mut s));
    let d2 = measured(&mut s, "D2");
    assert!(rel(d2.1, FITTED_DIAGONAL) < 1e-6 && near3(d2.2, [20.0, 20.0, -20.0]) && near3(d2.3, [580.0, 380.0, 20.0]), "{d2:?}");
    for (name, lo, hi) in [("D1", [20.0, 20.0, -20.0], [300.0, 200.0, 20.0]), ("D1 · D2", [300.0, 200.0, -20.0], [580.0, 380.0, 20.0])] {
        let piece = measured(&mut s, name);
        assert!(rel(piece.1, 130_237.436_911) < 1e-6 && near3(piece.2, lo) && near3(piece.3, hi), "{piece:?}");
    }
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the frame overlaps by {o} mm³");
}

#[test]
fn mitre_crossings_are_the_same_whatever_the_pick_order() {
    let build = |reverse: bool| {
        let mut s = Session::default();
        x_brace_frame(&mut s);
        let mut lines: Vec<String> = sketch_lines(&s, "Frame").into_iter().map(|l| l.0).collect();
        assert_eq!(lines.len(), 6);
        if reverse {
            lines.reverse();
        }
        let names: serde_json::Map<String, Value> = lines.iter().map(|l| (l.clone(), json!(l))).collect();
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": square_tube(), "corner": "mitre", "lines": lines, "names": names}));
        built(&mut s)
    };
    let ((drawn, drawn_faces), (picked, picked_faces)) = (build(false), build(true));
    // d1 stays whole and d2 is cut in two whichever way the lines are picked.
    assert!(drawn.len() == 7 && drawn.contains_key("d1") && drawn.contains_key("d2 · d1"), "{drawn:?}");
    assert_eq!(drawn.keys().collect::<Vec<_>>(), picked.keys().collect::<Vec<_>>());
    for (line, (v, lo, hi)) in &drawn {
        let (pv, plo, phi) = picked[line];
        assert!(rel(pv, *v) < 1e-9 && near3(plo, *lo) && near3(phi, *hi), "{line}: drawn {drawn:?} picked {picked:?}");
    }
    assert_eq!(drawn_faces, picked_faces);
}

#[test]
fn a_none_x_brace_keeps_its_crossings_overlapping() {
    // None finishes nothing and cuts no crossing: six square tubes, each A·L. The diagonals (L = √(600² + 400²)) are
    // whole, each box its line ± (11.094, 16.641) across it (20 × (2, 3)/√13), and overlap where they cross.
    let mut s = Session::default();
    x_brace_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": square_tube(), "corner": "none", "names": {"d1": "D1", "d2": "D2"}}));
    assert_eq!(bodies(&mut s).len(), 6, "{:?}", bodies(&mut s));
    let (h, w) = (11.094_003_924_504_584, 16.641_005_886_756_876);
    let l = 721.110_255_092_797_8;
    for (name, lo, hi) in [("D1", [-h, -w, -20.0], [600.0 + h, 400.0 + w, 20.0]), ("D2", [-h, -w, -20.0], [600.0 + h, 400.0 + w, 20.0])] {
        let d = measured(&mut s, name);
        assert!(rel(d.1, SQUARE_TUBE_AREA * l) < 1e-6 && near3(d.2, lo) && near3(d.3, hi), "{d:?}");
    }
    assert_same_tubes(&volumes_and_boxes(&mut s, &["D1", "D2"]), &plain_rectangle(square_tube(), "none"), "sides");
    assert!(overlap_all(&mut s) > 1000.0);
}

/// A sketch `Lines` of the lines `(id, [start, end])`, and its square tube members finished `corner`, each named its
/// id in capitals.
fn lines_frame(lines: &[(&str, [[f64; 2]; 2])], corner: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lines"}));
    for (id, points) in lines {
        run(&mut s, "sketch.line", json!({"points": points, "ids": [id]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let names: serde_json::Map<String, Value> = lines.iter().map(|(id, _)| (id.to_string(), json!(id.to_uppercase()))).collect();
    run(&mut s, "frame.member", json!({"sketch": "Lines", "profile": square_tube(), "corner": corner, "names": names}));
    s
}

#[test]
fn a_butt_corner_between_pieces_runs_the_longer_line_through() {
    // A chevron, a (0, 0)…(450, 0) and b (0, 0)…(0, 350), and a rail r (100, −150)…(−50, 300) along 3x + y = 150,
    // crossing a at (50, 0) and b at (0, 150). r is laid first (longest, 474.3), so it stays whole and a and b are
    // cut, leaving pieces of 50 (A) and 150 (B) at the apex. As Auto ranks them, by their lines, a (450) runs
    // through, not B's longer piece: A keeps x ≥ −20 (b's outer face), B y ≥ 20 (A's near face). Each is fitted
    // to r, whose tube fills 3x + y ≥ 150 − 20√10 = 86.754 near them: A ends at x = (86.754 + 20)/3 = 35.585 (at
    // y = −20), B at y = 86.754 + 60 = 146.754 (at x = −20).
    let mut s =
        lines_frame(&[("a", [[0.0, 0.0], [450.0, 0.0]]), ("b", [[0.0, 0.0], [0.0, 350.0]]), ("r", [[100.0, -150.0], [-50.0, 300.0]])], "butt");
    let near = 150.0 - 20.0 * 10f64.sqrt();
    let (a, b) = (measured(&mut s, "A"), measured(&mut s, "B"));
    assert!(near3(a.2, [-20.0, -20.0, -20.0]) && near3(a.3, [(near + 20.0) / 3.0, 20.0, 20.0]), "{a:?}");
    assert!(near3(b.2, [-20.0, 20.0, -20.0]) && near3(b.3, [20.0, near + 60.0, 20.0]), "{b:?}");
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the frame overlaps by {o} mm³");
}

#[test]
fn three_ends_at_a_point_take_their_lines_laying_order_past_a_crossing() {
    // x (0, 0)…(500, 0), y (0, 0)…(0, 450) and z (0, 0)…(0, −300) end at the origin; the rail r (50, −300)…(50, 300),
    // laid first (longest), crosses x, leaving a 50 piece X at the origin. Laid by their lines, as Auto lays them,
    // x and y come first and make the corner, x (500) running through: X keeps x ≥ −20 (y's outer face) and ends at
    // r's tube (x = 30), Y keeps y ≥ 20, and z is fitted to them, y ≤ −20. (Laid by piece, y and z would make an
    // in-line corner and X be fitted to them.)
    let lines = [
        ("x", [[0.0, 0.0], [500.0, 0.0]]),
        ("y", [[0.0, 0.0], [0.0, 450.0]]),
        ("z", [[0.0, 0.0], [0.0, -300.0]]),
        ("r", [[50.0, -300.0], [50.0, 300.0]]),
    ];
    let mut s = lines_frame(&lines, "butt");
    for (name, lo, hi) in [
        ("X", [-20.0, -20.0, -20.0], [30.0, 20.0, 20.0]),
        ("Y", [-20.0, 20.0, -20.0], [20.0, 450.0, 20.0]),
        ("Z", [-20.0, -300.0, -20.0], [20.0, -20.0, 20.0]),
    ] {
        let m = measured(&mut s, name);
        assert!(near3(m.2, lo) && near3(m.3, hi), "{m:?}");
    }
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the frame overlaps by {o} mm³");
}

#[test]
fn a_post_ending_where_a_mitre_x_brace_crosses_is_fitted() {
    // The X brace (`assert_x_brace_split`) and a post p (300, 0)…(300, 200) ending where the diagonals cross. As
    // under Auto, the post (laid after them) is fitted there to d1 and d2's two pieces, whose filled tubes cover
    // y ≥ 200 − 20√13/3 − (2/3)|x − 300| = 175.963 − (2/3)|x − 300| over it; its foot, on the bottom's middle, is
    // fitted to the bottom (ruling O1), flat on its face y = 20. Its box x 280…320, y 20…175.963, and A·155.963 less
    // the V, 2·(2/3)·(6·17²/2 + 40·(20² − 17²)/2) = 4116. The sides, d1 and d2's split are the X brace's.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]}));
    for (id, points) in [("d1", [[0, 0], [600, 400]]), ("d2", [[0, 400], [600, 0]]), ("p", [[300, 0], [300, 200]])] {
        run(&mut s, "sketch.line", json!({"points": points, "ids": [id]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": square_tube(), "corner": "mitre", "names": {"d1": "D1", "d2": "D2", "p": "P"}}));
    assert_eq!(bodies(&mut s).len(), 8, "{:?}", bodies(&mut s));
    assert_same_tubes(&volumes_and_boxes(&mut s, &["D1", "D2", "D2 · D1", "P"]), &plain_rectangle(square_tube(), "mitre"), "sides");
    let d1 = measured(&mut s, "D1");
    assert!(rel(d1.1, FITTED_DIAGONAL) < 1e-6 && near3(d1.2, [20.0, 20.0, -20.0]) && near3(d1.3, [580.0, 380.0, 20.0]), "{d1:?}");
    for (name, lo, hi) in [("D2", [20.0, 200.0, -20.0], [300.0, 380.0, 20.0]), ("D2 · D1", [300.0, 20.0, -20.0], [580.0, 200.0, 20.0])] {
        let piece = measured(&mut s, name);
        assert!(rel(piece.1, 130_237.436_911) < 1e-6 && near3(piece.2, lo) && near3(piece.3, hi), "{piece:?}");
    }
    let top = 200.0 - 20.0 * 13f64.sqrt() / 3.0;
    let p = measured(&mut s, "P");
    assert!(rel(p.1, SQUARE_TUBE_AREA * (top - 20.0) - 4116.0) < 1e-6 && near3(p.2, [280.0, 20.0, -20.0]) && near3(p.3, [320.0, top, 20.0]), "{p:?}");
    let bottom = bodies(&mut s).into_iter().find(|b| b.3[1] < 21.0 && b.2[0] < 0.0).unwrap().0;
    let i = run(&mut s, "inspect.interference", json!({"bodies": ["P", "D1", "D2", "D2 · D1", bottom]}));
    let o: f64 = i["interferences"].as_array().map_or(0.0, |all| all.iter().map(|x| f(&x["volume_mm3"])).sum());
    assert!(o < 1e-3, "the post, the diagonals and the bottom overlap by {o} mm³");
}

#[test]
fn a_diagonal_into_a_mitred_or_butted_rectangle_is_the_same_whatever_the_pick_order() {
    for corner in ["mitre", "butt"] {
        let build = |reverse: bool| {
            let mut s = Session::default();
            diagonal_frame(&mut s);
            let mut lines: Vec<String> = sketch_lines(&s, "Frame").into_iter().map(|l| l.0).collect();
            assert_eq!(lines.len(), 5);
            if reverse {
                lines.reverse();
            }
            let names: serde_json::Map<String, Value> = lines.iter().map(|l| (l.clone(), json!(l))).collect();
            run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": corner, "lines": lines, "names": names}));
            built(&mut s)
        };
        let ((drawn, drawn_faces), (picked, picked_faces)) = (build(false), build(true));
        assert_eq!(drawn.keys().collect::<Vec<_>>(), picked.keys().collect::<Vec<_>>());
        for (line, (v, lo, hi)) in &drawn {
            let (pv, plo, phi) = picked[line];
            assert!(rel(pv, *v) < 1e-9 && near3(plo, *lo) && near3(phi, *hi), "{corner} {line}: drawn {drawn:?} picked {picked:?}");
        }
        assert_eq!(drawn_faces, picked_faces, "{corner}");
        // d's fitted faces are named for its ends and the sides they fit.
        for role in ["corner_start:", "corner_end:"] {
            assert!(drawn_faces["d"].iter().any(|n| n.contains(role)), "{corner} {role}: {:?}", drawn_faces["d"]);
        }
    }
}

#[test]
fn a_diagonal_in_a_none_frame_is_left_square() {
    // None finishes no corner: five square tubes, each A·L, the diagonal's box its line ± (11.094, 16.641) across
    // it (20 × (2, 3)/√13).
    let mut s = Session::default();
    diagonal_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "none", "names": {"d": "D"}}));
    let (h, w) = (11.094_003_924_504_584, 16.641_005_886_756_876);
    let l = 721.110_255_092_797_8;
    let d = measured(&mut s, "D");
    assert!(rel(d.1, tube_area() * l) < MEASURED && near3(d.2, [-h, -w, -20.0]) && near3(d.3, [600.0 + h, 400.0 + w, 20.0]), "{d:?}");
    let sides = volumes_and_boxes(&mut s, &["D"]);
    assert_eq!(sides.len(), 4, "{sides:?}");
    for (len, lo, hi) in [
        (400.0, [-20.0, 0.0, -20.0], [20.0, 400.0, 20.0]),
        (600.0, [0.0, -20.0, -20.0], [600.0, 20.0, 20.0]),
        (600.0, [0.0, 380.0, -20.0], [600.0, 420.0, 20.0]),
        (400.0, [580.0, 0.0, -20.0], [620.0, 400.0, 20.0]),
    ] {
        assert!(sides.iter().any(|b| rel(b.0, tube_area() * len) < MEASURED && near3(b.1, lo) && near3(b.2, hi)), "{len} {lo:?}: {sides:?}");
    }
    assert!(overlap_all(&mut s) > 1000.0);
}

#[test]
fn a17_pairs_on_a_group_tube_are_fitted_with_fit_ends_off() {
    // Ruling A17 holds whatever the Fit Ends setting: `pairs_ending_on_their_own_frames_tube_are_fitted_to_it_not_chained`
    // with Fit Ends off. The pairs' node (300, 0, 0) is on the bottom tube's middle: each brace is fitted to it
    // (y ≥ 20) and the later one to the earlier, never mitred inside it. No tube of the frame overlaps another.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    points(&mut s, &[("N", [300.0, 0.0, 0.0]), ("U", [300.0, 300.0, 0.0]), ("D", [500.0, 200.0, 0.0])]);
    let pairs = json!([pair("N", "U"), pair("N", "D")]);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "pairs": pairs, "profile": tube(), "corner": "auto", "fit_ends": false, "body_name": "B"}));
    let bs = named(&mut s, "B");
    assert_eq!(bs.len(), 6, "{bs:?}");
    let braces: Vec<&Measured> = bs.iter().filter(|b| b.3[1] < 350.0 && b.2[0] > 250.0 && b.3[0] < 560.0).collect();
    assert_eq!(braces.len(), 2, "{bs:?}");
    for b in braces {
        assert!(b.2[1] >= 20.0 - 1e-6, "{b:?}");
    }
    let o = overlap(&mut s, "B");
    assert!(o < 1e-3, "the frame's tubes overlap by {o} mm³: {bs:?}");
}

#[test]
fn a_dense_auto_grid_is_refused_not_built() {
    // Hostile input: 40 lines along X (0…410) and 40 along Y (0…400), 10 mm apart, cross 1600 times. Under Auto each
    // crossing cuts one of its two lines: 80 + 1600 = 1680 pieces, past the 1000 members a feature may have. Refused
    // at once, saying why, whether the frame is made on the grid or its sketch is edited into one.
    let grid = |s: &mut Session| {
        for k in 0..40 {
            let at = 5 + 10 * k;
            run(s, "sketch.line", json!({"points": [[0, at], [410, at]]}));
            run(s, "sketch.line", json!({"points": [[at, 0], [at, 400]]}));
        }
    };
    let why = "counting the pieces crossings make";
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Grid"}));
    grid(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("frame.member", &json!({"sketch": "Grid", "profile": tube(), "corner": "auto"})).unwrap_err().to_string();
    assert!(e.contains(why), "{e}");
    // Made on two lines, then the grid drawn into its sketch: the feature fails.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Grid"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -100], [400, -100]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, -200], [400, -200]]}));
    run(&mut s, "sketch.finish", json!({}));
    let fid = run(&mut s, "frame.member", json!({"sketch": "Grid", "profile": tube(), "corner": "auto"}))["feature"].as_u64().unwrap();
    run(&mut s, "sketch.edit", json!({"sketch": "Grid"}));
    grid(&mut s);
    let finished = s.execute("sketch.finish", &json!({})).map_err(|e| e.to_string());
    let e = finished.err().or_else(|| s.model.result(fid).and_then(|r| r.error.clone())).unwrap_or_default();
    assert!(e.contains(why), "{e}");
}

#[test]
fn a_line_id_with_a_greater_than_sign_is_a_line_of_its_own() {
    // Ruling C3: a sketch id may hold `>`, and only Auto's crossings make pieces. An open U of a (0, 0)…(600, 0),
    // b (600, 0)…(600, 400) and `a>b` (600, 400)…(0, 400) has no crossing: three tubes, numbered in drawing order as
    // any lines are, Mitre or Auto. Remove Tube of b keeps `a>b`, still a tube of its own with its own name.
    for corner in ["mitre", "auto"] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "U"}));
        for (id, points) in [("a", [[0, 0], [600, 0]]), ("b", [[600, 0], [600, 400]]), ("a>b", [[600, 400], [0, 400]])] {
            run(&mut s, "sketch.line", json!({"points": points, "ids": [id]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let fid = run(&mut s, "frame.member", json!({"sketch": "U", "profile": tube(), "corner": corner}))["feature"].clone();
        let names: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
        assert_eq!(names, ["Rect Tube 40x40x3", "Rect Tube 40x40x3 (2)", "Rect Tube 40x40x3 (3)"], "{corner}");
        remove(&mut s, json!([{"feature": fid, "line": "b"}]));
        let solidcraft_doc::FeatureKind::FrameMember { lines, .. } = member_kind(&s, &fid) else { panic!() };
        assert_eq!(lines, ["a", "a>b"], "{corner}");
        let names: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
        assert_eq!(names, ["Rect Tube 40x40x3", "Rect Tube 40x40x3 (3)"], "{corner}");
    }
}

#[test]
fn auto_crossings_are_the_same_whatever_the_pick_order() {
    let build = |reverse: bool| {
        let mut s = Session::default();
        x_brace_frame(&mut s);
        let mut lines: Vec<String> = sketch_lines(&s, "Frame").into_iter().map(|l| l.0).collect();
        assert_eq!(lines.len(), 6);
        if reverse {
            lines.reverse();
        }
        let names: serde_json::Map<String, Value> = lines.iter().map(|l| (l.clone(), json!(l))).collect();
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "lines": lines, "names": names}));
        built(&mut s)
    };
    let ((drawn, drawn_faces), (picked, picked_faces)) = (build(false), build(true));
    // d1 stays whole and d2 is cut in two whichever way the lines are picked.
    assert!(drawn.len() == 7 && drawn.contains_key("d1") && drawn.contains_key("d2 · d1"), "{drawn:?}");
    assert_eq!(drawn.keys().collect::<Vec<_>>(), picked.keys().collect::<Vec<_>>());
    for (line, (v, lo, hi)) in &drawn {
        let (pv, plo, phi) = picked[line];
        assert!(rel(pv, *v) < 1e-9 && near3(plo, *lo) && near3(phi, *hi), "{line}: drawn {drawn:?} picked {picked:?}");
    }
    assert_eq!(drawn_faces, picked_faces);
}

/// The X brace frame made under Auto, d1 named `D1` and d2 `D2`: d1 whole, d2 cut into `d2` and `d2>d1`.
fn x_brace_member(s: &mut Session) -> Value {
    x_brace_frame(s);
    run(s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "names": {"d1": "D1", "d2": "D2"}}))["feature"].clone()
}

/// The frame member `fid`'s pinned names.
fn pinned_names(s: &Session, fid: &Value) -> std::collections::BTreeMap<String, String> {
    let solidcraft_doc::FeatureKind::FrameMember { names, .. } = member_kind(s, fid) else { panic!() };
    names
}

/// Sets the pinned names of the frame member `fid` as `change` says, without building it again.
fn change_pins(s: &mut Session, fid: &Value, change: impl FnOnce(&mut std::collections::BTreeMap<String, String>)) {
    if let Some(solidcraft_doc::FeatureKind::FrameMember { names, .. }) = s.doc_mut().feature_mut(fid.as_u64().unwrap()).map(|f| &mut f.kind) {
        change(names);
    }
}

#[test]
fn piece_names_are_pinned_at_creation() {
    let mut s = Session::default();
    let fid = x_brace_member(&mut s);
    let names = pinned_names(&s, &fid);
    // Every member is pinned, the later piece too, under its piece id with the name it was given.
    assert_eq!(names.len(), 7, "{names:?}");
    assert_eq!(names.get("d2>d1").map(String::as_str), Some("D2 · D1"), "{names:?}");
    let made: std::collections::BTreeSet<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    assert_eq!(made, names.values().cloned().collect(), "{names:?}");
}

#[test]
fn renaming_the_crossing_tube_doesnt_rename_the_pieces() {
    // Also for a frame pinned before its piece was: the rename pins every member as it is now.
    for unpinned in [false, true] {
        let mut s = Session::default();
        let fid = x_brace_member(&mut s);
        if unpinned {
            change_pins(&mut s, &fid, |names| {
                names.remove("d2>d1");
            });
            s.refresh();
            assert!(bodies(&mut s).iter().any(|b| b.0 == "D2 · D1"));
        }
        run(&mut s, "body.rename", json!({"body": "D1", "name": "Brace"}));
        let made: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
        assert!(made.contains(&"Brace".to_string()) && made.contains(&"D2 · D1".to_string()), "{unpinned}: {made:?}");
        let names = pinned_names(&s, &fid);
        assert_eq!(names.get("d1").map(String::as_str), Some("Brace"), "{unpinned}: {names:?}");
        assert_eq!(names.get("d2>d1").map(String::as_str), Some("D2 · D1"), "{unpinned}: {names:?}");
    }
}

#[test]
fn member_pins_pair_each_body_with_its_own_member() {
    let mut s = Session::default();
    let fid = x_brace_member(&mut s);
    let id = fid.as_u64().unwrap();
    assert_eq!(crate::cmd::browser::member_pins(&s, id), Some(pinned_names(&s, &fid)));
    // Pins that no longer agree with the bodies made (here d1's and d2's swapped, not yet built) pair nothing, so a
    // rename never pins a name to another member.
    change_pins(&mut s, &fid, |names| {
        names.insert("d1".into(), "D2".into());
        names.insert("d2".into(), "D1".into());
    });
    assert_eq!(crate::cmd::browser::member_pins(&s, id), None);
}

#[test]
fn a_corners_entry_with_a_piece_id_is_refused() {
    let mut s = Session::default();
    x_brace_frame(&mut s);
    // An override names lines and pairs, never a piece: refused, naming `corners`.
    let corners = json!([{"members": ["d2>d1", "d1"], "corner": "auto"}]);
    let e = s.execute("frame.member", &json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "corners": corners})).unwrap_err().to_string();
    assert!(e.contains("`corners`") && e.contains("d2>d1") && e.contains("piece"), "{e}");
    // A crossing override names the lines through the point; its type isn't used (ruling C2), only Flip: d2 stays whole.
    let corners = json!([{"members": ["d1", "d2"], "corner": "mitre", "flip": true}]);
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "corners": corners, "names": {"d1": "D1", "d2": "D2"}}),
    );
    let made: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    assert!(made.contains(&"D1 · D2".to_string()) && !made.contains(&"D2 · D1".to_string()), "{made:?}");
}

#[test]
fn a_corners_entry_naming_a_line_whose_id_holds_a_gt_is_taken() {
    // Ruling C3: a sketch id may hold `>`. The line `a>b` is a line of the sketch, not a piece: an override naming it is
    // taken, and applies. Mitred, c reaches the corner's outer side, y = −20 (Auto alone would butt it on a>b at y = 20).
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [600, 0]], "ids": ["a>b"]}));
    run(&mut s, "sketch.line", json!({"points": [[600, 0], [600, 400]], "ids": ["c"]}));
    run(&mut s, "sketch.finish", json!({}));
    let corners = json!([{"members": ["a>b", "c"], "corner": "mitre"}]);
    run(&mut s, "frame.member", json!({"sketch": "L", "profile": tube(), "corner": "auto", "corners": corners, "names": {"a>b": "A", "c": "C"}}));
    let bs = boxes(&mut s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    assert!(near3(bs["C"].0, [580.0, -20.0, -20.0]) && near3(bs["A"].1, [620.0, 20.0, 20.0]), "{bs:?}");
}

#[test]
fn a_stale_piece_name_is_ignored() {
    let mut s = Session::default();
    x_brace_frame(&mut s);
    // A `names` key for no member (a piece of a crossing there isn't) is no error, and names nothing.
    let names = json!({"d1": "D1", "d2": "D2", "d2>gone": "Gone", "d1>d2": "Nor this"});
    let fid = run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "names": names}))["feature"].clone();
    let made: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    assert!(made.len() == 7 && !made.iter().any(|n| n == "Gone" || n == "Nor this"), "{made:?}");
    // The crossing taken away leaves d2>d1's pin behind: the frame still builds, and still edits.
    delete_line(&mut s, "Frame", "d1");
    assert!(pinned_names(&s, &fid).contains_key("d2>d1"));
    assert_eq!(s.model.result(fid.as_u64().unwrap()).and_then(|r| r.error.clone()), None);
    let made: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    assert!(made.len() == 5 && made.contains(&"D2".to_string()), "{made:?}");
    run(&mut s, "timeline.edit", json!({"feature": fid, "set": {"flip": true}}));
    assert_eq!(bodies(&mut s).len(), 5);
}

#[test]
fn remove_tube_on_a_piece_removes_its_line() {
    // Its later piece, or both its pieces at once (the line goes once), takes out d2. The piece's pinned name goes with
    // it, and also when the tube that cut it, d1, goes: then d2 is whole again.
    for (members, line, kept) in [(vec!["d2>d1"], "d2", "D1"), (vec!["d2", "d2>d1"], "d2", "D1"), (vec!["d1"], "d1", "D2")] {
        let mut s = Session::default();
        let fid = x_brace_member(&mut s);
        let members: Vec<Value> = members.iter().map(|m| json!({"feature": fid, "line": m})).collect();
        remove(&mut s, json!(members));
        let solidcraft_doc::FeatureKind::FrameMember { lines, names, .. } = member_kind(&s, &fid) else { panic!() };
        assert!(lines.len() == 5 && !lines.iter().any(|l| l == line), "{lines:?}");
        assert!(!names.contains_key(line) && !names.contains_key("d2>d1") && names.len() == 5, "{names:?}");
        let made: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
        assert!(made.len() == 5 && made.contains(&kept.to_string()) && !made.iter().any(|n| n.contains('·')), "{made:?}");
    }
}

#[test]
fn remove_tube_mends_an_auto_frame_whose_line_is_gone() {
    // A listed line deleted from the sketch fails the frame, which can't be laid out to find its pieces: its tube can
    // still be taken out, by its line, and the frame builds again.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let lines: Vec<String> = sketch_lines(&s, "Frame").into_iter().map(|l| l.0).collect();
    let fid = run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "lines": lines}))["feature"].clone();
    let right = line_at_x(&s, "Frame", 600.0);
    delete_line(&mut s, "Frame", &right);
    let error = |s: &Session| s.model.result(fid.as_u64().unwrap()).and_then(|r| r.error.clone());
    assert!(error(&s).is_some());
    remove(&mut s, json!([{"feature": fid, "line": right}]));
    assert_eq!(error(&s), None);
    assert_eq!(bodies(&mut s).len(), 3);
}

#[test]
fn a_face_fitted_to_a_later_piece_is_named_with_its_id() {
    // As in `a_crossing_tubes_far_end_override_still_applies`: c cuts a at (300, 0), and b's start is fitted to a's
    // later piece `a>c`, which runs through at (600, 0). b's fitted faces carry the piece's id, not its line's.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [600, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": [[600, 0], [600, 400]], "ids": ["b"]}));
    run(&mut s, "sketch.line", json!({"points": [[300, -400], [300, 400]], "ids": ["c"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "L", "profile": tube(), "corner": "auto", "names": {"a": "a", "b": "b", "c": "c"}}));
    let (_, faces) = built(&mut s);
    let fitted: Vec<&String> = faces["b"].iter().filter(|n| n.contains("corner_start:")).collect();
    assert!(!fitted.is_empty() && fitted.iter().all(|n| n.contains("corner_start:a>c:face:")), "{:?}", faces["b"]);
}

#[test]
fn auto_overrides_at_three_ends() {
    // a (600) along X, b (400) down Y to the origin, c (283) out at 45°: a and b, laid first, make the corner
    // (a butt at 90°), and c is fitted to both.
    let build = |flip: Option<bool>| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Y"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [600, 0]], "ids": ["a"]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 400], [0, 0]], "ids": ["b"]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [200, 200]], "ids": ["c"]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "Y", "profile": tube(), "corner": "auto", "names": {"a": "a", "b": "b", "c": "c"}});
        if let Some(flip) = flip {
            p["corners"] = json!([{"members": ["c", "a", "b"], "corner": "auto", "flip": flip}]);
        }
        run(&mut s, "frame.member", p);
        boxes(&mut s)
    };
    // c: fitted to x ≤ 20 and y ≤ 20 near the origin (its edges meet them 48.3 along it); its far end is square
    // at (200, 200), its corners ±20·(−0.707, 0.707) off it: x and y up to 214.142.
    let h = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    let c = ([20.0, 20.0, -20.0], [200.0 + h, 200.0 + h, 20.0]);
    for flip in [None, Some(false)] {
        let bs = build(flip);
        // Unflipped, the longer a runs through to b's outer face (x = −20); b is fitted to a's near face (y = 20).
        assert!(near3(bs["a"].0, [-20.0, -20.0, -20.0]) && near3(bs["a"].1, [600.0, 20.0, 20.0]), "{flip:?} {bs:?}");
        assert!(near3(bs["b"].0, [-20.0, 20.0, -20.0]) && near3(bs["b"].1, [20.0, 400.0, 20.0]), "{flip:?} {bs:?}");
        assert!(near3(bs["c"].0, c.0) && near3(bs["c"].1, c.1), "{flip:?} {bs:?}");
    }
    // Flipped, the roles swap: b runs through to a's outer face (y = −20), a is fitted to b's near face (x = 20).
    let bs = build(Some(true));
    assert!(near3(bs["b"].0, [-20.0, -20.0, -20.0]) && near3(bs["b"].1, [20.0, 400.0, 20.0]), "{bs:?}");
    assert!(near3(bs["a"].0, [20.0, -20.0, -20.0]) && near3(bs["a"].1, [600.0, 20.0, 20.0]), "{bs:?}");
    assert!(near3(bs["c"].0, c.0) && near3(bs["c"].1, c.1), "{bs:?}");
}

/// `s`'s design as a design saved before #23812 opens: no frame member has `section_face_order`, so each keeps the
/// kernel's face numbering.
fn as_older_design(s: &Session) -> Session {
    let mut doc = solidcraft_doc::Document::clone(&s.doc);
    for f in &mut doc.features {
        f.section_face_order = false;
    }
    Session::new(doc)
}

/// Each body's volume and box, and its sorted face names, by body name.
type Built = (std::collections::BTreeMap<String, (f64, [f64; 3], [f64; 3])>, std::collections::BTreeMap<String, Vec<String>>);

fn built(s: &mut Session) -> Built {
    let faces = s
        .model
        .state()
        .bodies
        .iter()
        .map(|b| {
            let mut n = solidcraft_doc::naming::face_names(b).to_vec();
            n.sort();
            (b.name.clone(), n)
        })
        .collect();
    (bodies(s).into_iter().map(|b| (b.0, (b.1, b.2, b.3))).collect(), faces)
}

#[test]
fn auto_is_the_same_whatever_the_pick_order() {
    let build = |reverse: bool| {
        let mut s = Session::default();
        cross_member_frame(&mut s);
        let mut lines: Vec<String> = sketch_lines(&s, "Frame").into_iter().map(|l| l.0).collect();
        assert_eq!(lines.len(), 5);
        if reverse {
            lines.reverse();
        }
        let names: serde_json::Map<String, Value> = lines.iter().map(|l| (l.clone(), json!(l))).collect();
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "lines": lines, "names": names}));
        built(&mut s)
    };
    let ((drawn, drawn_faces), (picked, picked_faces)) = (build(false), build(true));
    assert_eq!(drawn.keys().collect::<Vec<_>>(), picked.keys().collect::<Vec<_>>());
    for (line, (v, lo, hi)) in &drawn {
        let (pv, plo, phi) = picked[line];
        assert!(rel(pv, *v) < 1e-9 && near3(plo, *lo) && near3(phi, *hi), "{line}: drawn {drawn:?} picked {picked:?}");
    }
    assert_eq!(drawn_faces, picked_faces);
}

#[test]
fn a_non_auto_frame_is_unchanged() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre"}));
    assert_stage_one_mitre_rectangle(&mut s);
}

/// Stage 1's Mitre rectangle, exactly. Recorded on `frame-auto-joints` at 4afc6a0c2, before Auto was built: there the
/// non-Auto path was `frame-corner-cuts`' (3681bf74a) unchanged (`git diff 3681bf74a 4afc6a0c2` changes only override
/// parsing for 3+ members). Each member runs out to the rectangle's outer corners, 20 past its line's ends, and keeps
/// A × its line: A·600 = 252493.80, A·400 = 168329.20.
fn assert_stage_one_mitre_rectangle(s: &mut Session) {
    let (got, faces) = built(s);
    // A frame member made now names each tube side by the section segment it was swept from (#23812): the tube's
    // 16 sides, then its caps, 16 and 17, which the mitres cut away. Each tube's names are its own, after its line.
    let mut now: Vec<String> = ["corner_end", "corner_start"].iter().map(|n| n.to_string()).collect();
    now.extend((0..16).map(|k| format!("face:{k}")));
    now.sort();
    let mut lines = Vec::new();
    for (name, names) in &faces {
        let line = names.first().and_then(|n| n.strip_prefix("F2:")).and_then(|n| n.split_once(':')).map(|(l, _)| l.to_string()).unwrap();
        let mut own: Vec<String> = names.iter().map(|n| n.strip_prefix(&format!("F2:{line}:")).unwrap_or(n).to_string()).collect();
        own.sort();
        assert_eq!(own, now, "{name}: {names:?}");
        lines.push(line);
    }
    lines.sort();
    lines.dedup();
    assert_eq!(lines.len(), 4, "{lines:?}");
    // Recorded before #23812, the names of a design saved then: the kernel's face order.
    let (got_older, faces) = built(&mut as_older_design(s));
    assert_eq!(got_older, got);
    let want = [
        ("Rect Tube 40x40x3", 252_493.801_996_584_55, [-20.0, -20.0, -20.0], [620.0, 20.0, 20.0]),
        ("Rect Tube 40x40x3 (2)", 168_329.201_030_185_65, [580.0, -20.0, -20.0], [620.0, 420.0, 20.0]),
        ("Rect Tube 40x40x3 (3)", 252_493.801_996_583_7, [-20.0, 380.0, -20.0], [620.0, 420.0, 20.0]),
        ("Rect Tube 40x40x3 (4)", 168_329.201_030_186_87, [-20.0, -20.0, -20.0], [20.0, 420.0, 20.0]),
    ];
    assert_eq!(got.len(), 4, "{got:?}");
    // Its two mitred ends named for the ends they finish, and the tube's own faces.
    let mut names: Vec<String> = ["corner_end", "corner_start"].iter().map(|n| format!("F2:{n}")).collect();
    names.extend([0, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17].iter().map(|k| format!("F2:face:{k}")));
    names.sort();
    for (name, v, lo, hi) in want {
        let (gv, glo, ghi) = got[name];
        assert!(rel(gv, v) < 1e-8 && near3(glo, lo) && near3(ghi, hi), "{name}: {:?}", got[name]);
        assert_eq!(faces[name], names, "{name}");
    }
}

#[test]
fn an_auto_override_on_a_mitre_frame_builds_as_mitre() {
    // Only an Auto frame builds by Auto's rules: on a Mitre frame an Auto override is the frame's own Mitre.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (bottom, left) = (line_at_y(&s, "Frame", 0.0), line_at_x(&s, "Frame", 0.0));
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "corners": [{"members": [bottom, left], "corner": "auto"}]}),
    );
    assert_stage_one_mitre_rectangle(&mut s);
}

#[test]
fn an_auto_override_on_a_butt_frame_keeps_its_flip() {
    // On a Butt frame, an Auto override with Flip at the origin is a flipped Butt there, built as stage 1 builds a
    // Butt override with Flip.
    let build = |kind: &str| {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        let (bottom, left) = (line_at_y(&s, "Frame", 0.0), line_at_x(&s, "Frame", 0.0));
        run(
            &mut s,
            "frame.member",
            json!({"sketch": "Frame", "profile": tube(), "corner": "butt",
                   "corners": [{"members": [bottom, left], "corner": kind, "flip": true}]}),
        );
        let (b, l) = bottom_and_left(&mut s);
        (b, l, built(&mut s))
    };
    let (bottom, left, auto) = build("auto");
    // Flipped at the origin: the left runs through to the bottom's outer face (y = −20), the bottom stops on the
    // left's near face (x = 20). The other corners are the frame's unflipped Butt: the bottom runs out to x = 620,
    // the left stops on the top's near face, y = 380.
    assert!((left.2[1] + 20.0).abs() < 1e-6 && (left.3[1] - 380.0).abs() < 1e-6, "{left:?}");
    assert!((bottom.2[0] - 20.0).abs() < 1e-6 && (bottom.3[0] - 620.0).abs() < 1e-6, "{bottom:?}");
    // And exactly as stage 1's Butt override with Flip: volumes, boxes and face names.
    let (_, _, butt) = build("butt");
    assert_eq!(auto.1, butt.1);
    for (name, (v, lo, hi)) in &butt.0 {
        let (av, alo, ahi) = auto.0[name];
        assert!(rel(av, *v) < 1e-12 && near3(alo, *lo) && near3(ahi, *hi), "{name}: auto {:?} butt {:?}", auto.0, butt.0);
    }
}

#[test]
fn a_three_tube_override_on_a_mitre_frame_still_fails() {
    // A hand-edited design: a Mitre frame whose two-member Auto override is made three members. An Auto override
    // doesn't make the frame Auto, so it is not at a corner of the frame (three tubes never meet at one).
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let l = sketch_lines(&s, "Frame");
    let (a, b, c) = (&l[0].0, &l[1].0, &l[2].0);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "corners": [{"members": [a, b], "corner": "auto"}]}));
    let member = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    let json = serde_json::from_str::<Value>(&s.doc.to_json()).unwrap().to_string();
    let from = format!(r#""members":[{{"line":"{a}"}},{{"line":"{b}"}}]"#);
    assert!(json.contains(&from), "{json}");
    let edited = json.replace(&from, &format!(r#""members":[{{"line":"{a}"}},{{"line":"{b}"}},{{"line":"{c}"}}]"#));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&edited).unwrap());
    let e = reopened.model.result(member).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(e.contains("A corner override is not at a corner of the frame"), "{e}");
}

// ---------------------------------------------------------------------------------------------
// Auto lines sections up (#4003 stage 2, Goal 7): a group's sketch normal is up, outer tubes run round the outline

/// A 600 × 400 rectangle on XZ (the front plane: sketch x = +X, sketch y = −Z, normal +Y), as the frame sketch
/// `Frame`: x 0…600, z 0…400, drawn anticlockwise in the sketch, so Auto runs every side the way it is drawn.
fn vertical_rectangle_frame(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XZ", "name": "Frame"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, -400]}));
    run(s, "sketch.finish", json!({}));
}

/// A 40 × 20 flat bar, square cornered: A = 800.
fn flat_bar() -> Value {
    json!({"kind": "bar", "width": 40, "height": 20})
}

/// Every body's (min, max, volume), sorted by box.
fn sorted_boxes(s: &mut Session) -> Vec<([f64; 3], [f64; 3], f64)> {
    let mut bs: Vec<_> = bodies(s).into_iter().map(|b| (b.2, b.3, b.1)).collect();
    // By the box to 1e-3, so rounding never reorders two boxes that share a corner coordinate.
    bs.sort_by_key(|b| b.0.iter().chain(&b.1).map(|v| (v * 1e3).round() as i64).collect::<Vec<_>>());
    bs
}

/// `got` are `want` (min, max, volume), boxes to 1e-6 and volumes to MEASURED.
fn assert_boxes(got: &[([f64; 3], [f64; 3], f64)], want: &[([f64; 3], [f64; 3], f64)]) {
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(near3(g.0, w.0) && near3(g.1, w.1) && rel(g.2, w.2) < MEASURED, "got {g:?} want {w:?}\nall {got:?}");
    }
}

#[test]
fn auto_lines_up_a_vertical_rectangle() {
    let mut s = Session::default();
    vertical_rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": flat_bar(), "corner": "auto"}));
    // Up is the sketch's normal, +Y, for all four: each bar's height (20) lies across the frame's plane, y −10…10,
    // and its width (40) in the plane, ±20 about its line. (By world Z the 600s would lie flat, y −20…20.)
    // Butts at 90°: the 600s run through to the 400s' outer faces, 20 past each end, x −20…620: A·640 = 512000.
    // The 400s are fitted flat to the 600s' near faces, z 20…380: A·360 = 288000.
    let (long, short) = (800.0 * 640.0, 800.0 * 360.0);
    assert_boxes(
        &sorted_boxes(&mut s),
        &[
            ([-20.0, -10.0, -20.0], [620.0, 10.0, 20.0], long),
            ([-20.0, -10.0, 20.0], [20.0, 10.0, 380.0], short),
            ([-20.0, -10.0, 380.0], [620.0, 10.0, 420.0], long),
            ([580.0, -10.0, 20.0], [620.0, 10.0, 380.0], short),
        ],
    );
}

#[test]
fn auto_lines_up_head_to_head_lines() {
    // Two lines drawn away from the corner at the origin on XZ: along −X (600) and along +Z (400, sketch y −400).
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "L"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [-600, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -400]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "L", "profile": flat_bar(), "corner": "auto", "anchor": "bottom_left"}));
    // Up is +Y for both, and the bottom-left anchor (−20, −10) puts each section's y 10 above its line: both sit on
    // the +Y side of the frame's plane, y 0…20. (By world Z, the −X line's x would be −Y and its bar y −40…0.)
    // In the plane each section's x is y × its run: Z along −X, X along +Z, so the 600 occupies z 0…40 and the 400
    // x 0…40. The 600 runs through to the 400's far face, x 40 (A·640); the 400 is fitted to the 600's top, z 40
    // (A·360).
    assert_boxes(
        &sorted_boxes(&mut s),
        &[([-600.0, 0.0, 0.0], [40.0, 20.0, 40.0], 800.0 * 640.0), ([0.0, 0.0, 40.0], [40.0, 20.0, 400.0], 800.0 * 360.0)],
    );
}

/// A 600 × 400 rectangle on XY drawn clockwise seen from +Z, as the frame sketch `Frame`, with Auto members of
/// `profile` anchored bottom left. Each side runs against the anticlockwise outline, so Auto turns its section round:
/// then x = up × run points into the rectangle for every side, and the bottom-left anchor (−20, −20) puts each 40
/// tube wholly inside it, 0…40 in from its line and z 0…40.
fn clockwise_auto_frame(profile: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 400], [600, 400], [600, 0], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": profile, "corner": "auto", "anchor": "bottom_left"}));
    s
}

#[test]
fn auto_runs_outer_tubes_round_the_outline() {
    let mut s = clockwise_auto_frame(tube());
    // The 600s run through to the 400s' outer faces, which lie on the lines x = 0 and 600: A·600. The 400s are
    // fitted to the 600s' inner faces, y 40 and 360: A·320.
    let (long, short) = (tube_area() * 600.0, tube_area() * 320.0);
    assert_boxes(
        &sorted_boxes(&mut s),
        &[
            ([0.0, 0.0, 0.0], [600.0, 40.0, 40.0], long),
            ([0.0, 40.0, 0.0], [40.0, 360.0, 40.0], short),
            ([0.0, 360.0, 0.0], [600.0, 400.0, 40.0], long),
            ([560.0, 40.0, 0.0], [600.0, 360.0, 40.0], short),
        ],
    );
}

#[test]
fn auto_lines_up_a_3d_chain_in_its_plane() {
    // A post and a rail of a 3D sketch, in the plane y = 0: their chain's normal pointing up is +Y (no Z part).
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tower"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 1000], [600, 0, 1000]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Tower", "profile": {"kind": "bar", "width": 60, "height": 10}, "corner": "auto"}));
    // Both bars' height (10) along Y, y −5…5, their width (60) in the plane: the post's along X, the rail's along Z.
    // (By world Z the rail would lie flat, y −30…30.) Their chained corner is mitred on the plane through
    // (0, 0, 1000) square to (1, 0, 1): the post reaches z 1030 at x −30, the rail x −30 at z 1030. A mitre through
    // the centreline keeps A × the line: 600·1000 and 600·600.
    assert_boxes(
        &sorted_boxes(&mut s),
        &[([-30.0, -5.0, 0.0], [30.0, 5.0, 1030.0], 600_000.0), ([-30.0, -5.0, 970.0], [600.0, 5.0, 1030.0], 360_000.0)],
    );
}

/// The 40 × 40 × 3 tube with corner Auto on a 3D sketch of a rail along X, (0, 0, 0)…(600, 0, 0), then a post from the
/// rail's middle to `first` and one to `second`; `extra` goes into the command too.
fn posts_on_a_3d_rail(first: [f64; 3], second: [f64; 3], extra: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create3d", json!({"name": "Rail"}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [600, 0, 0]]}));
    for end in [first, second] {
        run(&mut s, "sketch.line3d", json!({"points": [[300, 0, 0], end]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let mut p = json!({"sketch": "Rail", "profile": tube(), "corner": "auto"});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    run(&mut s, "frame.member", p);
    s
}

#[test]
fn auto_ends_two_posts_of_a_3d_sketch_at_the_rail_between_them() {
    // The rail runs through, A·600; each post is 200 long from the rail's line and starts at its face, 20 off: A·180.
    let (rail, post) = (([0.0, -20.0, -20.0], [600.0, 20.0, 20.0], tube_area() * 600.0), tube_area() * 180.0);
    let up = ([280.0, 20.0, -20.0], [320.0, 200.0, 20.0], post);
    let mut s = posts_on_a_3d_rail([300.0, 200.0, 0.0], [300.0, -200.0, 0.0], json!({}));
    assert_boxes(&sorted_boxes(&mut s), &[rail, ([280.0, -200.0, -20.0], [320.0, -20.0, 20.0], post), up]);
    // The second post square to the first: their tubes only meet along the rail's edge.
    let mut s = posts_on_a_3d_rail([300.0, 200.0, 0.0], [300.0, 0.0, 200.0], json!({}));
    assert_boxes(&sorted_boxes(&mut s), &[rail, ([280.0, -20.0, 20.0], [320.0, 20.0, 200.0], post), up]);
    // A weld gap of 2 holds each off the rail's face: A·178.
    let mut s = posts_on_a_3d_rail([300.0, 200.0, 0.0], [300.0, -200.0, 0.0], json!({"gap": 2}));
    let post = tube_area() * 178.0;
    assert_boxes(
        &sorted_boxes(&mut s),
        &[rail, ([280.0, -200.0, -20.0], [320.0, -22.0, 20.0], post), ([280.0, 22.0, -20.0], [320.0, 200.0, 20.0], post)],
    );
}

#[test]
fn an_end_cap_sits_on_a_tube_auto_runs_against_its_line() {
    // The bottom, drawn (600, 0) → (0, 0), runs through and lies inside the rectangle, y 0…40, z 0…40; its ends are
    // cut square at x = 600 (its drawn start) and x = 0 (its drawn end), the 400s' outer faces. End Cap measures
    // the member from its drawn start, so both are open ends, and each cap covers the same 40 × 40, 6 thick past
    // its end: x 600…606 and −6…0.
    let mut s = clockwise_auto_frame(square_tube());
    let bottom = bodies(&mut s).into_iter().find(|b| b.3[0] - b.2[0] > 500.0 && b.3[1] < 100.0).unwrap();
    let start = face_pick(&s, &bottom.0, [600.0, 1.5, 20.0], [1.0, 0.0, 0.0]);
    let end = face_pick(&s, &bottom.0, [0.0, 1.5, 20.0], [-1.0, 0.0, 0.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [start, end], "thickness": 6}));
    let mut caps: Vec<Measured> = bodies(&mut s).into_iter().filter(|b| b.0.contains("End Cap")).collect();
    caps.sort_by(|a, b| a.2[0].total_cmp(&b.2[0]));
    assert_eq!(caps.len(), 2, "{caps:?}");
    assert!(near3(caps[0].2, [-6.0, 0.0, 0.0]) && near3(caps[0].3, [0.0, 40.0, 40.0]), "{caps:?}");
    assert!(near3(caps[1].2, [600.0, 0.0, 0.0]) && near3(caps[1].3, [606.0, 40.0, 40.0]), "{caps:?}");
}

/// A face of a body, as a point on its plane and its outward normal.
type Pick = ([f64; 3], [f64; 3]);

/// An open U on XY: the bottom (0,0)→(600,0), the right drawn down (600,400)→(600,0), the top (600,400)→(0,400), in
/// Auto members of `member` (frame.member's profile and anchor), after `setup`. Open, nothing is outer and the right
/// runs as drawn. Closed by the left (0,400)→(0,0), the outline runs up the right side, so Auto runs the right against
/// its line. Gives the right tube and the names of its faces at `open`, then once the U is closed, at `closed`.
fn names_across_closing(setup: impl Fn(&mut Session), member: Value, open: &[Pick], closed: &[Pick]) -> [(Measured, Vec<String>); 2] {
    let mut s = Session::default();
    setup(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    for points in [[[0, 0], [600, 0]], [[600, 400], [600, 0]], [[600, 400], [0, 400]]] {
        run(&mut s, "sketch.line", json!({"points": points}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let mut p = json!({"sketch": "Frame", "corner": "auto"});
    for (k, v) in member.as_object().unwrap() {
        p[k] = v.clone();
    }
    run(&mut s, "frame.member", p);
    let named = |s: &mut Session, picks: &[Pick]| {
        let right = bodies(s).into_iter().find(|b| b.3[1] - b.2[1] > 300.0 && b.2[0] > 500.0).unwrap();
        let names = solidcraft_doc::naming::face_names(s.model.state().body(&right.0).unwrap()).to_vec();
        let picked = picks.iter().map(|(at, n)| names[face_pick(s, &right.0, *at, *n)["index"].as_u64().unwrap() as usize].clone()).collect();
        (right, picked)
    };
    let before = named(&mut s, open);
    run(&mut s, "sketch.edit", json!({"sketch": "Frame"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 400], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(bodies(&mut s).len(), 4);
    [before, named(&mut s, closed)]
}

/// The walls of a 40 × 40 box tube with 3 mm walls whose box starts at x0 and z0: facing +X, −X, +Z, −Z outside, then
/// the bore's walls behind them.
fn box_walls(x0: f64, z0: f64) -> [Pick; 8] {
    let (mx, mz) = (x0 + 20.0, z0 + 20.0);
    [
        ([x0 + 40.0, 200.0, mz], [1.0, 0.0, 0.0]),
        ([x0, 200.0, mz], [-1.0, 0.0, 0.0]),
        ([mx, 200.0, z0 + 40.0], [0.0, 0.0, 1.0]),
        ([mx, 200.0, z0], [0.0, 0.0, -1.0]),
        ([x0 + 37.0, 200.0, mz], [-1.0, 0.0, 0.0]),
        ([x0 + 3.0, 200.0, mz], [1.0, 0.0, 0.0]),
        ([mx, 200.0, z0 + 37.0], [0.0, 0.0, -1.0]),
        ([mx, 200.0, z0 + 3.0], [0.0, 0.0, 1.0]),
    ]
}

/// The same tube before and after: the same box and volume.
fn assert_same_solid(before: &Measured, after: &Measured) {
    assert!(near3(before.2, after.2) && near3(before.3, after.3) && rel(after.1, before.1) < 1e-9, "{before:?} {after:?}");
}

#[test]
fn closing_an_outline_keeps_a_tubes_face_names() {
    // Each wall of the right tube keeps its name: the wall at the same place in its section, outer wall, bore wall,
    // top and bottom alike. Centred, the tube is the same solid either way round, x 580…620, z −20…20.
    let walls = box_walls(580.0, -20.0);
    let [(open, before), (closed, after)] = names_across_closing(|_| {}, json!({"profile": tube(), "anchor": "center"}), &walls, &walls);
    assert_same_solid(&open, &closed);
    assert_eq!(before, after);
    // Anchored bottom left (−20, −20), its section's x is up × run: +X running as drawn (−Y), the tube outside the U at
    // x 600…640; −X running up (+Y), inside the closed outline at x 560…600; z 0…40 both ways. Built from its section
    // mirrored, it is the open tube moved 40 along −X: each wall keeps the name of the wall it was moved from.
    let [(open, before), (closed, after)] =
        names_across_closing(|_| {}, json!({"profile": tube(), "anchor": "bottom_left"}), &box_walls(600.0, 0.0), &box_walls(560.0, 0.0));
    let at = |b: &Measured| [b.2[0], b.3[0], b.2[2], b.3[2]];
    assert!(at(&open) == [600.0, 640.0, 0.0, 40.0] && at(&closed) == [560.0, 600.0, 0.0, 40.0], "{open:?} {closed:?}");
    assert_eq!(before, after);
}

#[test]
fn a_sketch_section_off_its_origin_keeps_its_face_names() {
    // A square tube drawn in its own sketch about (100, 50), not about the sketch's origin: 40 × 40 with 3 mm walls
    // and square corners, placed by its centre. It is the same solid either way round, x 580…620, z −20…20, and each
    // wall keeps its name.
    let section = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Tube section"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [80, 30], "p1": [120, 70]}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [83, 33], "p1": [117, 67]}));
        run(s, "sketch.finish", json!({}));
    };
    let walls = box_walls(580.0, -20.0);
    let [(open, before), (closed, after)] =
        names_across_closing(section, json!({"profile_sketch": "Tube section", "anchor": "center"}), &walls, &walls);
    assert_same_solid(&open, &closed);
    assert_eq!(before, after);
}

#[test]
fn an_angle_section_keeps_its_face_names() {
    // A 60 × 40 × 5 angle, centred: its 60 leg along the section's x at its bottom (z −20…−15), its 40 leg up its
    // left side. Open, the right runs −Y and the section's x is +X: the 40 leg at x 570…575. Run the other way the
    // section is mirrored and the 40 leg is at x 625…630. Each face keeps the name of the face swept from the same
    // edge of the section: the 60 leg's outer (z −20) and inner (z −15) faces, and the 40 leg's outer face (x 570
    // facing −X, then x 630 facing +X) and its inner face (x 575, then 625).
    let open = [
        ([600.0, 200.0, -20.0], [0.0, 0.0, -1.0]),
        ([600.0, 200.0, -15.0], [0.0, 0.0, 1.0]),
        ([570.0, 200.0, 0.0], [-1.0, 0.0, 0.0]),
        ([575.0, 200.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    let closed = [
        ([600.0, 200.0, -20.0], [0.0, 0.0, -1.0]),
        ([600.0, 200.0, -15.0], [0.0, 0.0, 1.0]),
        ([630.0, 200.0, 0.0], [1.0, 0.0, 0.0]),
        ([625.0, 200.0, 0.0], [-1.0, 0.0, 0.0]),
    ];
    let angle = json!({"kind": "angle", "width": 60, "height": 40, "thickness": 5});
    let [(_, before), (_, after)] = names_across_closing(|_| {}, json!({"profile": angle, "anchor": "center"}), &open, &closed);
    assert_eq!(before, after);
}

#[test]
fn mitre_frames_keep_todays_placement() {
    // Only Auto lines sections up: the vertical rectangle under Mitre places each bar as stage 1 does, by world Z.
    let mut s = Session::default();
    vertical_rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": flat_bar(), "corner": "mitre"}));
    // The 600s lie flat: width along Y (y −20…20), height in the plane (z ±10). The 400s stand on edge: width along X
    // (x ±20), height along Y (y −10…10). Each mitre plane bisects its corner, through the corner point, so the
    // 600s' outer faces (z −10, 410) reach x −10 and 610, and the 400s' (x −20, 620) reach z −20 and 420. A plane
    // through the centreline keeps A × the line: A·600 = 480000, A·400 = 320000.
    assert_boxes(
        &sorted_boxes(&mut s),
        &[
            ([-20.0, -10.0, -20.0], [20.0, 10.0, 420.0], 320_000.0),
            ([-10.0, -20.0, -10.0], [610.0, 20.0, 10.0], 480_000.0),
            ([-10.0, -20.0, 390.0], [610.0, 20.0, 410.0], 480_000.0),
            ([580.0, -10.0, -20.0], [620.0, 10.0, 420.0], 320_000.0),
        ],
    );
}

// ---------------------------------------------------------------------------------------------
// Fitting to earlier Frame Members and their copies (#4003 Goal 6)

/// Frame Member `A`: the 600 × 400 rectangle `Frame` in 40 × 40 tube, its bodies `A`, `A (2)`…. Corner None
/// leaves each tube square, from its line's start to its end: the bottom is x 0…600, y −20…20, z −20…20, the top
/// y 380…420.
fn earlier_frame(s: &mut Session) {
    rectangle_frame(s);
    run(s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "name": "A", "body_name": "A"}));
}

/// A `size` square tube, 2 thick.
fn square_of(size: f64) -> Value {
    json!({"kind": "rect_tube", "width": size, "height": size, "wall": 2})
}

/// Frame Member `B` (bodies `B`, `B (2)`…) under Auto: `lines` in a sketch on XY raised `z`, in `size` square tube.
fn later_frame(s: &mut Session, z: f64, lines: &[[[f64; 2]; 2]], size: f64, fit_ends: bool) {
    let mut sketch = json!({"plane": "XY", "name": "Later"});
    if z != 0.0 {
        sketch["offset"] = json!(z);
    }
    run(s, "sketch.create", sketch);
    for l in lines {
        run(s, "sketch.line", json!({"points": l}));
    }
    run(s, "sketch.finish", json!({}));
    run(s, "frame.member", json!({"sketch": "Later", "profile": square_of(size), "corner": "auto", "fit_ends": fit_ends, "body_name": "B"}));
}

/// The bodies whose names start with `prefix`.
fn named(s: &mut Session, prefix: &str) -> Vec<Measured> {
    bodies(s).into_iter().filter(|b| b.0.starts_with(prefix)).collect()
}

/// The one body of B, as B's line (300, 0)…(300, 400) at `z` builds it: its bbox y runs `lo`…`hi`.
fn assert_b_runs(s: &mut Session, lo: f64, hi: f64) {
    let bs = named(s, "B");
    assert_eq!(bs.len(), 1, "{bs:?}");
    let b = &bs[0];
    assert!((b.2[1] - lo).abs() < 1e-6 && (b.3[1] - hi).abs() < 1e-6, "B runs y {}…{}, not {lo}…{hi}: {b:?}", b.2[1], b.3[1]);
}

#[test]
fn fit_ends_fits_a_later_frame_to_an_earlier_one() {
    let mut s = Session::default();
    earlier_frame(&mut s);
    later_frame(&mut s, 0.0, &[[[300.0, 0.0], [300.0, 400.0]]], 25.0, true);
    // B's ends lie on A's bottom tube (y −20…20) and top tube (y 380…420): each is fitted flat to the tube's near
    // face, so B runs y 20…380.
    assert_b_runs(&mut s, 20.0, 380.0);
}

#[test]
fn without_fit_ends_the_later_frame_overlaps() {
    let mut s = Session::default();
    earlier_frame(&mut s);
    later_frame(&mut s, 0.0, &[[[300.0, 0.0], [300.0, 400.0]]], 25.0, false);
    // Square line ends: y 0…400, overlapping A's tubes.
    assert_b_runs(&mut s, 0.0, 400.0);
}

#[test]
fn two_braces_meeting_inside_an_earlier_tube_are_fitted_not_mitred() {
    let mut s = Session::default();
    earlier_frame(&mut s);
    // Two braces from (300, 0), inside A's bottom tube, out to (150, 200) and (450, 200): a corner of B at 106°
    // that Auto would butt, but it lies inside an earlier tube, so it isn't jointed. Both ends are fitted flat to
    // the tube's near face, y = 20; jointed, the through brace would run on to its corner cut, below y = 0.
    later_frame(&mut s, 0.0, &[[[300.0, 0.0], [150.0, 200.0]], [[300.0, 0.0], [450.0, 200.0]]], 20.0, true);
    let bs = named(&mut s, "B");
    assert_eq!(bs.len(), 2, "{bs:?}");
    for b in &bs {
        assert!((b.2[1] - 20.0).abs() < 1e-6, "{b:?}");
    }
}

#[test]
fn a_moved_earlier_frame_is_fitted_where_it_is() {
    let mut s = Session::default();
    earlier_frame(&mut s);
    let a: Vec<String> = named(&mut s, "A").into_iter().map(|b| b.0).collect();
    run(&mut s, "solid.move", json!({"bodies": a, "translate": [0, 0, 100]}));
    // A's tubes now lie at z 80…120: B, 100 up, ends on them and is fitted to them, y 20…380.
    later_frame(&mut s, 100.0, &[[[300.0, 0.0], [300.0, 400.0]]], 25.0, true);
    assert_b_runs(&mut s, 20.0, 380.0);
}

#[test]
fn a_mirrored_earlier_frame_is_fitted() {
    let mut s = Session::default();
    earlier_frame(&mut s);
    let a: Vec<String> = named(&mut s, "A").into_iter().map(|b| b.0).collect();
    run(&mut s, "solid.mirror", json!({"bodies": a, "plane": "YZ"}));
    // The copies lie at x −600…0: B at x = −300 ends on the mirrored bottom and top tubes and is fitted to their
    // faces, y 20…380 (A's own tubes are 300 away).
    later_frame(&mut s, 0.0, &[[[-300.0, 0.0], [-300.0, 400.0]]], 25.0, true);
    assert_b_runs(&mut s, 20.0, 380.0);
}

#[test]
fn a_patterned_earlier_frame_is_fitted() {
    let mut s = Session::default();
    earlier_frame(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["A"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 300}));
    // The second instance's tubes lie at z 280…320: B, 300 up, is fitted to them, y 20…380.
    later_frame(&mut s, 300.0, &[[[300.0, 0.0], [300.0, 400.0]]], 25.0, true);
    assert_b_runs(&mut s, 20.0, 380.0);
}

#[test]
fn an_end_on_the_second_diagonal_of_an_earlier_x_brace_is_fitted_to_it() {
    // A: an X brace of solid 40 × 40 bar centred on its lines, (0, 0)…(400, 400) then (0, 400)…(400, 0), crossing at
    // (200, 200), where each diagonal's middle lies inside the other. B's line runs square off the second diagonal
    // from (300, 100) on it: its end is fitted to that diagonal's side, so B and A (2) don't overlap. The same for
    // A's copies mirrored across YZ, which B meets at (−300, 100): B overlaps no tube of A or of its copies.
    for mirrored in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "X"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 400]]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 400], [400, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        let bar = json!({"kind": "bar", "width": 40, "height": 40});
        run(&mut s, "frame.member", json!({"sketch": "X", "profile": bar, "anchor": "center", "name": "A", "body_name": "A"}));
        let a: Vec<String> = named(&mut s, "A").into_iter().map(|b| b.0).collect();
        if mirrored {
            run(&mut s, "solid.mirror", json!({"bodies": a, "plane": "YZ"}));
        }
        let x = if mirrored { -1.0 } else { 1.0 };
        later_frame(&mut s, 0.0, &[[[300.0 * x, 100.0], [450.0 * x, 250.0]]], 25.0, true);
        for other in bodies(&mut s).into_iter().map(|b| b.0).filter(|n| n != "B") {
            let i = run(&mut s, "inspect.interference", json!({"bodies": ["B", other]}));
            let o: f64 = i["interferences"].as_array().map_or(0.0, |all| all.iter().map(|x| f(&x["volume_mm3"])).sum());
            assert!(o < 1e-3, "mirrored {mirrored}: B overlaps {other} by {o} mm³");
        }
    }
}

/// B ([`later_frame`], one 25 tube) is fitted to the earlier body `to`: its start is cut flat on it, so its box runs
/// `lo`…`hi` (z ±12.5), its fitted faces are named for `to`, and it overlaps no other body.
fn assert_b_fitted_to(s: &mut Session, to: &str, lo: [f64; 2], hi: [f64; 2]) {
    let b = measured(s, "B");
    assert!(near3(b.2, [lo[0], lo[1], -12.5]) && near3(b.3, [hi[0], hi[1], 12.5]), "B is not cut on {to}: {b:?}");
    let faces = built(s).1;
    let mark = format!("corner_start:{to}:face:");
    assert!(faces["B"].iter().any(|n| n.contains(&mark)), "B is not fitted to {to}: {:?}", faces["B"]);
    for other in bodies(s).into_iter().map(|b| b.0).filter(|n| n != "B") {
        let i = run(s, "inspect.interference", json!({"bodies": ["B", other]}));
        let o: f64 = i["interferences"].as_array().map_or(0.0, |all| all.iter().map(|x| f(&x["volume_mm3"])).sum());
        assert!(o < 1e-3, "B overlaps {other} by {o} mm³");
    }
}

#[test]
fn a_later_end_fits_to_an_earlier_frames_piece() {
    // A: the Auto X brace (x_brace_member), d1 whole, d2 cut at (300, 200) into D2 and D2 · D1, which runs on to
    // (600, 0) (y = 400 − 2x/3). B's line runs square off it from (450, 100) on it to (530, 220), along
    // (2, 3)/√13. Its start is fitted to D2 · D1's near face, 20 along: the end's centre (450, 100) + 20·(2, 3)/√13,
    // its corners ±12.5·(3, −2)/√13 across. So B's box is x 450 + (40 − 37.5)/√13 … 530 + 37.5/√13,
    // y 100 + (60 − 25)/√13 … 220 + 25/√13 (its far end square), against x 450 − 37.5/√13 unfitted.
    let mut s = Session::default();
    x_brace_member(&mut s);
    later_frame(&mut s, 0.0, &[[[450.0, 100.0], [530.0, 220.0]]], 25.0, true);
    let r = 13f64.sqrt();
    assert_b_fitted_to(&mut s, "D2 · D1", [450.0 + 2.5 / r, 100.0 + 35.0 / r], [530.0 + 37.5 / r, 220.0 + 25.0 / r]);
}

#[test]
fn a_mirrored_earlier_pieces_tool_is_placed_right() {
    // The X brace mirrored across YZ: D2 · D1's copy runs (−300, 200)…(−600, 0), its material's middle near
    // (−450, 100). B mirrors the last test's line, (−450, 100)…(−530, 220): it is fitted to that copy, its box the
    // last one mirrored, x −530 − 37.5/√13 … −450 − 2.5/√13.
    let mut s = Session::default();
    x_brace_member(&mut s);
    let a: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    run(&mut s, "solid.mirror", json!({"bodies": a, "plane": "YZ"}));
    let copy = bodies(&mut s)
        .into_iter()
        .find(|b| (-500.0..-400.0).contains(&b.4[0]) && (50.0..150.0).contains(&b.4[1]))
        .unwrap_or_else(|| panic!("no copy of D2 · D1: {:?}", bodies(&mut s)))
        .0;
    later_frame(&mut s, 0.0, &[[[-450.0, 100.0], [-530.0, 220.0]]], 25.0, true);
    let r = 13f64.sqrt();
    assert_b_fitted_to(&mut s, &copy, [-530.0 - 37.5 / r, 100.0 + 35.0 / r], [-450.0 - 2.5 / r, 220.0 + 25.0 / r]);
}

#[test]
fn a_copy_of_a_crossing_tube_is_not_taken_for_a_short_piece_inside_it() {
    // A plus, v (200, −100)…(200, 25) drawn first, h (0, 0)…(400, 0): v's piece past h runs 0…25 along its line, so
    // the points a quarter, half and three quarters along it (y 6.25, 12.5, 18.75) lie in h's wall too. h's mirrored
    // copy is h's, not that piece's: B, square off it from (−100, 0), is fitted to its near face y = 20.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plus"}));
    run(&mut s, "sketch.line", json!({"points": [[200, -100], [200, 25]], "ids": ["v"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Plus", "profile": tube(), "corner": "auto", "names": {"h": "H", "v": "V"}}));
    let a: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    run(&mut s, "solid.mirror", json!({"bodies": a, "plane": "YZ"}));
    let copy = bodies(&mut s)
        .into_iter()
        .find(|b| near3(b.2, [-400.0, -20.0, -20.0]) && near3(b.3, [0.0, 20.0, 20.0]))
        .unwrap_or_else(|| panic!("no copy of H: {:?}", bodies(&mut s)))
        .0;
    later_frame(&mut s, 0.0, &[[[-100.0, 0.0], [-100.0, 200.0]]], 25.0, true);
    assert_b_fitted_to(&mut s, &copy, [-112.5, 20.0], [-87.5, 200.0]);
}

#[test]
fn a_pasted_frame_with_a_dropped_piece_is_matched_by_shape_not_position() {
    // The plus with v's piece past h (y 0…10) wholly inside h: no body, so a pasted copy (bodies named by position)
    // has one body fewer than members and a body's place in the list is not its member's. w crosses h too; B, from
    // (300, -60) along +x, lands in the copy's w tube and is still fitted to its face x = 320.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plus"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]}));
    run(&mut s, "sketch.line", json!({"points": [[100, -100], [100, 10]], "ids": ["v"]}));
    run(&mut s, "sketch.line", json!({"points": [[300, -100], [300, 90]], "ids": ["w"]}));
    run(&mut s, "sketch.finish", json!({}));
    let fid = run(&mut s, "frame.member", json!({"sketch": "Plus", "profile": tube(), "corner": "auto"}))["feature"].clone();
    run(&mut s, "timeline.copy", json!({"features": [fid]}));
    let copy = run(&mut s, "timeline.paste", json!({}))["pasted"][0]["id"].as_u64().unwrap();
    assert!(!s.doc.feature(copy).unwrap().body_names.is_empty(), "a copy names its bodies by position");
    run(&mut s, "timeline.delete", json!({"feature": fid}));
    let w = bodies(&mut s)
        .into_iter()
        .find(|b| near3(b.2, [280.0, -100.0, -20.0]) && near3(b.3, [320.0, -20.0, 20.0]))
        .unwrap_or_else(|| panic!("no W: {:?}", bodies(&mut s)))
        .0;
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Later"}));
    run(&mut s, "sketch.line", json!({"points": [[300, -60], [500, -60]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Later", "profile": square_of(25.0), "corner": "auto", "fit_ends": true, "body_name": "B"}));
    let b = measured(&mut s, "B");
    assert!(near3(b.2, [320.0, -72.5, -12.5]) && near3(b.3, [500.0, -47.5, 12.5]), "B is not cut on {w}: {b:?}");
}

#[test]
fn a_later_end_fits_to_an_earlier_frames_whole_diagonal() {
    // The same, B landing on d1, which the crossing leaves whole (y = 2x/3): from (450, 300) on it square off to
    // (530, 180), along (2, −3)/√13. Fitted 20 along to D1's near face, B's box is x 450 + 2.5/√13 … 530 + 37.5/√13,
    // y 180 − 25/√13 … 300 − 35/√13.
    let mut s = Session::default();
    x_brace_member(&mut s);
    later_frame(&mut s, 0.0, &[[[450.0, 300.0], [530.0, 180.0]]], 25.0, true);
    let r = 13f64.sqrt();
    assert_b_fitted_to(&mut s, "D1", [450.0 + 2.5 / r, 180.0 - 25.0 / r], [530.0 + 37.5 / r, 300.0 - 35.0 / r]);
}

#[test]
fn earlier_tubes_are_never_changed() {
    let mut s = Session::default();
    earlier_frame(&mut s);
    let before = named(&mut s, "A");
    later_frame(&mut s, 0.0, &[[[300.0, 0.0], [300.0, 400.0]], [[0.0, 200.0], [600.0, 200.0]]], 25.0, true);
    assert_eq!(named(&mut s, "A"), before);
}

#[test]
fn a_later_group_in_another_plane_is_fitted_where_it_shares_a_point() {
    // A: a side frame, the 600 × 400 rectangle on XZ under Auto, a corner of it at the origin. B: on XY, an L from
    // the origin out to (0, −400) and on to (600, −400). B's end at the origin lies in A's corner: it is fitted to
    // A's tubes there, whose faces lie at y = ±20 (A is laid in XZ), so B's first tube runs y −400…−20 (from its
    // line's far end, where B's own corner is jointed; its 40 × 40 section reaches y −420 round that corner).
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Side", "profile": tube(), "corner": "auto", "name": "A", "body_name": "A"}));
    let before = named(&mut s, "A");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Floor"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -400]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, -400], [600, -400]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Floor", "profile": tube(), "corner": "auto", "fit_ends": true, "body_name": "B"}));
    let bs = named(&mut s, "B");
    let side = bs.iter().find(|b| b.3[0] < 30.0).unwrap_or_else(|| panic!("{bs:?}"));
    assert!((side.3[1] + 20.0).abs() < 1e-6, "B's end at the origin stops on A's face y = −20: {side:?}");
    assert_eq!(named(&mut s, "A"), before);
}

#[test]
fn a_mitre_frame_fits_its_free_ends_and_none_never_does() {
    // Fit Ends on a frame that isn't Auto fits the ends at no corner (B's line has two), and leaves its corners as
    // stage 1 builds them; a None frame never fits. So B runs y 20…380 under Mitre, 0…400 under None.
    for (corner, lo, hi) in [("mitre", 20.0, 380.0), ("none", 0.0, 400.0)] {
        let mut s = Session::default();
        earlier_frame(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Later"}));
        run(&mut s, "sketch.line", json!({"points": [[300, 0], [300, 400]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "frame.member", json!({"sketch": "Later", "profile": square_of(25.0), "corner": corner, "fit_ends": true, "body_name": "B"}));
        assert_b_runs(&mut s, lo, hi);
    }
}

/// The overlap (mm³) between the bodies whose names start with `prefix`.
fn overlap(s: &mut Session, prefix: &str) -> f64 {
    let names: Vec<String> = named(s, prefix).into_iter().map(|b| b.0).collect();
    let i = run(s, "inspect.interference", json!({"bodies": names}));
    i["interferences"].as_array().map_or(0.0, |all| all.iter().map(|x| f(&x["volume_mm3"])).sum())
}

#[test]
fn ends_at_a_free_corner_are_fitted_to_each_other_too() {
    // An upright (300, 0)…(300, 300) and a 45° diagonal (300, 0)…(500, 200), 20 mm, leave one node inside A's
    // bottom tube: 135° from in line, Auto would mitre them, but the node is Free. Fitted to A alone, both stop at
    // y = 20, where the upright spans x 290…310 and the diagonal x 305.9…334.1 (its centre 320, half-width
    // 10 / cos 45°): they overlap up to y ≈ 24. The later laid of the two is also fitted to the earlier one.
    let mut s = Session::default();
    earlier_frame(&mut s);
    later_frame(&mut s, 0.0, &[[[300.0, 0.0], [300.0, 300.0]], [[300.0, 0.0], [500.0, 200.0]]], 20.0, true);
    let bs = named(&mut s, "B");
    assert_eq!(bs.len(), 2, "{bs:?}");
    for b in &bs {
        assert!(b.2[1] >= 20.0 - 1e-6, "{b:?}");
    }
    let o = overlap(&mut s, "B");
    assert!(o < 1e-3, "the braces overlap by {o} mm³: {bs:?}");
}

/// Construction points named after each `(name, point)`, for pairs to join.
fn points(s: &mut Session, at: &[(&str, [f64; 3])]) {
    for (name, p) in at {
        run(s, "construct.point.vertex", json!({"point": {"point": p}, "name": name}));
    }
}

/// A pair from construction point `a` to `b`, as `pairs` takes it.
fn pair(a: &str, b: &str) -> Value {
    json!({"a": {"construct_point": a}, "b": {"construct_point": b}})
}

#[test]
fn pair_braces_meeting_inside_an_earlier_tube_are_fitted_not_chained() {
    // Ruling A15: the braces of `ends_at_a_free_corner_are_fitted_to_each_other_too` as point pairs, tubes in no
    // sketch plane. Their node (300, 0, 0) lies inside A's bottom tube: the chain corner there is Free, not mitred
    // inside the tube, and both ends are fitted to A and to each other.
    let mut s = Session::default();
    earlier_frame(&mut s);
    points(&mut s, &[("N", [300.0, 0.0, 0.0]), ("U", [300.0, 300.0, 0.0]), ("D", [500.0, 200.0, 0.0])]);
    let pairs = json!([pair("N", "U"), pair("N", "D")]);
    run(&mut s, "frame.member", json!({"pairs": pairs, "profile": square_of(20.0), "corner": "auto", "fit_ends": true, "body_name": "B"}));
    let bs = named(&mut s, "B");
    assert_eq!(bs.len(), 2, "{bs:?}");
    for b in &bs {
        assert!(b.2[1] >= 20.0 - 1e-6, "{b:?}");
    }
    let o = overlap(&mut s, "B");
    assert!(o < 1e-3, "the braces overlap by {o} mm³: {bs:?}");
}

#[test]
fn pairs_ending_on_their_own_frames_tube_are_fitted_to_it_not_chained() {
    // Ruling A15 (finding 6): the same two pair braces in the rectangle's own Frame Member, under Auto. Their node is
    // on the bottom tube's middle, inside it: Free, so each brace is fitted to the bottom tube (laid first) and the
    // later one to the earlier, not mitred inside the tube. No tube of the frame overlaps another.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    points(&mut s, &[("N", [300.0, 0.0, 0.0]), ("U", [300.0, 300.0, 0.0]), ("D", [500.0, 200.0, 0.0])]);
    let pairs = json!([pair("N", "U"), pair("N", "D")]);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "pairs": pairs, "profile": tube(), "corner": "auto", "fit_ends": true, "body_name": "B"}));
    let bs = named(&mut s, "B");
    assert_eq!(bs.len(), 6, "{bs:?}");
    let braces: Vec<&Measured> = bs.iter().filter(|b| b.3[1] < 350.0 && b.2[0] > 250.0 && b.3[0] < 560.0).collect();
    assert_eq!(braces.len(), 2, "{bs:?}");
    for b in braces {
        assert!(b.2[1] >= 20.0 - 1e-6, "{b:?}");
    }
    let o = overlap(&mut s, "B");
    assert!(o < 1e-3, "the frame's tubes overlap by {o} mm³: {bs:?}");
}

#[test]
fn a_mitre_frame_fits_its_free_ends_to_its_own_tubes_in_drawing_order() {
    // Ruling A14: with no earlier Frame Member, the Mitre rectangle's cross-member (300, 0)…(300, 400) has two free
    // ends on the rails' middles. Each is fitted to the rail laid before it, in drawing order, not pick order: the
    // cross-member runs y 20…380 whichever order the lines are picked in, and every body comes out the same.
    let build = |reverse: bool| {
        let mut s = Session::default();
        cross_member_frame(&mut s);
        let mut lines: Vec<String> = sketch_lines(&s, "Frame").into_iter().map(|l| l.0).collect();
        if reverse {
            lines.reverse();
        }
        let names: serde_json::Map<String, Value> = lines.iter().map(|l| (l.clone(), json!(l))).collect();
        run(
            &mut s,
            "frame.member",
            json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "fit_ends": true, "lines": lines, "names": names}),
        );
        built(&mut s)
    };
    let ((drawn, drawn_faces), (picked, picked_faces)) = (build(false), build(true));
    assert_eq!(drawn.keys().collect::<Vec<_>>(), picked.keys().collect::<Vec<_>>());
    for (line, (v, lo, hi)) in &drawn {
        let (pv, plo, phi) = picked[line];
        assert!(rel(pv, *v) < 1e-9 && near3(plo, *lo) && near3(phi, *hi), "{line}: drawn {drawn:?} picked {picked:?}");
    }
    assert_eq!(drawn_faces, picked_faces);
    let cross = drawn.values().find(|b| b.1[0] > 250.0 && b.2[0] < 350.0).unwrap_or_else(|| panic!("{drawn:?}"));
    assert!(near3(cross.1, [280.0, 20.0, -20.0]) && near3(cross.2, [320.0, 380.0, 20.0]), "{cross:?}");
    assert!(rel(cross.0, tube_area() * 360.0) < MEASURED, "{cross:?} vs {}", tube_area() * 360.0);
}

#[test]
fn a_corner_on_an_earlier_frames_corner_is_free() {
    // B's corner at (0, 0) is a corner of A, where A's two tubes meet: on both tubes' end or mitre faces, inside
    // neither. It still lies in A, so it is Free: the diagonal (0, 0)…(300, 200) is fitted to A's two tubes, which
    // fill x < 20 and y < 20 round there (min x and y 20). Under Mitre A fills the whole corner square, so B's
    // other tube, (0, 0)…(0, −300), stops on A's outer face y = −20.
    for corner in ["mitre", "none"] {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": corner, "name": "A", "body_name": "A"}));
        later_frame(&mut s, 0.0, &[[[0.0, 0.0], [300.0, 200.0]], [[0.0, 0.0], [0.0, -300.0]]], 20.0, true);
        let bs = named(&mut s, "B");
        let diagonal = bs.iter().find(|b| b.3[0] > 200.0).unwrap_or_else(|| panic!("{bs:?}"));
        assert!(diagonal.2[0] >= 20.0 - 1e-6 && diagonal.2[1] >= 20.0 - 1e-6, "{corner}: {diagonal:?}");
        if corner == "mitre" {
            let down = bs.iter().find(|b| b.3[0] < 20.0).unwrap_or_else(|| panic!("{bs:?}"));
            assert!((down.3[1] + 20.0).abs() < 1e-6, "{down:?}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tubes that cross or clip in 3D are split or notched (#4003)

#[test]
fn a_pair_brace_ending_on_a_mitre_rails_middle_is_fitted_to_it() {
    // Ruling O1: a point-pair post (300, 0, 0)…(300, 0, 400) stands on the bottom rail's middle, Fit Ends off. Its
    // foot is fitted to the rail (filled, squared: z ≤ 20 there), so it runs z 20…400, A·380; the rail and the other
    // sides are the plain Mitre rectangle's.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    points(&mut s, &[("N", [300.0, 0.0, 0.0]), ("U", [300.0, 0.0, 400.0])]);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "pairs": [pair("N", "U")], "profile": tube(), "corner": "mitre", "body_name": "R"}));
    let bs = bodies(&mut s);
    let post = bs.iter().find(|b| b.3[2] > 100.0).unwrap_or_else(|| panic!("{bs:?}")).clone();
    assert_tube(&post, [280.0, -20.0, 20.0], [320.0, 20.0, 400.0], 380.0);
    assert_same_tubes(&volumes_and_boxes(&mut s, &[post.0.as_str()]), &plain_rectangle(tube(), "mitre"), "sides");
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the frame overlaps by {o} mm³: {bs:?}");
}

#[test]
fn a_sketch_post_ending_on_a_butt_sides_middle_is_fitted_to_it() {
    // Ruling O1: the post (300, 0)…(300, 200) of a Butt rectangle ends on the bottom side's middle, Fit Ends off: it
    // is fitted flat to the side's face y = 20, running y 20…200, A·180; the sides are the plain Butt rectangle's.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]}));
    run(&mut s, "sketch.line", json!({"points": [[300, 0], [300, 200]], "ids": ["p"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "butt", "names": {"p": "P"}}));
    let bs = bodies(&mut s);
    assert_tube(body_named(&bs, "P"), [280.0, 20.0, -20.0], [320.0, 200.0, 20.0], 180.0);
    assert_same_tubes(&volumes_and_boxes(&mut s, &["P"]), &plain_rectangle(tube(), "butt"), "sides");
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the frame overlaps by {o} mm³: {bs:?}");
}

/// Rail `pair1` (0, 0, 0)…(600, 0, 0) and brace `pair2` (300, −200, `z`)…(300, 200, `z`) in 40 × 40 × 3 tube, under
/// `corner`, named `T` and `T (2)`, with `more` added to the command.
fn rail_and_brace(z: f64, corner: &str, more: Value) -> Session {
    let mut s = Session::default();
    points(&mut s, &[("R0", [0.0, 0.0, 0.0]), ("R1", [600.0, 0.0, 0.0]), ("B0", [300.0, -200.0, z]), ("B1", [300.0, 200.0, z])]);
    let mut p = json!({"pairs": [pair("R0", "R1"), pair("B0", "B1")], "profile": tube(), "corner": corner, "body_name": "T"});
    for (k, v) in more.as_object().unwrap() {
        p[k] = v.clone();
    }
    run(&mut s, "frame.member", p);
    s
}

/// The body named `name`.
fn body_named<'a>(bs: &'a [Measured], name: &str) -> &'a Measured {
    bs.iter().find(|b| b.0 == name).unwrap_or_else(|| panic!("{name} in {bs:?}"))
}

/// `b` is a whole 40 tube from `lo` to `hi`, `length` long.
fn assert_tube(b: &Measured, lo: [f64; 3], hi: [f64; 3], length: f64) {
    assert!(near3(b.2, lo) && near3(b.3, hi), "{b:?}: not {lo:?}…{hi:?}");
    assert!(rel(b.1, tube_area() * length) < MEASURED, "{b:?} vs {}", tube_area() * length);
}

#[test]
fn a_point_pair_brace_crossing_a_rail_is_split() {
    // Tubes in no sketch plane are laid longest first: the rail (600) before the brace (400), which gives way. Cut by
    // the rail's filled, squared tool (y and z within ±20 over x 0…600), the brace leaves y −200…−20 and 20…200,
    // A·180 each. The piece from its drawn start (y = −200) keeps its name; the other is named after it and the rail.
    let mut s = rail_and_brace(0.0, "auto", json!({}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 3, "{bs:?}");
    assert_tube(body_named(&bs, "T"), [0.0, -20.0, -20.0], [600.0, 20.0, 20.0], 600.0);
    assert_tube(body_named(&bs, "T (2)"), [280.0, -200.0, -20.0], [320.0, -20.0, 20.0], 180.0);
    assert_tube(body_named(&bs, "T (2) · T"), [280.0, 20.0, -20.0], [320.0, 200.0, 20.0], 180.0);
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the tubes overlap by {o} mm³: {bs:?}");
}

#[test]
fn a_piece_name_pinned_to_another_piece_is_not_taken() {
    // Two braces across the rail, at x = 200 (pair2) and 400 (pair3), each split as in
    // `a_point_pair_brace_crossing_a_rail_is_split`. pair3's later piece is pinned to `T (2) · T`, the name pair2's
    // would be given: the pin holds, and pair2's piece takes the next free name.
    let mut s = Session::default();
    let at = [("R0", [0.0, 0.0, 0.0]), ("R1", [600.0, 0.0, 0.0]), ("B0", [200.0, -200.0, 0.0]), ("B1", [200.0, 200.0, 0.0])];
    points(&mut s, &at);
    points(&mut s, &[("C0", [400.0, -200.0, 0.0]), ("C1", [400.0, 200.0, 0.0])]);
    let pairs = json!([pair("R0", "R1"), pair("B0", "B1"), pair("C0", "C1")]);
    let names = json!({"pair3>pair1": "T (2) · T"});
    run(&mut s, "frame.member", json!({"pairs": pairs, "profile": tube(), "corner": "auto", "body_name": "T", "names": names}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 5, "{bs:?}");
    assert_tube(body_named(&bs, "T (2) · T"), [380.0, 20.0, -20.0], [420.0, 200.0, 20.0], 180.0);
    assert_tube(body_named(&bs, "T (2) · T (2)"), [180.0, 20.0, -20.0], [220.0, 200.0, 20.0], 180.0);
}

#[test]
fn of_two_pieces_pinned_to_one_name_the_first_keeps_it() {
    // Both braces' later pieces pinned to `Brace`: pair2's, named first, takes it; pair3's is named as if unpinned.
    let mut s = Session::default();
    let at = [("R0", [0.0, 0.0, 0.0]), ("R1", [600.0, 0.0, 0.0]), ("B0", [200.0, -200.0, 0.0]), ("B1", [200.0, 200.0, 0.0])];
    points(&mut s, &at);
    points(&mut s, &[("C0", [400.0, -200.0, 0.0]), ("C1", [400.0, 200.0, 0.0])]);
    let pairs = json!([pair("R0", "R1"), pair("B0", "B1"), pair("C0", "C1")]);
    let names = json!({"pair2>pair1": "Brace", "pair3>pair1": "Brace"});
    run(&mut s, "frame.member", json!({"pairs": pairs, "profile": tube(), "corner": "auto", "body_name": "T", "names": names}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 5, "{bs:?}");
    assert_tube(body_named(&bs, "Brace"), [180.0, 20.0, -20.0], [220.0, 200.0, 20.0], 180.0);
    assert_tube(body_named(&bs, "T (3) · T"), [380.0, 20.0, -20.0], [420.0, 200.0, 20.0], 180.0);
}

#[test]
fn remove_tubes_reply_names_the_tubes_it_changed() {
    // A mitred rectangle loses its bottom tube: the side tubes that were mitred to it are changed (square ends now), the
    // top is not, and nothing is created.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre"}));
    let fid = first_frame(&s);
    let (before, bottom) = (boxes(&mut s), line_at_y(&s, "Frame", 0.0));
    let r = remove(&mut s, json!([{"feature": fid, "line": bottom}]));
    let after = boxes(&mut s);
    let moved: Vec<&String> =
        after.iter().filter(|(n, (lo, hi))| !before.get(*n).is_some_and(|b| near3(b.0, *lo) && near3(b.1, *hi))).map(|b| b.0).collect();
    assert_eq!((after.len(), moved.len()), (3, 2), "{before:?} {after:?}");
    assert_eq!(r["created_bodies"], json!([]), "{r}");
    let mut changed: Vec<String> = serde_json::from_value(r["changed_bodies"].clone()).unwrap();
    changed.sort();
    assert_eq!(changed.iter().collect::<Vec<_>>(), moved, "{r}");
}

#[test]
fn a_clipping_tube_is_notched() {
    // The brace runs 30 above the rail: the centrelines miss by 30, less than the section's 40. The brace keeps one
    // body, its name and its box (z 10…50), losing what lies in the rail's squared tool, y −20…20 and z 10…20. Of its
    // section (40 square, outer radius 6; bore 34 square, radius 3) that is the bottom 10: the outer 40 × 10 less two
    // corners 36 − 9π, less the bore's 34 × 7 less two corners 9 − 9π/4, 150.4115, over 40 of its length: 6016.46.
    let mut s = rail_and_brace(30.0, "auto", json!({}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    assert_tube(body_named(&bs, "T"), [0.0, -20.0, -20.0], [600.0, 20.0, 20.0], 600.0);
    let brace = body_named(&bs, "T (2)");
    assert!(near3(brace.2, [280.0, -200.0, 10.0]) && near3(brace.3, [320.0, 200.0, 50.0]), "{brace:?}");
    let strip = (400.0 - 2.0 * (36.0 - 9.0 * PI)) - (34.0 * 7.0 - 2.0 * (9.0 - 9.0 * PI / 4.0));
    let want = tube_area() * 400.0 - 40.0 * strip;
    assert!(rel(brace.1, want) < MEASURED, "{brace:?} vs {want}");
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the tubes overlap by {o} mm³: {bs:?}");
}

/// The ids of 3D sketch `name`'s wires, in drawing order.
fn wire_ids(s: &Session, name: &str) -> Vec<String> {
    let id = s.doc.find_feature(name).unwrap().id;
    s.doc.sketch(id).unwrap().wires.iter().map(|w| w.id.clone()).collect()
}

#[test]
fn a_3d_sketch_line_crossing_a_sketch_tube_is_split() {
    // A 3D sketch's line along X (600) and its 3D line up Z through it (400), both in no sketch plane: the post is laid
    // second and gives way, cut by the rail's tool (y and z within ±20) into z −200…−20 and 20…200, A·180 each.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Space"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [600, 0]]}));
    run(&mut s, "sketch.line3d", json!({"points": [[300, 0, -200], [300, 0, 200]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Space", "profile": tube(), "corner": "auto", "body_name": "P"}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 3, "{bs:?}");
    assert_tube(body_named(&bs, "P"), [0.0, -20.0, -20.0], [600.0, 20.0, 20.0], 600.0);
    assert_tube(body_named(&bs, "P (2)"), [280.0, -20.0, -200.0], [320.0, 20.0, -20.0], 180.0);
    assert_tube(body_named(&bs, "P (2) · P"), [280.0, -20.0, 20.0], [320.0, 20.0, 200.0], 180.0);
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the tubes overlap by {o} mm³: {bs:?}");
}

#[test]
fn fit_ends_notches_against_an_earlier_frame() {
    // A's bottom tube (a None frame: square ends, x 0…600, y and z within ±20) and B's line (300, −100)…(300, 100) in
    // 25 square tube. B's ends are 80 from A, beyond their end zones, so Fit Ends leaves them; the overlap mid-span is
    // cut by A's tool: B keeps y −100…−20 (its name) and 20…100 (named after it and A's bottom tube), 80 of its 200
    // each, prismatic, cut square. With Fit Ends off B stays whole, overlapping A.
    let mut s = Session::default();
    earlier_frame(&mut s);
    later_frame(&mut s, 0.0, &[[[300.0, -100.0], [300.0, 100.0]]], 25.0, false);
    let whole = named(&mut s, "B");
    assert_eq!(whole.len(), 1, "{whole:?}");
    assert!((whole[0].2[1] + 100.0).abs() < 1e-6 && (whole[0].3[1] - 100.0).abs() < 1e-6, "{whole:?}");
    assert!(overlap_all(&mut s) > 1.0, "{whole:?}");
    let mut s = Session::default();
    earlier_frame(&mut s);
    later_frame(&mut s, 0.0, &[[[300.0, -100.0], [300.0, 100.0]]], 25.0, true);
    let bottom = bodies(&mut s).into_iter().find(|b| b.0.starts_with('A') && b.3[1] < 21.0).unwrap();
    let bs = named(&mut s, "B");
    assert_eq!(bs.len(), 2, "{bs:?}");
    let first = body_named(&bs, "B");
    let later = body_named(&bs, &format!("B · {}", bottom.0));
    assert!((first.2[1] + 100.0).abs() < 1e-6 && (first.3[1] + 20.0).abs() < 1e-6, "{first:?}");
    assert!((later.2[1] - 20.0).abs() < 1e-6 && (later.3[1] - 100.0).abs() < 1e-6, "{later:?}");
    for b in [first, later] {
        assert!(rel(b.1, whole[0].1 * 0.4) < 1e-6, "{b:?} vs {}", whole[0].1 * 0.4);
    }
    // A's own corners overlap (a None frame): only B against A's bottom tube counts.
    let i = run(&mut s, "inspect.interference", json!({"bodies": [first.0, later.0, bottom.0]}));
    let o: f64 = i["interferences"].as_array().map_or(0.0, |all| all.iter().map(|x| f(&x["volume_mm3"])).sum());
    assert!(o < 1e-3, "the tubes overlap by {o} mm³: {bs:?}");
}

#[test]
fn a_none_frame_keeps_overlaps() {
    let mut s = rail_and_brace(0.0, "none", json!({}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    assert_tube(body_named(&bs, "T (2)"), [280.0, -200.0, -20.0], [320.0, 200.0, 20.0], 400.0);
    assert!(overlap_all(&mut s) > 1.0, "{bs:?}");
}

#[test]
fn an_overlap_override_flips_who_gives_way() {
    let flip = json!({"corners": [{"members": ["pair1", "pair2"], "corner": "auto", "flip": true}]});
    assert_the_rail_gives_way(flip);
    // Under Mitre too: the override names no corner, and is no error.
    let mut s = rail_and_brace(0.0, "mitre", json!({"corners": [{"members": ["pair1", "pair2"], "corner": "mitre", "flip": true}]}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 3, "{bs:?}");
    assert_tube(body_named(&bs, "T (2)"), [280.0, -200.0, -20.0], [320.0, 200.0, 20.0], 400.0);
}

#[test]
fn an_override_order_picks_who_gives_way_at_an_overlap() {
    // The order alone, no Flip: the brace, first, stays whole.
    assert_the_rail_gives_way(json!({"corners": [{"members": ["pair2", "pair1"], "kind": "auto"}]}));
}

fn assert_the_rail_gives_way(corners: Value) {
    // The rail and brace of `a_point_pair_brace_crossing_a_rail_is_split`, their set flipped: the rail gives way,
    // cut by the brace's tool (x 280…320) into x 0…280 and 320…600, A·280 each; the brace stays whole.
    let mut s = rail_and_brace(0.0, "auto", corners);
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 3, "{bs:?}");
    assert_tube(body_named(&bs, "T"), [0.0, -20.0, -20.0], [280.0, 20.0, 20.0], 280.0);
    assert_tube(body_named(&bs, "T · T (2)"), [320.0, -20.0, -20.0], [600.0, 20.0, 20.0], 280.0);
    assert_tube(body_named(&bs, "T (2)"), [280.0, -200.0, -20.0], [320.0, 200.0, 20.0], 400.0);
}

#[test]
fn an_overlap_override_on_tubes_that_no_longer_overlap_fails() {
    // The brace 60 above the rail misses it: an override of the two names no corner, crossing or overlap.
    let mut s = Session::default();
    points(&mut s, &[("R0", [0.0, 0.0, 0.0]), ("R1", [600.0, 0.0, 0.0]), ("B0", [300.0, -200.0, 60.0]), ("B1", [300.0, 200.0, 60.0])]);
    let p = json!({"pairs": [pair("R0", "R1"), pair("B0", "B1")], "profile": tube(), "corner": "auto",
                   "corners": [{"members": ["pair1", "pair2"], "corner": "auto", "flip": true}]});
    let e = s.execute("frame.member", &p).map(|_| String::new()).unwrap_or_else(|e| e.to_string());
    let member = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).map(|f| f.id);
    let e = member.and_then(|m| s.model.result(m)).and_then(|r| r.error.clone()).unwrap_or(e);
    assert!(e.contains("A corner override is not at a corner of the frame"), "{e}");
}

#[test]
fn overlaps_are_the_same_whatever_the_pick_order() {
    // A 3D sketch's rail (0, 0, 0)…(600, 0, 0), a brace clipping it 30 above at x = 300 and one crossing it at x = 100:
    // the braces tie (400 each) and are laid in drawing order, never the pick order, after the rail.
    let build = |reverse: bool| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Space"}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [600, 0, 0]]}));
        run(&mut s, "sketch.line3d", json!({"points": [[300, -200, 30], [300, 200, 30]]}));
        run(&mut s, "sketch.line3d", json!({"points": [[100, -200, 0], [100, 200, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut lines = wire_ids(&s, "Space");
        if reverse {
            lines.reverse();
        }
        let names: serde_json::Map<String, Value> = lines.iter().map(|l| (l.clone(), json!(l))).collect();
        run(&mut s, "frame.member", json!({"sketch": "Space", "profile": tube(), "corner": "auto", "lines": lines, "names": names}));
        (built(&mut s), overlap_all(&mut s))
    };
    let (((drawn, drawn_faces), o), ((picked, picked_faces), _)) = (build(false), build(true));
    assert_eq!(drawn.len(), 4, "{drawn:?}");
    assert!(o < 1e-3, "the tubes overlap by {o} mm³: {drawn:?}");
    assert_eq!(drawn.keys().collect::<Vec<_>>(), picked.keys().collect::<Vec<_>>());
    for (name, (v, lo, hi)) in &drawn {
        let (pv, plo, phi) = picked[name];
        assert!(rel(pv, *v) < 1e-9 && near3(plo, *lo) && near3(phi, *hi), "{name}: drawn {drawn:?} picked {picked:?}");
    }
    assert_eq!(drawn_faces, picked_faces);
}

/// Each body as `name volume min max`, the numbers exactly as `{:?}` gives them, sorted.
fn exactly(s: &mut Session) -> Vec<String> {
    let mut out: Vec<String> = bodies(s).into_iter().map(|b| format!("{} {:?} {:?} {:?}", b.0, b.1, b.2, b.3)).collect();
    out.sort();
    out
}

/// An [`exactly`] line split into its name, its volume and its bounding box's corners: kernel updates move a volume's
/// last digits (a few parts in 1e9, #18310) and a corner's (about 1e-13 mm) without changing the shape, while the
/// names and the face names stay exact.
fn volume_apart(line: &str) -> (String, f64, Vec<f64>) {
    let Some(at) = line.find(" [") else { return (line.to_string(), 0.0, vec![]) };
    let (head, rest) = line.split_at(at);
    let corners = rest.split(['[', ']', ',']).filter_map(|v| v.trim().parse::<f64>().ok()).collect();
    match head.rsplit_once(' ').map(|(name, v)| (name, v.parse::<f64>())) {
        Some((name, Ok(v))) => (name.to_string(), v, corners),
        _ => (head.to_string(), 0.0, corners),
    }
}

/// Every body's name and sorted face names ([`built`]), as one FNV-1a digest and the number of faces: exact, and
/// short enough to record.
fn face_digest(s: &mut Session) -> String {
    let (_, faces) = built(s);
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (body, names) in &faces {
        for part in std::iter::once(body).chain(names) {
            for b in part.bytes().chain([0]) {
                h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    format!("{h:016x} {}", faces.values().map(Vec::len).sum::<usize>())
}

#[test]
fn frames_without_overlaps_are_unchanged() {
    // Built before overlaps were resolved (frame-crossings c522549e9), and recorded: an Auto X brace, a Mitre
    // cross-member with Fit Ends, two pairs mitred at a point, a later frame fitted to an earlier one, a None X
    // brace (which keeps its overlaps) and an Auto 3D sketch. Their face names too (a fitted end cut again would keep
    // its volume and box but rename its faces), as digests ([`face_digest`]) recorded at c522549e9.
    let mut designs: Vec<(&str, Session)> = Vec::new();
    let mut s = Session::default();
    x_brace_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": square_tube(), "corner": "auto", "names": {"d1": "D1", "d2": "D2"}}));
    designs.push(("auto x brace", s));
    let mut s = Session::default();
    cross_member_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "fit_ends": true}));
    designs.push(("mitre cross-member", s));
    let mut s = Session::default();
    box_frame(&mut s);
    run(&mut s, "frame.member", json!({"profile": tube(), "pairs": [top_rail(), upright()], "corner": "mitre"}));
    designs.push(("mitred pairs", s));
    let mut s = Session::default();
    earlier_frame(&mut s);
    later_frame(&mut s, 0.0, &[[[300.0, 0.0], [300.0, 400.0]]], 25.0, true);
    designs.push(("fitted to an earlier frame", s));
    let mut s = Session::default();
    x_brace_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "none"}));
    designs.push(("none x brace", s));
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tower"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 1500], [600, 0, 1500]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Tower", "profile": tube(), "corner": "auto"}));
    designs.push(("auto 3d sketch", s));
    // Recorded before #23812: the face names of designs saved then, which keep the kernel's face order.
    let got: Vec<(&str, Vec<String>, String)> =
        designs.into_iter().map(|(what, s)| (what, as_older_design(&s))).map(|(what, mut s)| (what, exactly(&mut s), face_digest(&mut s))).collect();
    let faces = [
        ("auto x brace", "244e5f6024b03c47 74"),
        ("mitre cross-member", "9f808806e6399040 90"),
        ("mitred pairs", "68889f4fe43671b7 42"),
        ("fitted to an earlier frame", "90810e5c064aefa0 90"),
        ("none x brace", "582487ac99a6847a 108"),
        ("auto 3d sketch", "d5435c6b5cc36dc5 36"),
    ];
    let want: &[(&str, &[&str])] = &[
        (
            "auto x brace",
            &[
                "D1 279714.87382276944 [19.999999999999993, 19.999999999999964, -20.0] [580.0000000000001, 380.00000000000006, 20.0]",
                "D2 130237.43691138434 [19.999999999999993, 200.00000000000003, -20.0] [299.99999999999994, 380.0, 20.0]",
                "D2 · D1 130237.43691138568 [300.0, 20.0, -20.0] [580.0, 199.99999999999997, 20.0]",
                "Rect Tube 40x40x3 (2) 159840.00000000076 [580.0, 20.0, -20.0] [620.0, 380.0, 20.0]",
                "Rect Tube 40x40x3 (3) 284160.0 [-19.999999999999773, 380.0, -20.0] [620.0, 420.0, 20.0]",
                "Rect Tube 40x40x3 (4) 159839.99999999913 [-20.0, 20.0, -20.0] [20.0, 380.0, 20.0]",
                "Rect Tube 40x40x3 284160.0 [-20.0, -20.0, -20.0] [620.0, 20.0, 20.0]",
            ],
        ),
        (
            "mitre cross-member",
            &[
                "Rect Tube 40x40x3 (2) 168329.20103018565 [580.0, -20.000000000000455, -20.0] [620.0, 419.9999999999998, 20.0]",
                "Rect Tube 40x40x3 (3) 252493.8019965837 [-20.000000000000227, 380.0, -20.0] [619.9999999999989, 420.0, 20.0]",
                "Rect Tube 40x40x3 (4) 168329.20103018687 [-20.0, -20.0, -20.0] [20.0, 420.0, 20.0]",
                "Rect Tube 40x40x3 (5) 151496.2808549591 [280.0, 20.0, -20.0] [320.0, 379.99999999999994, 20.0]",
                "Rect Tube 40x40x3 252493.80199658455 [-19.999999999999773, -20.0, -20.0] [620.0, 20.0, 20.0]",
            ],
        ),
        (
            "mitred pairs",
            &[
                "Box 96000000.0 [0.0, 0.0, 0.0] [600.0, 400.0, 400.0]",
                "Rect Tube 40x40x3 (2) 168329.2006366101 [580.0, -20.0, 0.0] [620.0, 20.0, 420.0000000000002]",
                "Rect Tube 40x40x3 252493.8017773667 [0.0, -20.0, 380.0] [619.9999999999995, 20.0, 420.0]",
            ],
        ),
        (
            "fitted to an earlier frame",
            &[
                "A (2) 168329.20145972772 [580.0, 0.0, -20.0] [620.0, 400.0, 20.0]",
                "A (3) 252493.8012062296 [0.0, 380.0, -20.0] [600.0, 420.0, 20.0]",
                "A (4) 168329.20145972774 [-20.0, 0.0, -20.0] [20.0, 400.0, 20.0]",
                "A 252493.80120622925 [0.0, -20.0, -20.0] [600.0, 20.0, 20.0]",
                "B 62531.68038144873 [287.5, 20.0, -12.5] [312.5, 380.0, 12.5]",
            ],
        ),
        (
            "none x brace",
            &[
                "Rect Tube 40x40x3 (2) 168329.20145972772 [580.0, 0.0, -20.0] [620.0, 400.0, 20.0]",
                "Rect Tube 40x40x3 (3) 252493.8012062296 [0.0, 380.0, -20.0] [600.0, 420.0, 20.0]",
                "Rect Tube 40x40x3 (4) 168329.20145972774 [-20.0, 0.0, -20.0] [20.0, 400.0, 20.0]",
                "Rect Tube 40x40x3 (5) 303459.78309394524 [-11.094003924504584, -16.641005886756876, -20.0] [611.0940039245046, 416.6410058867569, 20.0]",
                "Rect Tube 40x40x3 (6) 303459.783093863 [-11.094003924504582, -16.641005886756886, -20.00000000000002] [611.0940039245046, 416.6410058867569, 20.0]",
                "Rect Tube 40x40x3 252493.80120622925 [0.0, -20.0, -20.0] [600.0, 20.0, 20.0]",
            ],
        ),
        (
            "auto 3d sketch",
            &[
                "Rect Tube 40x40x3 (2) 252493.80179954885 [-19.999999999999773, -20.0, 1480.0] [600.0, 20.0, 1520.0]",
                "Rect Tube 40x40x3 631234.5013588069 [-20.0, -20.0, 0.0] [20.0, 20.0, 1520.0]",
            ],
        ),
    ];
    assert_eq!(got.len(), want.len(), "{got:#?}");
    for (((what, g, digest), (w_what, w)), (f_what, f)) in got.iter().zip(want).zip(faces) {
        assert_eq!((what, what), (w_what, &f_what));
        let (g, w): (Vec<_>, Vec<_>) = (g.iter().map(|l| volume_apart(l)).collect(), w.iter().map(|l| volume_apart(l)).collect());
        assert_eq!(g.iter().map(|l| &l.0).collect::<Vec<_>>(), w.iter().map(|l| &l.0).collect::<Vec<_>>(), "{what}");
        for (a, b) in g.iter().zip(&w) {
            assert!(rel(a.1, b.1) < 1e-8, "{what}: {} volume {} vs {}", a.0, a.1, b.1);
            assert!(a.2.len() == b.2.len() && a.2.iter().zip(&b.2).all(|(x, y)| (x - y).abs() < 1e-9), "{what}: {} box {:?} vs {:?}", a.0, a.2, b.2);
        }
        assert_eq!(digest, f, "{what}: face names");
    }
}

/// The id of the session's first Frame Member.
fn first_frame(s: &Session) -> u64 {
    s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id
}

/// The member of Frame Member `fid` whose body is `body`, as the context menu and End Cap find it.
fn member_of(s: &Session, fid: u64, body: &str) -> Option<String> {
    solidcraft_doc::frame::member_of_body(&s.doc, &s.model.state(), s.doc.feature(fid).unwrap(), body).unwrap()
}

#[test]
fn removing_an_overlap_piece_removes_its_line() {
    // The brace split by the rail (`a_point_pair_brace_crossing_a_rail_is_split`): its later piece `T (2) · T` is the
    // brace's piece past the rail, `pair2>pair1`. Remove Tube on it takes the whole brace out, and the rail stays whole.
    let mut s = rail_and_brace(0.0, "auto", json!({}));
    let fid = first_frame(&s);
    assert_eq!(member_of(&s, fid, "T (2) · T").as_deref(), Some("pair2>pair1"));
    remove(&mut s, json!([{"feature": fid, "line": "pair2>pair1"}]));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 1, "{bs:?}");
    assert_tube(body_named(&bs, "T"), [0.0, -20.0, -20.0], [600.0, 20.0, 20.0], 600.0);
    // The same for a sketch's lines: the 3D sketch's post split by its rail.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Space"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [600, 0]]}));
    run(&mut s, "sketch.line3d", json!({"points": [[300, 0, -200], [300, 0, 200]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Space", "profile": tube(), "corner": "auto", "body_name": "P"}));
    let fid = first_frame(&s);
    let piece = member_of(&s, fid, "P (2) · P").unwrap();
    let post = member_of(&s, fid, "P (2)").unwrap();
    assert!(piece.starts_with(&format!("{post}>")), "{piece} {post}");
    remove(&mut s, json!([{"feature": fid, "line": piece}]));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 1, "{bs:?}");
    assert_tube(body_named(&bs, "P"), [0.0, -20.0, -20.0], [600.0, 20.0, 20.0], 600.0);
}

#[test]
fn an_end_cap_on_an_overlap_pieces_cut_end_is_refused() {
    // The brace's later piece `T (2) · T` runs from its cut at the rail's face y = 20 to its line's end y = 200: End Cap
    // goes on that end (40 × 40, 6 past it) and refuses its cut end, as it does the first piece's cut end y = −20.
    let mut s = rail_and_brace(0.0, "auto", json!({}));
    let top = face_pick(&s, "T (2) · T", [318.5, 200.0, 0.0], [0.0, 1.0, 0.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6}));
    let cap = measured(&mut s, "T (2) · T End Cap");
    assert!(near3(cap.2, [280.0, 200.0, -20.0]) && near3(cap.3, [320.0, 206.0, 20.0]), "{cap:?}");
    for (body, y, n) in [("T (2) · T", 20.0, -1.0), ("T (2)", -20.0, 1.0)] {
        let cut = face_pick(&s, body, [318.5, y, 0.0], [0.0, n, 0.0]);
        let e = s.execute("frame.end_cap", &json!({"faces": [cut], "thickness": 6})).unwrap_err().to_string();
        assert!(e.contains("not an open end"), "{body}: {e}");
    }
}

#[test]
fn an_overlap_piece_rename_is_kept() {
    // Renamed, the brace's later piece is pinned under its piece id `pair2>pair1`, not by position: it keeps its name
    // when the rail it was named after is renamed, and through an edit of the feature.
    let mut s = rail_and_brace(0.0, "auto", json!({}));
    let fid = first_frame(&s);
    run(&mut s, "body.rename", json!({"body": "T (2) · T", "name": "Upper brace"}));
    let names = pinned_names(&s, &json!(fid));
    assert_eq!(names.get("pair2>pair1").map(String::as_str), Some("Upper brace"), "{names:?}");
    assert!(s.doc.feature(fid).unwrap().body_names.is_empty());
    run(&mut s, "body.rename", json!({"body": "T", "name": "Rail"}));
    let solidcraft_doc::FeatureKind::FrameMember { pairs, .. } = member_kind(&s, &json!(fid)) else { panic!() };
    let bigger = json!({"kind": "rect_tube", "width": 50, "height": 50, "wall": 3});
    let params = json!({"pairs": pairs, "profile": bigger, "corner": "auto", "body_name": "T"});
    run(&mut s, "timeline.redefine", json!({"feature": fid, "command": "frame.member", "params": params}));
    let mut made: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    made.sort();
    assert_eq!(made, ["Rail", "T (2)", "Upper brace"]);
    assert_eq!(member_of(&s, fid, "Upper brace").as_deref(), Some("pair2>pair1"));
}

#[test]
fn an_overlap_piece_cut_by_an_earlier_tube_keeps_its_pin_when_that_tube_is_renamed() {
    // B's line, split by A's bottom tube under Fit Ends (`fit_ends_notches_against_an_earlier_frame`): its later piece's
    // id names that tube by its feature and member (ruling O4), not its body name, so renaming the tube keeps the
    // piece's id and the name pinned under it.
    let mut s = Session::default();
    earlier_frame(&mut s);
    later_frame(&mut s, 0.0, &[[[300.0, -100.0], [300.0, 100.0]]], 25.0, true);
    let a = first_frame(&s);
    let b = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    let bottom = bodies(&mut s).into_iter().find(|x| x.0.starts_with('A') && x.3[1] < 21.0).unwrap().0;
    let piece = format!("B · {bottom}");
    let id = member_of(&s, b, &piece).unwrap();
    assert!(id.contains(&format!(">{a}:")), "{id}");
    run(&mut s, "body.rename", json!({"body": piece, "name": "Upper B"}));
    run(&mut s, "body.rename", json!({"body": bottom, "name": "Base"}));
    let made: Vec<String> = bodies(&mut s).into_iter().map(|x| x.0).collect();
    assert!(made.contains(&"Upper B".to_string()) && !made.contains(&"B · Base".to_string()), "{made:?}");
    assert_eq!(pinned_names(&s, &json!(b)).get(&id).map(String::as_str), Some("Upper B"));
    assert_eq!(member_of(&s, b, "Upper B"), Some(id));
}

#[test]
fn an_overlap_piece_with_a_numbered_name_is_found() {
    // A body already called `T (2) · T`: the brace's later piece is numbered `T (2) · T (2)`. It is still the piece
    // `pair2>pair1` (ruling O5), and Remove Tube on it takes the brace out.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [2000, 2000, 2000], "length": 10, "width": 10, "height": 10, "body_name": "T (2) · T"}));
    points(&mut s, &[("R0", [0.0, 0.0, 0.0]), ("R1", [600.0, 0.0, 0.0]), ("B0", [300.0, -200.0, 0.0]), ("B1", [300.0, 200.0, 0.0])]);
    run(&mut s, "frame.member", json!({"pairs": [pair("R0", "R1"), pair("B0", "B1")], "profile": tube(), "corner": "auto", "body_name": "T"}));
    let fid = first_frame(&s);
    assert!(bodies(&mut s).iter().any(|b| b.0 == "T (2) · T (2)"));
    assert_eq!(member_of(&s, fid, "T (2) · T (2)").as_deref(), Some("pair2>pair1"));
    remove(&mut s, json!([{"feature": fid, "line": "pair2>pair1"}]));
    let mut made: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    made.sort();
    assert_eq!(made, ["T", "T (2) · T"]);
}

#[test]
fn an_overlap_piece_of_a_line_with_no_pin_is_found() {
    // The brace's pin taken away (a frame pinned before its brace was): it is named `T (2)` from the base name, and its
    // later piece `T (2) · T` is still the piece `pair2>pair1`.
    let mut s = rail_and_brace(0.0, "auto", json!({}));
    let fid = first_frame(&s);
    change_pins(&mut s, &json!(fid), |names| {
        names.remove("pair2");
    });
    s.refresh();
    assert!(bodies(&mut s).iter().any(|b| b.0 == "T (2) · T"));
    assert_eq!(member_of(&s, fid, "T (2) · T").as_deref(), Some("pair2>pair1"));
}

/// The sharp 200 × 90 channel (web 7, flanges 14) of the turned-rail tests.
fn rail_channel() -> Value {
    json!({"kind": "channel", "height": 200, "width": 90, "web": 7, "flange": 14, "root_radius": 0})
}

/// Frame Member `Rails` on the line (0, 0)…(600, 0) of the sketch `Rail path`: [`rail_channel`] with its top right on
/// the line, so the rail `Rail` lies in y −90…0, z −200…0, its web at y −90…−83 and its open side at y = 0. `more`
/// joins the command's parameters.
fn channel_rail(s: &mut Session, more: Value) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Rail path"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [600, 0]], "ids": ["rail"]}));
    run(s, "sketch.finish", json!({}));
    let mut p = json!({"sketch": "Rail path", "profile": rail_channel(), "anchor": "top_right", "name": "Rails", "body_name": "Rail"});
    if let (Some(p), Value::Object(more)) = (p.as_object_mut(), more) {
        p.extend(more);
    }
    run(s, "frame.member", p);
}

/// The rail's top face, as the view picks it.
fn rail_top(s: &mut Session) -> Value {
    let rail = measured(s, "Rail");
    face_pick(s, "Rail", [450.0, (rail.2[1] + rail.3[1]) / 2.0, rail.3[2]], [0.0, 0.0, 1.0])
}

/// Frame Member `B`, Butt with Fit Ends, in a 177.8 × 101.2 I-beam with its top right on the line (300, 400)…(300, −90):
/// the line ends flush with the rail's far side, y = −90. The bodies whose names start with `B`.
fn beam_to_rail(s: &mut Session) -> Vec<Measured> {
    beam_to_rail_ending(s, -90.0)
}

/// [`beam_to_rail`] with the line ending at y = `end`.
fn beam_to_rail_ending(s: &mut Session, end: f64) -> Vec<Measured> {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Later"}));
    run(s, "sketch.line", json!({"points": [[300.0, 400.0], [300.0, end]]}));
    run(s, "sketch.finish", json!({}));
    let beam = json!({"kind": "i_beam", "height": 177.8, "width": 101.2, "web": 4.8, "flange": 7.9, "root_radius": 0});
    run(s, "frame.member", json!({"sketch": "Later", "profile": beam, "anchor": "top_right", "corner": "butt", "fit_ends": true, "body_name": "B"}));
    named(s, "B")
}

/// The one body of B, running y `lo`…400.
fn assert_one_beam_from(bs: &[Measured], lo: f64) {
    assert_eq!(bs.len(), 1, "one beam, nothing past the rail: {bs:?}");
    let b = &bs[0];
    assert!((b.2[1] - lo).abs() < 1e-6 && (b.3[1] - 400.0).abs() < 1e-6, "B runs y {}…{}, not {lo}…400: {b:?}", b.2[1], b.3[1]);
}

/// An I-beam fitted to a channel rail that a Rotate step turned half round: the rail's web now faces the beam, at
/// y −7…0, and its open side the other way. The beam's end stops on the web's back, y = 0, as one body; it used to run
/// on through the web and out past the rail's far side as a second piece (`B · Rail`). Unturned, the open side faces
/// the beam, which runs into it to the web, y = −83.
#[test]
fn a_later_end_fits_to_an_earlier_member_turned_by_a_rotate_step() {
    let mut s = Session::default();
    channel_rail(&mut s, json!({}));
    assert_one_beam_from(&beam_to_rail(&mut s), -83.0);

    let mut s = Session::default();
    channel_rail(&mut s, json!({}));
    let top = rail_top(&mut s);
    run(&mut s, "frame.rotate_member", json!({"face": top, "angle": "180 deg"}));
    let rail = measured(&mut s, "Rail");
    // Turned about its centre, the rail keeps its place; its web moves to y −7…0 (its centre of mass with it).
    assert!(near3(rail.2, [0.0, -90.0, -200.0]) && near3(rail.3, [600.0, 0.0, 0.0]) && rail.4[1] > -45.0, "{rail:?}");
    assert_one_beam_from(&beam_to_rail(&mut s), 0.0);
}

/// A beam fitted to the channel rail, turned half round (web towards the beam, y −7…0) or not (open side towards it,
/// web at y −90…−83), with its line ending flush with the rail's far side (y −90), within the frame's tolerance
/// (`CORNER_TOL`, 1 µm) past it, 10 mm short of it or 10 mm past it: nothing of it is built past its line's end but into
/// the face it is fitted to.
/// - Flush, within tolerance or short, the end lies in the rail and is fitted to it, one body: on the turned web's back
///   (y 0), or into the open side to the web (y −83, 3 mm past a line ending 10 mm short: an open section's fitted end
///   is built on to the face it meets).
/// - 10 mm past, the rail crosses the beam short of its end (#4003's crossing rule): the beam is cut where it meets the
///   rail and keeps what lies beyond as a piece of its own, down to its line's end and no further (it used to be built
///   on some 219 mm past it). Unturned, that is the 10 mm stub past the web, y −100…−90. Turned, it is everything from
///   the web down, y −100…−7: the 83 mm in the channel's open side and the 10 mm past it.
#[test]
fn a_fitted_beam_never_runs_past_its_line_end_or_the_face_it_meets() {
    for (turned, end, from, stub) in [
        (true, -90.0, 0.0, None),
        (true, -90.0005, 0.0, None),
        (true, -80.0, 0.0, None),
        (true, -100.0, 0.0, Some(-7.0)),
        (false, -90.0, -83.0, None),
        (false, -90.0005, -83.0, None),
        (false, -80.0, -83.0, None),
        (false, -100.0, -83.0, Some(-90.0)),
    ] {
        // As far as any of it may run: its line's end, or the web it is fitted into.
        let lowest = f64::min(end, from);
        let mut s = Session::default();
        channel_rail(&mut s, json!({}));
        if turned {
            let top = rail_top(&mut s);
            run(&mut s, "frame.rotate_member", json!({"face": top, "angle": "180 deg"}));
        }
        let bs = beam_to_rail_ending(&mut s, end);
        let case = format!("turned {turned}, line ending at y = {end}: {bs:?}");
        assert!(bs.iter().all(|b| b.2[1] >= lowest - 1e-6), "nothing past y = {lowest}; {case}");
        let b = bs.iter().find(|b| b.0 == "B").unwrap_or_else(|| panic!("{case}"));
        assert!((b.2[1] - from).abs() < 1e-6 && (b.3[1] - 400.0).abs() < 1e-6, "B runs y {from}…400; {case}");
        match stub {
            None => assert_eq!(bs.len(), 1, "{case}"),
            Some(top) => {
                let piece = bs.iter().find(|p| p.0 != "B");
                let pinned = piece.is_some_and(|p| (p.2[1] - end).abs() < 1e-6 && (p.3[1] - top).abs() < 1e-6);
                assert!(bs.len() == 2 && pinned, "the piece past the rail runs y {end}…{top}; {case}");
            }
        }
    }
}

/// A later member's line ending on an earlier closed tube's far face (a rail drawn to its far edge): the end lies in the
/// tube and is fitted to its near side, one body; it used to be taken for a crossing short of the end and run on
/// through, leaving a piece in the tube's bore. A 40 square tube rail (y −20…20): the 25 tube stops at y = 20. A 40
/// round tube rail: the end is cut to the tube's round, its corners (z ±12.5) at y = √(20² − 12.5²).
#[test]
fn a_line_ending_on_a_closed_tubes_far_face_is_fitted_to_its_near_side() {
    for (rail, lo) in [
        (json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 0}), 20.0),
        (json!({"kind": "round_tube", "diameter": 40, "wall": 3}), (20.0f64 * 20.0 - 12.5 * 12.5).sqrt()),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail path"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [600, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "frame.member", json!({"sketch": "Rail path", "profile": rail, "anchor": "center", "body_name": "Rail"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Later"}));
        run(&mut s, "sketch.line", json!({"points": [[300, 400], [300, -20]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "frame.member", json!({"sketch": "Later", "profile": square_of(25.0), "corner": "butt", "fit_ends": true, "body_name": "B"}));
        let bs = named(&mut s, "B");
        assert_eq!(bs.len(), 1, "{} rail: {bs:?}", rail["kind"]);
        assert!((bs[0].2[1] - lo).abs() < 1e-6 && (bs[0].3[1] - 400.0).abs() < 1e-6, "{} rail: B from y {lo}: {bs:?}", rail["kind"]);
    }
}

/// A rail turned by its own turn (`turns`) is the rail a Rotate step turns, and what is fitted to it meets it turned.
/// A Rotate step's turn adds to its own.
#[test]
fn a_members_own_turn_turns_it_as_a_rotate_step_does() {
    let mut own = Session::default();
    channel_rail(&mut own, json!({"turns": {"rail": 180}}));
    let mut rotated = Session::default();
    channel_rail(&mut rotated, json!({}));
    let top = rail_top(&mut rotated);
    run(&mut rotated, "frame.rotate_member", json!({"face": top, "angle": "180 deg"}));
    let (a, b) = (measured(&mut own, "Rail"), measured(&mut rotated, "Rail"));
    assert!(near3(a.2, b.2) && near3(a.3, b.3) && near3(a.4, b.4) && rel(a.1, b.1) < 1e-9, "{a:?} vs {b:?}");
    assert_one_beam_from(&beam_to_rail(&mut own), 0.0);
    // A quarter turn lays the channel's height across, about the centre of its box, (y, z) = (−45, −100): it lies in
    // y −145…55, z −145…−55. A Rotate step's quarter turn on top of it makes the half turn.
    let mut s = Session::default();
    channel_rail(&mut s, json!({"turns": {"rail": 90}}));
    let r = measured(&mut s, "Rail");
    assert!(near3(r.2, [0.0, -145.0, -145.0]) && near3(r.3, [600.0, 55.0, -55.0]), "{r:?}");
    // Its flange's outer side, at y = 55, faces +Y now.
    let side = face_pick(&s, "Rail", [450.0, 55.0, -100.0], [0.0, 1.0, 0.0]);
    run(&mut s, "frame.rotate_member", json!({"face": side, "angle": "90 deg"}));
    let r = measured(&mut s, "Rail");
    assert!(near3(r.2, a.2) && near3(r.3, a.3) && near3(r.4, a.4), "{r:?} vs {a:?}");
}

/// Two channels of one frame meeting at a Butt corner (lines (0, 0)…(600, 0) and (600, 0)…(600, 400), centred on
/// them): the longer, along X, runs through and the other butts against its side. Unturned, the through channel lies in
/// y −45…45, so the butting one runs y 45…400; turned a quarter by its own turn, it lies in y −100…100, and the
/// butting one stops on its turned side, y 100…400. The turn is saved with the feature and comes back through save
/// and open; a turn of 0 is not saved.
#[test]
fn a_butt_meets_a_member_turned_by_its_own_turn() {
    let laid = |turns: Value| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ell"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [600, 0]], "ids": ["long"]}));
        run(&mut s, "sketch.line", json!({"points": [[600, 0], [600, 400]], "ids": ["short"]}));
        run(&mut s, "sketch.finish", json!({}));
        let p = json!({"sketch": "Ell", "profile": rail_channel(), "anchor": "center", "corner": "butt", "turns": turns,
            "names": {"long": "Long", "short": "Short"}});
        run(&mut s, "frame.member", p);
        s
    };
    let mut flat = laid(json!({"long": 0}));
    let short = measured(&mut flat, "Short");
    assert!((short.2[1] - 45.0).abs() < 1e-6 && (short.3[1] - 400.0).abs() < 1e-6, "{short:?}");
    let text = flat.doc.to_json();
    assert!(!text.contains("\"turns\""), "no turn, nothing saved: {text}");

    let mut turned = laid(json!({"long": 90}));
    let long = measured(&mut turned, "Long");
    assert!((long.2[1] + 100.0).abs() < 1e-6 && (long.3[1] - 100.0).abs() < 1e-6, "{long:?}");
    let short = measured(&mut turned, "Short");
    assert!((short.2[1] - 100.0).abs() < 1e-6 && (short.3[1] - 400.0).abs() < 1e-6, "{short:?}");

    // Saved and opened again, the turn and the members are as they were.
    let doc = solidcraft_doc::Document::from_json(&turned.doc.to_json()).unwrap();
    let saved = doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::FrameMember { turns, .. } => Some(turns.clone()),
        _ => None,
    });
    assert_eq!(saved, Some([("long".to_string(), 90.0)].into()));
    let mut reopened = Session::default();
    *reopened.doc_mut() = doc;
    reopened.refresh();
    let short = measured(&mut reopened, "Short");
    assert!((short.2[1] - 100.0).abs() < 1e-6 && (short.3[1] - 400.0).abs() < 1e-6, "{short:?}");
}

/// A design file whose Frame Member turns an arc (which the command refuses) fails that feature, saying why.
#[test]
fn a_design_file_turning_an_arc_member_fails_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bend"}));
    let arc = run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "end": [100, 0], "through": [50, 30]}));
    let arc = arc["created"]["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Bend", "lines": [arc.clone()], "profile": square_tube()}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let features = saved["features"].as_array_mut().unwrap();
    let frame = features.iter_mut().find(|f| f["type"] == "frame_member").unwrap();
    let mut turns = serde_json::Map::new();
    turns.insert(arc, json!(90.0));
    frame["turns"] = Value::Object(turns);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let fid = reopened.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    let failing = reopened.model.result(fid).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(failing.contains("not supported yet: rotation on curved frame members"), "{failing}");
}

#[test]
fn frame_member_refuses_a_bad_turn() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [600, 0]], "ids": ["rail"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bend"}));
    let arc = run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "end": [100, 0], "through": [50, 30]}));
    let arc = arc["created"]["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let mut turns = serde_json::Map::new();
    turns.insert(arc.clone(), json!(90));
    let e = s.execute("frame.member", &json!({"sketch": "Bend", "lines": [arc], "profile": rail_channel(), "turns": turns})).unwrap_err().to_string();
    assert!(e.contains("not supported yet: rotation on curved frame members"), "{e}");
    let path = chassis_path(&mut s);
    let p = json!({"sketch": "Chassis", "lines": path, "continuous": true, "profile": rail_channel(), "turns": {"$path": 90}});
    let e = s.execute("frame.member", &p).unwrap_err().to_string();
    assert!(e.contains("not supported yet: rotation on curved frame members"), "{e}");
    for (turns, why) in [
        (json!({"other": 90}), "not a line or pair"),
        (json!({"rail": "ninety"}), "number of degrees"),
        (json!({"rail": 1e9}), "number of degrees"),
        (json!([90]), "must map"),
    ] {
        let p = json!({"sketch": "Rail path", "profile": rail_channel(), "turns": turns});
        let e = s.execute("frame.member", &p).unwrap_err().to_string();
        assert!(e.contains(why), "{turns}: {e}");
    }
}

#[test]
fn fit_ends_fits_a_later_frame_to_an_earlier_short_end_piece() {
    // The rail at y = −120 cuts the brace (300, −200)…(300, 200) in its first quarter: its short piece `T (2)` runs
    // y −200…−140 and holds none of the brace's quarter points. A later Fit Ends tube y = −170, x 200…400, 25 square,
    // crosses it mid-span and is split by its tool, x 200…280 and 320…400, overlapping nothing.
    let mut s = Session::default();
    points(&mut s, &[("R0", [0.0, -120.0, 0.0]), ("R1", [600.0, -120.0, 0.0]), ("B0", [300.0, -200.0, 0.0]), ("B1", [300.0, 200.0, 0.0])]);
    run(&mut s, "frame.member", json!({"pairs": [pair("R0", "R1"), pair("B0", "B1")], "profile": tube(), "corner": "auto", "body_name": "T"}));
    let short = measured(&mut s, "T (2)");
    assert!((short.2[1] + 200.0).abs() < 1e-6 && (short.3[1] + 140.0).abs() < 1e-6, "{short:?}");
    later_frame(&mut s, 0.0, &[[[200.0, -170.0], [400.0, -170.0]]], 25.0, true);
    let bs = named(&mut s, "B");
    assert_eq!(bs.len(), 2, "{bs:?}");
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the tubes overlap by {o} mm³: {bs:?}");
}

#[test]
fn an_auto_stem_ending_on_a_pair_tubes_middle_leaves_it_whole() {
    // Ruling O2: a sketch line (300, 200)…(300, 0) ends on the middle of a point-pair rail (0, 0, 0)…(600, 0, 0). Auto's
    // plan doesn't fit that end, so the two touch end on middle as they always did: the rail, laid after the sketch's
    // tube, is not notched by it and stays one whole A·600 tube.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.line", json!({"points": [[300, 200], [300, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    points(&mut s, &[("R0", [0.0, 0.0, 0.0]), ("R1", [600.0, 0.0, 0.0])]);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "pairs": [pair("R0", "R1")], "profile": tube(), "corner": "auto", "body_name": "T"}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    let rail = bs.iter().find(|b| b.3[0] - b.2[0] > 500.0).unwrap_or_else(|| panic!("no rail in {bs:?}"));
    assert_tube(rail, [0.0, -20.0, -20.0], [600.0, 20.0, 20.0], 600.0);
}

#[test]
fn fit_ends_fits_a_later_frame_to_an_earlier_frames_overlap_pieces() {
    // The brace split by the rail (`a_point_pair_brace_crossing_a_rail_is_split`): `T (2)` y −200…−20 and `T (2) · T`
    // y 20…200, x 280…320. A later Fit Ends frame's lines y = ∓110, x 200…400, in 25 square tube, cross one piece each
    // mid-span: each is split by that piece's tool, x 200…280 and 320…400, 80 of its 200 each, and overlaps nothing.
    let mut s = rail_and_brace(0.0, "auto", json!({}));
    later_frame(&mut s, 0.0, &[[[200.0, -110.0], [400.0, -110.0]], [[200.0, 110.0], [400.0, 110.0]]], 25.0, true);
    let bs = named(&mut s, "B");
    assert_eq!(bs.len(), 4, "{bs:?}");
    for b in &bs {
        let (lo, hi) = (b.2[0], b.3[0]);
        let cut = ((lo - 200.0).abs() < 1e-6 && (hi - 280.0).abs() < 1e-6) || ((lo - 320.0).abs() < 1e-6 && (hi - 400.0).abs() < 1e-6);
        assert!(cut && rel(b.1, bs[0].1) < 1e-6, "{b:?}: {bs:?}");
    }
    assert!(bs.iter().any(|b| b.0.ends_with(" · T (2) · T")), "{bs:?}");
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the tubes overlap by {o} mm³: {bs:?}");
}

#[test]
fn a_corner_override_at_the_far_end_of_a_crossed_line_is_kept() {
    // Overrides name lines (crossings, "Decided after the builder check" 2). An open U on a Mitre frame, l (0, 400)…(0, 0),
    // b (0, 0)…(600, 0) and r (600, 0)…(600, 400), and a rail x (200, −300)…(200, 400), the longest, laid first: b is
    // cut at x = 200, and its far piece `b>x` meets r. A Butt override of b and r butts that corner: b (600, by its
    // line) runs through to r's outer face, x = 620, and R stops on its top face, y = 20. Mitred, R reaches y = −20.
    let build = |corners: Value| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lines"}));
        for (id, points) in [("l", [[0, 400], [0, 0]]), ("b", [[0, 0], [600, 0]]), ("r", [[600, 0], [600, 400]]), ("x", [[200, -300], [200, 400]])] {
            run(&mut s, "sketch.line", json!({"points": points, "ids": [id]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let names = json!({"l": "L", "b": "B", "r": "R", "x": "X"});
        run(&mut s, "frame.member", json!({"sketch": "Lines", "profile": square_tube(), "corner": "mitre", "names": names, "corners": corners}));
        s
    };
    let mut s = build(json!([]));
    assert!((measured(&mut s, "R").2[1] + 20.0).abs() < 1e-6, "{:?}", bodies(&mut s));
    let mut s = build(json!([{"members": ["b", "r"], "corner": "butt"}]));
    let (r, far) = (measured(&mut s, "R"), measured(&mut s, "B · X"));
    assert!(near3(r.2, [580.0, 20.0, -20.0]) && near3(r.3, [620.0, 400.0, 20.0]), "{r:?}");
    assert!((far.3[0] - 620.0).abs() < 1e-6, "{far:?}");
}

#[test]
fn an_overlap_pieces_id_names_its_cutters_line() {
    // Crossings rule 5, for overlaps too: rail r (0, 0)…(600, 0) is cut at x = 100 by c (100, −400)…(100, 400), longer
    // and laid first, and a pair brace P (300, −200, 0)…(300, 200, 0) crosses r's piece past c. P's later piece is
    // `pair1>r`, named `P · R`, after r's line, not its piece: a line d (200, −400)…(200, 400) crossing r too, so that
    // P is now cut by r's piece past d, leaves that id and name as they were.
    for with_d in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lines"}));
        let mut lines = vec![("r", [[0, 0], [600, 0]]), ("c", [[100, -400], [100, 400]])];
        if with_d {
            lines.push(("d", [[200, -400], [200, 400]]));
        }
        for (id, points) in lines {
            run(&mut s, "sketch.line", json!({"points": points, "ids": [id]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        points(&mut s, &[("P0", [300.0, -200.0, 0.0]), ("P1", [300.0, 200.0, 0.0])]);
        let names = json!({"r": "R", "c": "C", "d": "D", "pair1": "P"});
        run(
            &mut s,
            "frame.member",
            json!({"sketch": "Lines", "pairs": [pair("P0", "P1")], "profile": square_tube(), "corner": "mitre", "names": names}),
        );
        let fid = first_frame(&s);
        let made: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
        assert!(made.contains(&"P · R".to_string()), "{with_d}: {made:?}");
        assert_eq!(member_of(&s, fid, "P · R").as_deref(), Some("pair1>r"), "{with_d}");
    }
}

#[test]
fn a_tube_cut_in_three_by_one_other_keeps_its_pins() {
    // An earlier I-beam rail along X (100 high in Z, flanges 50 wide in Y) and a later Fit Ends brace, 10 square,
    // upright at y = 15, through both flanges beside the web: three pieces, z −100…−50, −42…42 and 50…100. Its two later
    // pieces have one id, `pair1>…`; the second is passed over, not the whole frame unpinned (#4003 final review I2).
    let mut s = Session::default();
    points(&mut s, &[("R0", [0.0, 0.0, 0.0]), ("R1", [600.0, 0.0, 0.0]), ("B0", [300.0, 15.0, -100.0]), ("B1", [300.0, 15.0, 100.0])]);
    let beam = json!({"kind": "i_beam", "height": 100, "width": 50, "web": 6, "flange": 8, "root_radius": 0});
    run(&mut s, "frame.member", json!({"pairs": [pair("R0", "R1")], "profile": beam, "body_name": "Rail"}));
    run(
        &mut s,
        "frame.member",
        json!({"pairs": [pair("B0", "B1")], "profile": square_of(10.0), "corner": "auto", "fit_ends": true, "body_name": "B"}),
    );
    let mut made: Vec<String> = named(&mut s, "B").into_iter().map(|b| b.0).collect();
    made.sort();
    assert_eq!(made, ["B", "B · Rail", "B · Rail (2)"]);
    let b = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    let pins = crate::cmd::browser::member_pins(&s, b).expect("pinned");
    assert_eq!(pins.get("pair1").map(String::as_str), Some("B"), "{pins:?}");
    assert_eq!(pins.values().filter(|n| n.starts_with("B · Rail")).count(), 1, "{pins:?}");
}

#[test]
fn member_pins_pass_over_a_body_they_cant_place() {
    // The brace split by the rail, its pieces pinned. Pins that no longer agree with the bodies made (the brace's
    // changed, not yet built): `Brace` is found for no member and keeps its name unpinned, and the rest stay pinned.
    let names = json!({"names": {"pair1": "Rail", "pair2": "Brace", "pair2>pair1": "Upper"}});
    let mut s = rail_and_brace(0.0, "auto", names);
    let fid = first_frame(&s);
    change_pins(&mut s, &json!(fid), |names| {
        names.insert("pair2".into(), "Other".into());
    });
    let pins = crate::cmd::browser::member_pins(&s, fid).expect("pinned");
    let want: std::collections::BTreeMap<String, String> =
        [("pair1", "Rail"), ("pair2", "Other"), ("pair2>pair1", "Upper")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    assert_eq!(pins, want);
}

#[test]
fn member_pins_pair_by_name_when_a_piece_evens_the_count() {
    // Ruling O5 (M1): a stub s (300, −10)…(300, 200) crosses the rail a (0, 0)…(600, 0) inside its tube, so its first
    // piece is dropped (C4) and `s>a` kept, and a pair brace (450, ∓200, 0) crossing a is split by it: four members
    // (a, s, s>a, pair1) and four bodies, one of them the overlap piece `pair1>a`. Pins pair them by name, never by
    // position.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lines"}));
    for (id, points) in [("a", [[0, 0], [600, 0]]), ("s", [[300, -10], [300, 200]])] {
        run(&mut s, "sketch.line", json!({"points": points, "ids": [id]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    points(&mut s, &[("P0", [450.0, -200.0, 0.0]), ("P1", [450.0, 200.0, 0.0])]);
    let names = json!({"a": "A", "s": "S", "pair1": "P"});
    run(&mut s, "frame.member", json!({"sketch": "Lines", "pairs": [pair("P0", "P1")], "profile": square_tube(), "corner": "auto", "names": names}));
    let fid = first_frame(&s);
    let mut made: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
    made.sort();
    assert_eq!(made, ["A", "P", "P · A", "S · A"]);
    let lines = solidcraft_doc::frame::member_line_ids(&s.model.state(), &s.doc.feature(fid).unwrap().kind).unwrap();
    assert_eq!(lines, ["a", "s", "s>a", "pair1"]);
    let pins = crate::cmd::browser::member_pins(&s, fid).expect("pinned");
    for (id, name) in [("a", "A"), ("s>a", "S · A"), ("pair1", "P"), ("pair1>a", "P · A")] {
        assert_eq!(pins.get(id).map(String::as_str), Some(name), "{pins:?}");
    }
}

#[test]
fn a_join_after_a_frame_leaves_its_members_found() {
    // Two None frames named `T`: A's crossing pairs `T` and `T (2)`, then B's pairs `T (3)` and `T (4)`, unpinned (a
    // frame saved before names were pinned). A later join takes `T (2)` into `T`, freeing its name: B's bodies are still
    // its members in their order, as named when B was built (#4003 final review (a)).
    let mut s = Session::default();
    points(&mut s, &[("A0", [0.0, 0.0, 0.0]), ("A1", [600.0, 0.0, 0.0]), ("A2", [300.0, -200.0, 0.0]), ("A3", [300.0, 200.0, 0.0])]);
    run(&mut s, "frame.member", json!({"pairs": [pair("A0", "A1"), pair("A2", "A3")], "profile": tube(), "body_name": "T"}));
    points(&mut s, &[("B0", [0.0, 1000.0, 0.0]), ("B1", [600.0, 1000.0, 0.0]), ("B2", [0.0, 1200.0, 0.0]), ("B3", [600.0, 1200.0, 0.0])]);
    run(&mut s, "frame.member", json!({"pairs": [pair("B0", "B1"), pair("B2", "B3")], "profile": tube(), "body_name": "T"}));
    let b = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    change_pins(&mut s, &json!(b), std::collections::BTreeMap::clear);
    s.refresh();
    run(&mut s, "solid.combine", json!({"target": "T", "tools": ["T (2)"], "operation": "join"}));
    let made: Vec<String> = bodies(&mut s).into_iter().map(|x| x.0).collect();
    assert!(!made.contains(&"T (2)".to_string()) && made.contains(&"T (3)".to_string()), "{made:?}");
    assert_eq!(member_of(&s, b, "T (3)").as_deref(), Some("pair1"));
    assert_eq!(member_of(&s, b, "T (4)").as_deref(), Some("pair2"));
}

/// A Locost-sized design (about 60 tubes over four Frame Members, and point-pair braces crossing them, all Auto with
/// fit_ends), timed through a full evaluation, which it prints (no time is asserted). Run on demand: `cargo test ...
/// locost_sized_design_timing -- --ignored --nocapture`.
#[test]
#[ignore = "timing check, run on demand"]
fn locost_sized_design_timing() {
    let mut s = Session::default();
    let frame = |s: &mut Session, name: &str, plane: &str, offset: f64| {
        let mut sk = json!({"plane": plane, "name": name});
        if offset != 0.0 {
            sk["offset"] = json!(offset);
        }
        run(s, "sketch.create", sk);
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [1000, 600]}));
        for x in [200, 400, 600, 800] {
            run(s, "sketch.line", json!({"points": [[x, 0], [x, 600]]}));
        }
        run(s, "sketch.finish", json!({}));
        run(
            s,
            "frame.member",
            json!({"sketch": name, "profile": json!({"kind": "rect_tube", "width": 25, "height": 25, "wall": 2}), "corner": "auto", "fit_ends": true, "body_name": name}),
        );
    };
    frame(&mut s, "Left", "XZ", 0.0);
    frame(&mut s, "Right", "XZ", 400.0);
    frame(&mut s, "Floor", "XY", 0.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Braces", "offset": 25}));
    let zigzag: Vec<Value> = (0..=36).map(|i| json!([i as f64 * 1000.0 / 36.0, if i % 2 == 0 { 0 } else { 400 }])).collect();
    run(&mut s, "sketch.line", json!({"points": zigzag}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Braces", "profile": json!({"kind": "rect_tube", "width": 20, "height": 20, "wall": 2}), "corner": "auto", "fit_ends": true, "body_name": "Brace"}),
    );
    // Two X braces: each pair of diagonals crosses, so Auto cuts and fits pieces.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Crossed", "offset": 50}));
    for ((x0, x1), (y0, y1)) in [((0, 400), (0, 600)), ((600, 1000), (0, 600))] {
        run(&mut s, "sketch.line", json!({"points": [[x0, y0], [x1, y1]]}));
        run(&mut s, "sketch.line", json!({"points": [[x0, y1], [x1, y0]]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Crossed", "profile": json!({"kind": "rect_tube", "width": 20, "height": 20, "wall": 2}), "corner": "auto", "fit_ends": true, "body_name": "Cross"}),
    );
    // Point-pair braces in the floor's plane, in no sketch plane: two along X crossing the floor's four cross-members,
    // and one along Y crossing both of them and the floor's sides, so overlaps split them against earlier frames and
    // each other.
    let ends = [("P0", [100.0, 150.0, 0.0]), ("P1", [900.0, 150.0, 0.0]), ("P2", [100.0, 450.0, 0.0]), ("P3", [900.0, 450.0, 0.0])];
    points(&mut s, &ends);
    points(&mut s, &[("P4", [500.0, -100.0, 0.0]), ("P5", [500.0, 700.0, 0.0])]);
    let pairs = [pair("P0", "P1"), pair("P2", "P3"), pair("P4", "P5")];
    let profile = json!({"kind": "rect_tube", "width": 20, "height": 20, "wall": 2});
    run(&mut s, "frame.member", json!({"pairs": pairs, "profile": profile, "corner": "auto", "fit_ends": true, "body_name": "Pair"}));
    let json_doc = s.doc.to_json();
    let start = std::time::Instant::now();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&json_doc).unwrap());
    let n = bodies(&mut reopened).len();
    println!("LOCOST tubes={n} full evaluation={:.2?}", start.elapsed());
    assert!(n >= 50, "{n}");
}

// ---------------------------------------------------------------------------------------------
// The weld gap (#17854)

/// A 45 × 45 solid bar, 2025 mm² of section.
fn bar45() -> Value {
    json!({"kind": "bar", "width": 45, "height": 45})
}

/// The rectangle frame in [`bar45`] finished `corner`, with `more` added to the command: each body's volume by name.
fn bar_rectangle(corner: &str, more: Value) -> std::collections::BTreeMap<String, f64> {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let mut p = json!({"sketch": "Frame", "profile": bar45(), "corner": corner});
    for (k, v) in more.as_object().unwrap() {
        p[k] = v.clone();
    }
    run(&mut s, "frame.member", p);
    bodies(&mut s).into_iter().map(|b| (b.0, b.1)).collect()
}

/// The volumes of a rectangle's bars, largest first.
fn sorted_volumes(v: &std::collections::BTreeMap<String, f64>) -> Vec<f64> {
    let mut v: Vec<f64> = v.values().copied().collect();
    v.sort_by(|a, b| b.total_cmp(a));
    v
}

#[test]
fn a_mitred_rectangle_with_a_gap() {
    // Each mitre plane moves 1.5 back square to itself: 1.5√2 along each bar at each end.
    let got = sorted_volumes(&bar_rectangle("mitre", json!({"gap": 3})));
    let r2 = 2f64.sqrt();
    let want = [600.0, 600.0, 400.0, 400.0].map(|l| 2025.0 * (l - 3.0 * r2));
    assert_eq!(got.len(), 4, "{got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(rel(*g, w) < 1e-6, "{got:?} vs {want:?}");
    }
}

#[test]
fn a_butted_rectangle_with_a_gap() {
    // The 600s run through, unchanged; each 400 stops 2 short of them at both ends.
    let (plain, gapped) = (bar_rectangle("butt", json!({})), bar_rectangle("butt", json!({"gap": 2})));
    assert_eq!(plain.keys().collect::<Vec<_>>(), gapped.keys().collect::<Vec<_>>());
    let mut short = 0;
    for (name, v) in &plain {
        let g = gapped[name];
        if *v > 2025.0 * 500.0 {
            assert!(rel(g, *v) < 1e-9, "{name}: {g} vs {v}");
        } else {
            short += 1;
            assert!(rel(g, v - 2025.0 * 4.0) < 1e-6, "{name}: {g} vs {}", v - 2025.0 * 4.0);
        }
    }
    assert_eq!(short, 2, "{plain:?}");
}

#[test]
fn an_auto_angled_butt_sets_only_the_short_member_back() {
    // `auto_vee(160)` in [`bar45`]: the table's angled butt (20° from in line). The long 400 is cut square to its line
    // at the corner (x = 0) and keeps that cut whatever the gap: A·400. The short 300 sits on the same plane, which
    // the gap moves g back along −X, away from the long bar: x = −g meets its line (at 20° from −X) g / cos 20° from
    // the corner, so it keeps A·(300 − g / cos 20°). A wrong sign would make it longer, into the long bar.
    let vee = |gap: f64| {
        let t = 160f64.to_radians();
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "V"}));
        run(&mut s, "sketch.line", json!({"points": [[400, 0], [0, 0], [300.0 * t.det_cos(), 300.0 * t.det_sin()]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "frame.member", json!({"sketch": "V", "profile": bar45(), "corner": "auto", "gap": gap}));
        let (long, short) = long_and_short(&mut s);
        (long.1, short.1)
    };
    let a = 2025.0;
    let (plain, gapped) = (vee(0.0), vee(2.0));
    assert!(rel(plain.0, a * 400.0) < 1e-6 && rel(plain.1, a * 300.0) < 1e-6, "{plain:?}");
    let short = a * (300.0 - 2.0 / 20f64.to_radians().det_cos());
    assert!(rel(gapped.0, plain.0) < 1e-9, "the long bar: {gapped:?} vs {plain:?}");
    assert!(rel(gapped.1, short) < 1e-6, "the short bar: {} vs {short}", gapped.1);
}

#[test]
fn an_override_gap_beats_the_frames() {
    // Gap 1 on the frame, 3 at the corner (0, 0): the bottom and left bars lose (3 + 1)/√2 over their two ends, the
    // top and right ones 2/√2.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (bottom, left) = (line_at_y(&s, "Frame", 0.0), line_at_x(&s, "Frame", 0.0));
    let (top, right) = (line_at_y(&s, "Frame", 400.0), line_at_x(&s, "Frame", 600.0));
    let mut names = serde_json::Map::new();
    for (line, name) in [(&bottom, "B"), (&left, "L"), (&top, "T"), (&right, "R")] {
        names.insert(line.clone(), json!(name));
    }
    let corners = json!([{"members": [bottom, left], "kind": "mitre", "gap": 3}]);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": bar45(), "corner": "mitre", "gap": 1, "corners": corners, "names": names}));
    let r2 = 2f64.sqrt();
    for (name, l, ends) in [("B", 600.0, 4.0), ("L", 400.0, 4.0), ("T", 600.0, 2.0), ("R", 400.0, 2.0)] {
        let v = measured(&mut s, name).1;
        assert!(rel(v, 2025.0 * (l - ends / r2)) < 1e-6, "{name}: {v} vs {}", 2025.0 * (l - ends / r2));
    }
}

/// The least distance between bodies `a` and `b`, measured on their exact faces.
fn distance(s: &mut Session, a: &str, b: &str) -> f64 {
    let r = run(s, "inspect.clearance", json!({"bodies": [a], "against": [b], "clearance": 50}));
    assert_eq!(r["overlaps"].as_array().map(Vec::len), Some(0), "{r}");
    f(&r["near"][0]["distance_mm"])
}

#[test]
fn a_coped_t_with_a_gap_stands_off() {
    // v ends on h's middle, coped to h's round tube grown by 2: its whole end stands 2 off h.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tee"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]}));
    run(&mut s, "sketch.line", json!({"points": [[200, 0], [200, 100]], "ids": ["v"]}));
    run(&mut s, "sketch.finish", json!({}));
    let profile = json!({"kind": "round_tube", "diameter": 40, "wall": 3});
    let p = json!({"sketch": "Tee", "profile": profile, "corner": "butt", "coped": true, "gap": 2, "names": {"h": "H", "v": "V"}});
    run(&mut s, "frame.member", p);
    let d = distance(&mut s, "V", "H");
    assert!((d - 2.0).abs() < 1e-6, "{d}");
}

#[test]
fn crossing_pieces_stand_off_by_the_gap() {
    // v crosses h, cut into `V` and `V · H`, each fitted to h's squared tool grown by 2: flat, 22 from h's line.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plus"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]}));
    run(&mut s, "sketch.line", json!({"points": [[200, -100], [200, 100]], "ids": ["v"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Plus", "profile": tube(), "corner": "butt", "gap": 2, "names": {"h": "H", "v": "V"}}));
    for name in ["V", "V · H"] {
        let b = measured(&mut s, name);
        let near_h = b.2[1].abs().min(b.3[1].abs());
        assert!((near_h - 22.0).abs() < 1e-6, "{name}: {b:?}");
        let d = distance(&mut s, name, "H");
        assert!((d - 2.0).abs() < 1e-6, "{name}: {d}");
    }
    // An overlap is notched, never welded: the brace 30 above the rail builds the same at gap 2 as at gap 0.
    let notched = |more: Value| {
        let mut s = rail_and_brace(30.0, "butt", more);
        bodies(&mut s).into_iter().map(|b| (b.0, b.1)).collect::<Vec<_>>()
    };
    let (plain, gapped) = (notched(json!({})), notched(json!({"gap": 2})));
    assert_eq!(plain.len(), 2, "{plain:?}");
    assert_eq!(gapped.len(), 2, "{gapped:?}");
    for ((n, v), (gn, g)) in plain.iter().zip(&gapped) {
        assert!(n == gn && rel(*g, *v) < 1e-9, "{plain:?} vs {gapped:?}");
    }
}

#[test]
fn the_later_frame_stands_off_an_earlier_one_by_its_gap() {
    // A post across the earlier rectangle's middle, fitted to its bottom and top tubes: with gap 2 it stops 2 short of
    // each, 22 from their lines.
    let mut s = Session::default();
    earlier_frame(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Later"}));
    run(&mut s, "sketch.line", json!({"points": [[300, 0], [300, 400]]}));
    run(&mut s, "sketch.finish", json!({}));
    let p = json!({"sketch": "Later", "profile": square_of(25.0), "corner": "auto", "fit_ends": true, "gap": 2, "body_name": "B"});
    run(&mut s, "frame.member", p);
    let b = measured(&mut s, "B");
    assert!((b.2[1] - 22.0).abs() < 1e-6 && (b.3[1] - 378.0).abs() < 1e-6, "{b:?}");
}

#[test]
fn an_overlap_override_with_a_gap_is_refused() {
    let mut s = Session::default();
    points(&mut s, &[("R0", [0.0, 0.0, 0.0]), ("R1", [600.0, 0.0, 0.0]), ("B0", [300.0, -200.0, 30.0]), ("B1", [300.0, 200.0, 30.0])]);
    let corners = json!([{"members": ["pair1", "pair2"], "kind": "auto", "gap": 2}]);
    let p = json!({"pairs": [pair("R0", "R1"), pair("B0", "B1")], "profile": tube(), "corner": "butt", "corners": corners});
    let e = s.execute("frame.member", &p).unwrap_err().to_string();
    assert!(e.contains("gap") && e.contains("overlap"), "{e}");
    assert!(bodies(&mut s).is_empty());
}

#[test]
fn a_gap_out_of_range_is_refused() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (bottom, left) = (line_at_y(&s, "Frame", 0.0), line_at_x(&s, "Frame", 0.0));
    for gap in [-1.0, 1001.0] {
        let p = json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "gap": gap});
        let e = s.execute("frame.member", &p).unwrap_err().to_string();
        assert!(e.contains("`gap`") && e.contains("0…1000 mm"), "{gap}: {e}");
        let corners = json!([{"members": [bottom, left], "kind": "mitre", "gap": gap}]);
        let p = json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "corners": corners});
        let e = s.execute("frame.member", &p).unwrap_err().to_string();
        assert!(e.contains("gap") && e.contains("0…1000 mm"), "{gap}: {e}");
    }
    assert!(bodies(&mut s).is_empty());
    // A design file is hostile: a saved gap out of range fails the feature with the reason.
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "gap": "1 mm"}));
    let member = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    let json_doc = s.doc.to_json();
    assert!(json_doc.contains(r#""gap": "1 mm""#), "{json_doc}");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&json_doc.replace(r#""gap": "1 mm""#, r#""gap": "-1 mm""#)).unwrap());
    let e = reopened.model.result(member).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(e.contains("gap") && e.contains("0…1000 mm"), "{e}");
}

#[test]
fn a_bare_gap_is_in_the_design_units() {
    // In an inch design a bare gap is inches, checked as such: 0.1 (2.54 mm) builds and is saved `0.1 in`; 40 is
    // 1016 mm, refused by the command before anything is added, the frame's gap and an override's alike.
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "V"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [0, 0], [0, 8]], "ids": ["a", "b"]}));
    run(&mut s, "sketch.finish", json!({}));
    let bar = json!({"kind": "bar", "width": 1, "height": 1});
    let features = s.doc.features.len();
    let corners = json!([{"members": ["a", "b"], "kind": "mitre", "gap": 40}]);
    for p in [
        json!({"sketch": "V", "profile": bar, "corner": "mitre", "gap": 40}),
        json!({"sketch": "V", "profile": bar, "corner": "mitre", "corners": corners}),
    ] {
        let e = s.execute("frame.member", &p).unwrap_err().to_string();
        assert!(e.contains("frame.member") && e.contains("0…1000 mm, not 1016 mm"), "{p}: {e}");
        assert_eq!(s.doc.features.len(), features, "{p}: nothing added");
    }
    let corners = json!([{"members": ["a", "b"], "kind": "mitre", "gap": 0.2}]);
    run(&mut s, "frame.member", json!({"sketch": "V", "profile": bar, "corner": "mitre", "gap": 0.1, "corners": corners}));
    let solidcraft_doc::FeatureKind::FrameMember { gap, corners, .. } = &s.doc.features.last().unwrap().kind else { panic!() };
    assert_eq!((gap.as_deref(), corners[0].gap.as_deref()), (Some("0.1 in"), Some("0.2 in")));
    assert_eq!(bodies(&mut s).len(), 2);
}

#[test]
fn a_gap_longer_than_a_member_names_it() {
    // A 30 mm stub butting a 400: cut 40 back from the 400's near face, nothing of it is left.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "V"}));
    run(&mut s, "sketch.line", json!({"points": [[400, 0], [0, 0], [0, 30]]}));
    run(&mut s, "sketch.finish", json!({}));
    let stub = line_off_x_axis(&s, "V");
    let e = s.execute("frame.member", &json!({"sketch": "V", "profile": tube(), "corner": "butt", "gap": 40})).unwrap_err().to_string();
    assert!(e.contains(&format!("the member on line `{stub}` was cut away completely")), "{e}");
    assert!(bodies(&mut s).is_empty());
}

#[test]
fn a_coped_gap_beyond_the_corner_radius_never_panics() {
    // Outer radius 1, gap 5: the cope's outline grows past its corner radii. It builds, each butting tube 5 off.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let profile = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 1, "inner_radius": 0.5});
    let r = s.execute("frame.member", &json!({"sketch": "Frame", "profile": profile, "corner": "butt", "coped": true, "gap": 5}));
    let r = r.unwrap_or_else(|e| panic!("{e}"));
    let (bottom, left) = bottom_and_left(&mut s);
    assert_eq!(bodies(&mut s).len(), 4, "{r}");
    // The nearest points lie on the grown radii, where the distance solver settles to about 1e-6.
    let d = distance(&mut s, &left.0, &bottom.0);
    assert!((d - 5.0).abs() < 1e-5, "{d}");
    // A channel's root radii are inside corners: a gap of 20 can't grow round them, and says so.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let channel = json!({"kind": "channel", "height": 60, "width": 45, "web": 5, "flange": 6});
    let r = s.execute("frame.member", &json!({"sketch": "Frame", "profile": channel, "corner": "butt", "coped": true, "gap": 20}));
    if let Err(e) = r {
        assert!(e.to_string().contains("weld gap of 20 mm"), "{e}");
    }
}

#[test]
fn a_crossing_overrides_gap_stands_its_pieces_off() {
    // h is crossed by v and by w; only the crossing of h and v is overridden, with gap 3 on a frame with none: v's
    // pieces stop 23 from h's line, w's 20.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plus"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]}));
    run(&mut s, "sketch.line", json!({"points": [[100, -100], [100, 100]], "ids": ["v"]}));
    run(&mut s, "sketch.line", json!({"points": [[300, -100], [300, 100]], "ids": ["w"]}));
    run(&mut s, "sketch.finish", json!({}));
    let corners = json!([{"members": ["h", "v"], "kind": "auto", "gap": 3}]);
    let names = json!({"h": "H", "v": "V", "w": "W"});
    run(&mut s, "frame.member", json!({"sketch": "Plus", "profile": tube(), "corner": "butt", "corners": corners, "names": names}));
    for (name, off) in [("V", 23.0), ("V · H", 23.0), ("W", 20.0), ("W · H", 20.0)] {
        let b = measured(&mut s, name);
        let near_h = b.2[1].abs().min(b.3[1].abs());
        assert!((near_h - off).abs() < 1e-6, "{name}: {b:?}");
    }
}

#[test]
fn a_crowded_overrides_gap_stands_its_fitted_member_off() {
    // Three tubes end at (300, 0) on an Auto frame with no gap; the override of all three, gap 3, makes the corner of
    // the two along X (in line, both square) and fits the upright 3 off their top faces, at y = 23.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "T"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [300, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": [[300, 0], [600, 0]], "ids": ["b"]}));
    run(&mut s, "sketch.line", json!({"points": [[300, 0], [300, 300]], "ids": ["up"]}));
    run(&mut s, "sketch.finish", json!({}));
    let corners = json!([{"members": ["a", "b", "up"], "kind": "auto", "gap": 3}]);
    run(&mut s, "frame.member", json!({"sketch": "T", "profile": tube(), "corner": "auto", "corners": corners, "names": {"up": "Up"}}));
    let up = measured(&mut s, "Up");
    assert!((up.2[1] - 23.0).abs() < 1e-6, "{up:?}");
}

// ---------------------------------------------------------------------------------------------
// frame.multi_trim (#17854)

/// The 600 × 400 rectangle in [`bar45`] finished `corner`, `more` added, its bars named B (y 0), L (x 0), T and R:
/// the session and the ids of the bottom and left lines.
fn named_bar_rectangle(corner: &str, more: Value) -> (Session, String, String) {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (bottom, left) = (line_at_y(&s, "Frame", 0.0), line_at_x(&s, "Frame", 0.0));
    let (top, right) = (line_at_y(&s, "Frame", 400.0), line_at_x(&s, "Frame", 600.0));
    let names = json!({bottom.clone(): "B", left.clone(): "L", top: "T", right: "R"});
    let mut p = json!({"sketch": "Frame", "profile": bar45(), "corner": corner, "names": names, "name": "Rect"});
    for (k, v) in more.as_object().unwrap() {
        p[k] = v.clone();
    }
    run(&mut s, "frame.member", p);
    (s, bottom, left)
}

/// The volumes of bars B, L, T and R.
fn blrt(s: &mut Session) -> [f64; 4] {
    ["B", "L", "T", "R"].map(|n| measured(s, n).1)
}

/// The timeline's Frame Member entries.
fn frame_entries(s: &Session) -> usize {
    s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).count()
}

#[test]
fn multi_trim_sets_a_corner() {
    // Hand values. The Auto rectangle butts its square corners, the 600s running through: B and T 2025 × (600 + 45),
    // L and R 2025 × (400 − 45). The override mitres the corner (0, 0) with gap 2: there B's and L's centre lines
    // end at the corner point (a mitred end's volume is its centre line's length × the section), each set back 1·√2
    // (the plane moved 1 square to itself, at 45° to the bar). Their far ends stay butts: B runs 22.5 past x 600, L
    // stops 22.5 short of y 400. T and R are not touched.
    let (mut s, bottom, left) = named_bar_rectangle("auto", json!({}));
    let plain = blrt(&mut s);
    let (a, r2) = (2025.0, 2f64.sqrt());
    for (k, want) in [a * 645.0, a * 355.0, a * 645.0, a * 355.0].into_iter().enumerate() {
        assert!(rel(plain[k], want) < 1e-9, "{k}: {plain:?}");
    }
    let r = run(&mut s, "frame.multi_trim", json!({"feature": "Rect", "members": [bottom, left], "kind": "mitre", "gap": "2 mm"}));
    assert_eq!(r["name"], json!("Rect"), "{r}");
    let saved = saved_corners(&s);
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert_eq!(saved[0].lines().collect::<Vec<_>>(), [bottom.as_str(), left.as_str()]);
    assert_eq!((saved[0].kind, saved[0].gap.as_deref()), (solidcraft_doc::frame::CornerType::Mitre, Some("2 mm")));
    assert_eq!(frame_entries(&s), 1);
    let got = blrt(&mut s);
    let want = [a * (600.0 + 22.5 - r2), a * (400.0 - 22.5 - r2), plain[2], plain[3]];
    assert!(got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-6), "{got:?} vs {want:?}");
}

#[test]
fn multi_trim_replaces_and_removes() {
    let (mut s, bottom, left) = named_bar_rectangle("auto", json!({}));
    let plain = blrt(&mut s);
    run(&mut s, "frame.multi_trim", json!({"feature": "Rect", "members": [bottom, left], "kind": "mitre", "gap": 2}));
    // The same members the other way round: the override is replaced, in the order given.
    run(&mut s, "frame.multi_trim", json!({"feature": "Rect", "members": [left, bottom], "kind": "butt"}));
    let saved = saved_corners(&s);
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert_eq!(saved[0].lines().collect::<Vec<_>>(), [left.as_str(), bottom.as_str()]);
    assert_eq!((saved[0].kind, saved[0].gap.clone()), (solidcraft_doc::frame::CornerType::Butt, None));
    // `remove` with anything to set is refused, and changes nothing.
    for extra in [json!({"kind": "auto"}), json!({"flip": false}), json!({"gap": 1})] {
        let mut p = json!({"feature": "Rect", "members": [bottom, left], "remove": true});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let e = s.execute("frame.multi_trim", &p).unwrap_err().to_string();
        assert!(e.contains("`remove`"), "{p}: {e}");
        assert_eq!(saved_corners(&s), saved);
    }
    // Removed by its members in any order: the corner is Auto's again.
    run(&mut s, "frame.multi_trim", json!({"feature": "Rect", "members": [bottom, left], "remove": true}));
    assert!(saved_corners(&s).is_empty());
    let got = blrt(&mut s);
    assert!(got.iter().zip(plain).all(|(g, p)| rel(*g, p) < 1e-9), "{got:?} vs {plain:?}");
    let e = s.execute("frame.multi_trim", &json!({"feature": "Rect", "members": [bottom, left], "remove": true})).unwrap_err().to_string();
    assert!(e.contains("no override"), "{e}");
    assert_eq!(frame_entries(&s), 1);
}

/// A corner's gap set by Multi-Trim is an input of the frame, as when the frame is made with
/// it: it has a parameter name, so it can be changed by name, and the design opens as it was
/// saved. Taken away again, the name goes with it.
#[test]
fn multi_trim_names_the_gap_it_sets() {
    let (mut s, bottom, left) = named_bar_rectangle("auto", json!({}));
    let frame = |s: &Session| s.doc.features.iter().find(|f| f.name == "Rect").unwrap().clone();
    let reopens = |s: &Session| {
        let saved = s.doc.to_json();
        assert_eq!(solidcraft_doc::Document::from_json(&saved).unwrap().to_json(), saved, "the design opens as it was saved");
    };
    let before = frame(&s).param_names;
    run(&mut s, "frame.multi_trim", json!({"feature": "Rect", "members": [bottom, left], "kind": "mitre", "gap": "2 mm"}));
    let names = frame(&s).param_names;
    assert_eq!(names.len(), frame(&s).kind.inputs().len(), "{names:?}");
    assert_eq!(names.len(), before.len() + 1, "the gap has a name: {names:?}");
    assert_eq!(names[..before.len()], before[..], "the frame's other names stay");
    reopens(&s);
    // Gap 4: B's centre line set back 2·√2 at the mitred corner (see `multi_trim_sets_a_corner`).
    run(&mut s, "parameters.change", json!({"name": names[before.len()], "expression": "4 mm"}));
    let want = 2025.0 * (600.0 + 22.5 - 2.0 * 2f64.sqrt());
    let got = blrt(&mut s)[0];
    assert!(rel(got, want) < 1e-6, "{got} vs {want}");
    // A second corner's gap gets its own name; taking the first corner away leaves the second's
    // name on the second's gap.
    let (top, right) = (line_at_y(&s, "Frame", 400.0), line_at_x(&s, "Frame", 600.0));
    run(&mut s, "frame.multi_trim", json!({"feature": "Rect", "members": [top, right], "kind": "mitre", "gap": "3 mm"}));
    let both = frame(&s).param_names;
    assert_eq!(both.len(), before.len() + 2, "{both:?}");
    let second = both[before.len() + 1].clone();
    assert_ne!(second, names[before.len()]);
    run(&mut s, "frame.multi_trim", json!({"feature": "Rect", "members": [bottom, left], "remove": true}));
    let kept = frame(&s);
    assert_eq!(kept.param_names, [before.clone(), vec![second.clone()]].concat(), "the second corner keeps its name");
    let gap = kept.kind.inputs().into_iter().zip(&kept.param_names).find(|(_, n)| **n == second).map(|((_, e, _), _)| e);
    assert_eq!(gap.as_deref(), Some("3 mm"), "the name is on the second corner's gap");
    reopens(&s);
    run(&mut s, "frame.multi_trim", json!({"feature": "Rect", "members": [top, right], "remove": true}));
    assert_eq!(frame(&s).param_names, before);
    reopens(&s);
}

#[test]
fn multi_trim_flips_from_todays_order() {
    // Today's rules run the longer l1 through; Flip runs l2 through, saved as the order l2, l1.
    let mut s = Session::default();
    l_corner(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "L", "profile": tube(), "corner": "butt", "name": "Corner"}));
    run(&mut s, "frame.multi_trim", json!({"feature": "Corner", "members": ["l1", "l2"], "kind": "butt", "flip": true}));
    assert_eq!(saved_corners(&s)[0].lines().collect::<Vec<_>>(), ["l2", "l1"]);
    run(&mut s, "frame.multi_trim", json!({"feature": "Corner", "members": ["l2", "l1"], "kind": "butt", "flip": false}));
    assert_eq!(saved_corners(&s)[0].lines().collect::<Vec<_>>(), ["l1", "l2"]);
    // The frame's own name on a member is its own.
    let members = json!([{"feature": "Corner", "line": "l2"}, {"line": "l1"}]);
    run(&mut s, "frame.multi_trim", json!({"feature": "Corner", "members": members, "kind": "butt"}));
    let saved = saved_corners(&s);
    assert_eq!(saved[0].lines().collect::<Vec<_>>(), ["l2", "l1"]);
    assert!(saved[0].members.iter().all(|m| m.feature.is_none()), "{saved:?}");
}

#[test]
fn multi_trim_refuses() {
    let (mut s, bottom, left) = named_bar_rectangle("auto", json!({}));
    let top = line_at_y(&s, "Frame", 400.0);
    let many: Vec<String> = (0..1001).map(|k| format!("x{k}")).collect();
    let trim = |more: Value| {
        let mut p = json!({"feature": "Rect", "members": [bottom, left]});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        p
    };
    for (p, why) in [
        (json!({"feature": "Nowhere", "members": [bottom, left]}), "Nowhere"),
        (json!({"feature": "Frame", "members": [bottom, left]}), "is not a Frame Member"),
        (trim(json!({"members": [bottom, top]})), "not at a corner of the frame"),
        (trim(json!({"members": [bottom]})), "`members`"),
        (trim(json!({"members": many})), "`members`"),
        (trim(json!({"members": [bottom, 3]})), "`members`"),
        (trim(json!({"members": [bottom, bottom]})), "listed twice"),
        (trim(json!({"members": [{"feature": "Other", "line": bottom}, left]})), "not supported yet: a corner with a member of another frame"),
        (trim(json!({"kind": "weld"})), "`kind` must be auto, none, mitre or butt"),
        (trim(json!({"kind": "coped_butt"})), "`kind` must be auto, none, mitre or butt"),
        (trim(json!({"flip": "yes"})), "`flip` must be true or false"),
        (trim(json!({"remove": 1})), "`remove` must be true or false"),
        (trim(json!({"gap": 1001})), "0…1000 mm"),
        (trim(json!({"gap": -1})), "0…1000 mm"),
        (trim(json!({"gap": "nope"})), "`gap`"),
    ] {
        let e = s.execute("frame.multi_trim", &p).unwrap_err().to_string();
        assert!(e.contains(why), "{p}: {e}");
        assert!(saved_corners(&s).is_empty(), "{p}");
    }
    // A gap on an overlap: refused as evaluation refuses it, the design left as it was.
    let mut s = rail_and_brace(0.0, "auto", json!({"name": "RB"}));
    let before = bodies(&mut s);
    let e = s.execute("frame.multi_trim", &json!({"feature": "RB", "members": ["pair1", "pair2"], "gap": 2})).unwrap_err().to_string();
    assert!(e.contains("gap") && e.contains("overlap"), "{e}");
    assert!(saved_corners(&s).is_empty());
    assert_eq!(bodies(&mut s).len(), before.len());
}

#[test]
fn multi_trim_undoes() {
    // Review Focus 4: undo puts the overrides back exactly as they were.
    let (mut s, bottom, left) = named_bar_rectangle("auto", json!({}));
    let top = line_at_y(&s, "Frame", 400.0);
    let right = line_at_x(&s, "Frame", 600.0);
    run(&mut s, "frame.multi_trim", json!({"feature": "Rect", "members": [top, right], "kind": "butt"}));
    let (saved, volumes) = (saved_corners(&s), blrt(&mut s));
    for p in [
        json!({"feature": "Rect", "members": [bottom, left], "kind": "mitre", "gap": 2}),
        json!({"feature": "Rect", "members": [right, top], "kind": "mitre"}),
        json!({"feature": "Rect", "members": [top, right], "remove": true}),
    ] {
        run(&mut s, "frame.multi_trim", p.clone());
        assert_ne!(saved_corners(&s), saved, "{p}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(saved_corners(&s), saved, "{p}");
        let got = blrt(&mut s);
        assert!(got.iter().zip(volumes).all(|(g, v)| rel(*g, v) < 1e-9), "{p}: {got:?} vs {volumes:?}");
        assert_eq!(frame_entries(&s), 1);
    }
}

#[test]
fn the_gap_follows_its_parameter() {
    // Review Focus 3. The parameter is `gap` because `g` is the gram unit.
    // A mitred end set back by gap g loses g/√2 of length (half of g square to the 45° plane): the
    // frame's gap g everywhere, and 2g at the corner (0, 0) set with `frame.multi_trim`.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "2 mm"}));
    rectangle_frame(&mut s);
    let (bottom, left) = (line_at_y(&s, "Frame", 0.0), line_at_x(&s, "Frame", 0.0));
    let (top, right) = (line_at_y(&s, "Frame", 400.0), line_at_x(&s, "Frame", 600.0));
    let names = json!({bottom.clone(): "B", left.clone(): "L", top: "T", right: "R"});
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": bar45(), "corner": "mitre", "gap": "gap", "names": names, "name": "Rect"}));
    run(&mut s, "frame.multi_trim", json!({"feature": "Rect", "members": [bottom, left], "kind": "mitre", "gap": "2 * gap"}));
    let r2 = 2f64.sqrt();
    for g in [2.0, 4.0] {
        run(&mut s, "parameters.change", json!({"name": "gap", "expression": format!("{g} mm")}));
        let got = blrt(&mut s);
        for (k, (l, ends)) in [(600.0, 3.0 * g), (400.0, 3.0 * g), (600.0, 2.0 * g), (400.0, 2.0 * g)].into_iter().enumerate() {
            assert!(rel(got[k], 2025.0 * (l - ends / r2)) < 1e-6, "g {g}, {k}: {got:?}");
        }
    }
}

#[test]
fn a_stale_override_can_be_removed() {
    // Review Focus 5: a sketch edit takes away a line an override names; the frame fails as before, never panics,
    // and `remove` takes the stale override away.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "U"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [300, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 200]], "ids": ["b"]}));
    run(&mut s, "sketch.line", json!({"points": [[300, 0], [300, 200]], "ids": ["c"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "U", "profile": tube(), "corner": "butt", "name": "U frame"}));
    run(&mut s, "frame.multi_trim", json!({"feature": "U frame", "members": ["b", "a"], "kind": "butt"}));
    delete_line(&mut s, "U", "b");
    let fid = first_frame(&s);
    let e = s.model.result(fid).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(e.contains("not at a corner of the frame"), "{e}");
    run(&mut s, "frame.multi_trim", json!({"feature": "U frame", "members": ["a", "b"], "remove": true}));
    assert!(saved_corners(&s).is_empty());
    assert!(s.model.result(fid).and_then(|r| r.error.clone()).is_none());
    assert_eq!(bodies(&mut s).len(), 2);
}

// Corner entries through the other commands (#17854).

#[test]
fn flips_of_several_corners_are_ordered_in_one_go() {
    // A Butt rectangle runs its 600s through; Flip at two corners runs the 400s through there instead.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (bottom, left) = (line_at_y(&s, "Frame", 0.0), line_at_x(&s, "Frame", 0.0));
    let (top, right) = (line_at_y(&s, "Frame", 400.0), line_at_x(&s, "Frame", 600.0));
    let corners = json!([
        {"members": [bottom, left], "kind": "butt", "flip": true},
        {"members": [top, right], "kind": "butt"},
        {"members": [right, bottom], "kind": "butt", "flip": true},
    ]);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "butt", "corners": corners}));
    let orders: Vec<Vec<String>> = saved_corners(&s).iter().map(|c| c.lines().map(str::to_string).collect()).collect();
    assert_eq!(orders, [vec![left.clone(), bottom.clone()], vec![top, right.clone()], vec![right, bottom]]);
}

#[test]
fn timeline_edit_saves_flip_as_an_order() {
    let mut s = Session::default();
    l_corner(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "L", "profile": tube(), "corner": "butt", "name": "Corner"}));
    let set = json!({"corners": [{"members": ["l1", "l2"], "kind": "butt", "flip": true}]});
    run(&mut s, "timeline.edit", json!({"feature": "Corner", "set": set}));
    let saved = saved_corners(&s);
    assert_eq!(saved[0].lines().collect::<Vec<_>>(), ["l2", "l1"]);
    assert!(!serde_json::to_string(&saved).unwrap().contains("flip"));
    let set = json!({"corners": [{"members": ["l2", "l1"], "kind": "butt", "flip": false}]});
    run(&mut s, "timeline.edit", json!({"feature": "Corner", "set": set}));
    assert_eq!(saved_corners(&s)[0].lines().collect::<Vec<_>>(), ["l1", "l2"]);
    let set = json!({"corners": [{"members": ["l1", "l2"], "kind": "butt", "flip": 1}]});
    let e = s.execute("timeline.edit", &json!({"feature": "Corner", "set": set})).unwrap_err().to_string();
    assert!(e.contains("`flip` must be true or false"), "{e}");
}

#[test]
fn a_corner_member_named_by_its_frame_is_its_own() {
    let mut s = Session::default();
    l_corner(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "L", "profile": tube(), "corner": "butt", "name": "Corner"}));
    // timeline.edit: the frame's own name is dropped, another frame's refused.
    let own = json!({"corners": [{"members": [{"feature": "Corner", "line": "l2"}, "l1"], "kind": "butt"}]});
    run(&mut s, "timeline.edit", json!({"feature": "Corner", "set": own}));
    let saved = saved_corners(&s);
    assert_eq!(saved[0].lines().collect::<Vec<_>>(), ["l2", "l1"]);
    assert!(saved[0].members.iter().all(|m| m.feature.is_none()), "{saved:?}");
    let other = json!({"corners": [{"members": [{"feature": "Other", "line": "l2"}, "l1"], "kind": "butt"}]});
    let e = s.execute("timeline.edit", &json!({"feature": "Corner", "set": other})).unwrap_err().to_string();
    assert!(e.contains("not supported yet: a corner with a member of another frame"), "{e}");
    assert_eq!(saved_corners(&s), saved);
    // timeline.redefine: the old name stripped.
    let corners = json!([{"members": ["l1", {"feature": "Corner", "line": "l2"}], "kind": "butt"}]);
    let params = json!({"sketch": "L", "profile": tube(), "corner": "butt", "corners": corners});
    run(&mut s, "timeline.redefine", json!({"feature": "Corner", "command": "frame.member", "params": params}));
    let saved = saved_corners(&s);
    assert_eq!(saved[0].lines().collect::<Vec<_>>(), ["l1", "l2"]);
    assert!(saved[0].members.iter().all(|m| m.feature.is_none()), "{saved:?}");
    // A design file naming another frame's member fails the feature with the same words.
    let fid = first_frame(&s);
    let json_doc = s.doc.to_json();
    let edited = json_doc.replacen(r#""line": "l2""#, r#""feature": "Other", "line": "l2""#, 1);
    assert_ne!(edited, json_doc);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&edited).unwrap());
    let e = reopened.model.result(fid).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(e.contains("not supported yet: a corner with a member of another frame"), "{e}");
}

#[test]
fn multi_trim_refuses_a_crossing_piece_as_frame_member_does() {
    // An override names lines and pairs, never a piece of a line cut where tubes cross (`d2>d1` under Auto, and under
    // Butt, which cuts crossings too): refused with `frame.member`'s words, the design unchanged.
    for corner in ["auto", "butt"] {
        let mut s = Session::default();
        x_brace_frame(&mut s);
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": corner, "name": "X"}));
        let before = bodies(&mut s);
        assert!(before.len() >= 6, "{corner}: {before:?}");
        let e = s.execute("frame.multi_trim", &json!({"feature": "X", "members": ["d2>d1", "d1"], "kind": "auto"})).unwrap_err().to_string();
        assert!(e.contains("`d2>d1` is a piece of a tube cut where tubes cross"), "{corner}: {e}");
        assert!(saved_corners(&s).is_empty(), "{corner}");
        assert_eq!(bodies(&mut s).len(), before.len(), "{corner}");
    }
}

#[test]
fn projected_edges_are_not_member_lines() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "body_name": "Plate"}));
    // A sketch on the plate's top face projects its edges; the one line drawn is the only member.
    run(&mut s, "sketch.create", json!({"plane": {"face": [50, 50, 10]}, "name": "On plate"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [90, 10]]}));
    run(&mut s, "sketch.finish", json!({}));
    // The plate's four edges are in the sketch, projected.
    assert_eq!(sketch_lines(&s, "On plate").len(), 5);
    run(&mut s, "frame.member", json!({"sketch": "On plate", "profile": tube()}));
    let members: Vec<Measured> = bodies(&mut s).into_iter().filter(|b| b.0 != "Plate").collect();
    assert_eq!(members.len(), 1, "{members:?}");
    assert!(rel(members[0].1, tube_area() * 80.0) < MEASURED, "{members:?}");
}

#[test]
fn a_profile_sketch_on_a_face_is_its_drawn_section() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [50, 50, 10]}, "name": "Section on plate"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 17}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Post"}));
    run(&mut s, "sketch.line", json!({"points": [[200, 0], [200, 1000]]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(sketch_lines(&s, "Section on plate").len(), 4, "the plate's edges, projected");
    run(&mut s, "frame.member", json!({"sketch": "Post", "profile_sketch": "Section on plate"}));
    let member = bodies(&mut s).into_iter().find(|b| b.0 != "Plate").unwrap();
    assert!(rel(member.1, PI * (400.0 - 289.0) * 1000.0) < MEASURED, "{member:?}");
}

#[test]
fn members_keep_their_names_when_a_line_is_deleted() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube()}));
    let before = boxes(&mut s);
    assert_eq!(before.len(), 4);
    let right = line_at_x(&s, "Frame", 600.0);
    delete_line(&mut s, "Frame", &right);
    let after = boxes(&mut s);
    assert_eq!(after.len(), 3, "{after:?}");
    // Each member left is still called what it was, and is where it was.
    for (name, bb) in &after {
        assert_eq!(before.get(name), Some(bb), "{name} moved: {before:?} → {after:?}");
    }
}

#[test]
fn a_renamed_member_keeps_its_name_through_line_edits() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube()}));
    let top = boxes(&mut s).into_iter().find(|(_, (lo, _))| (lo[1] - 380.0).abs() < 1e-6).unwrap();
    run(&mut s, "body.rename", json!({"body": top.0, "name": "Top rail"}));
    let before = boxes(&mut s);
    assert_eq!(before.get("Top rail"), Some(&top.1));
    let left = line_at_x(&s, "Frame", 0.0);
    delete_line(&mut s, "Frame", &left);
    let after = boxes(&mut s);
    assert_eq!(after.len(), 3);
    for (name, bb) in &after {
        assert_eq!(before.get(name), Some(bb), "{name}: {before:?} → {after:?}");
    }
    // It survives saving and reopening.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(boxes(&mut reopened), after);
}

#[test]
fn a_numbered_member_name_is_kept_when_the_first_feature_goes() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (bottom, top) = (line_at_y(&s, "Frame", 0.0), line_at_y(&s, "Frame", 400.0));
    run(&mut s, "frame.member", json!({"sketch": "Frame", "lines": [bottom], "profile": tube(), "name": "First"}));
    run(&mut s, "frame.member", json!({"sketch": "Frame", "lines": [top], "profile": tube(), "name": "Second"}));
    assert_eq!(boxes(&mut s).keys().collect::<Vec<_>>(), ["Rect Tube 40x40x3", "Rect Tube 40x40x3 (2)"]);
    run(&mut s, "timeline.delete", json!({"feature": "First"}));
    assert_eq!(boxes(&mut s).keys().collect::<Vec<_>>(), ["Rect Tube 40x40x3 (2)"]);
}

#[test]
fn an_asymmetric_profile_turns_with_its_3d_line() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tower"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 1500], [600, 0, 1500]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Tower", "profile": {"kind": "bar", "width": 60, "height": 10}}));
    let bs = bodies(&mut s);
    // The post: the bar's width (its x) along world X, its height along Y.
    assert!(bs.iter().any(|b| near3(b.2, [-30.0, -5.0, 0.0]) && near3(b.3, [30.0, 5.0, 1500.0])), "{bs:?}");
    // The rail along +X: width along +Y, height up.
    assert!(bs.iter().any(|b| near3(b.2, [0.0, -30.0, 1495.0]) && near3(b.3, [600.0, 30.0, 1505.0])), "{bs:?}");
}

#[test]
fn a_post_a_hair_off_vertical_is_oriented_as_a_vertical_one() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Posts"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [1e-5, 0, 1000]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Posts", "profile": {"kind": "bar", "width": 60, "height": 10}}));
    let b = bodies(&mut s).remove(0);
    // Width along X as for a true vertical, not along Y.
    assert!((b.3[0] - b.2[0] - 60.0).abs() < 1e-3 && (b.3[1] - b.2[1] - 10.0).abs() < 1e-3, "{b:?}");
}

#[test]
fn thick_sections_build_with_their_default_radii() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [500, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    for profile in [
        json!({"kind": "angle", "width": 20, "height": 20, "thickness": 10}),
        json!({"kind": "channel", "height": 50, "width": 10, "web": 6, "flange": 2}),
        json!({"kind": "channel", "height": 20, "width": 40, "web": 5, "flange": 8}),
        json!({"kind": "i_beam", "height": 100, "width": 10, "web": 6, "flange": 5}),
    ] {
        run(&mut s, "frame.member", json!({"sketch": "Rail", "profile": profile}));
    }
    assert_eq!(bodies(&mut s).len(), 4);
}

#[test]
fn profile_dimensions_follow_parameters() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "T", "expression": "3 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [1000, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let square = |t: f64| (1600.0 - (40.0 - 2.0 * t).det_powi(2)) * 1000.0;
    let sharp = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": "T", "outer_radius": 0});
    let props = run(&mut s, "frame.profile.properties", json!({"profile": sharp}));
    assert!(rel(f(&props["area"]), square(3.0) / 1000.0) < 1e-12, "{props}");
    run(&mut s, "frame.member", json!({"sketch": "Rail", "profile": sharp}));
    assert!(rel(total_volume(&mut s), square(3.0)) < 1e-9);
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "2 mm"}));
    assert!(rel(total_volume(&mut s), square(2.0)) < 1e-9, "{}", total_volume(&mut s));
    // A parameter that makes the profile not fit fails the feature, naming the dimension.
    let err = s.execute("parameters.change", &json!({"name": "T", "expression": "25 mm"})).err().map(|e| e.to_string()).unwrap_or_default();
    let fid = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    let failing = s.model.result(fid).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(err.contains("wall") || failing.contains("wall"), "{err} / {failing}");
}

#[test]
fn bare_profile_numbers_are_in_the_design_units() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Rail", "profile": {"kind": "bar", "width": 2, "height": 1}}));
    let b = bodies(&mut s).remove(0);
    // 2 in across (world Y) and 1 in up (world Z).
    assert!((b.3[1] - b.2[1] - 50.8).abs() < 1e-6 && (b.3[2] - b.2[2] - 25.4).abs() < 1e-6, "{b:?}");
    let props = run(&mut s, "frame.profile.properties", json!({"profile": {"kind": "round_bar", "diameter": 1}}));
    assert!((f(&props["width"]) - 25.4).abs() < 1e-9, "{props}");
}

#[test]
fn members_follow_a_frame_sketch_in_another_component() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let c = run(&mut s, "component.create", json!({"name": "Frame parts", "grounded": false}))["component"].as_u64().unwrap();
    let o = s.doc.occurrence_of(c).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": o, "translate": [0, 0, 100], "capture": true}));
    // Made in the moved component, the members still lie on the root's frame sketch.
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube()}));
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 4);
    for b in &bs {
        assert!((b.2[2] + 20.0).abs() < 1e-6 && (b.3[2] - 20.0).abs() < 1e-6, "{b:?}");
    }
}

#[test]
fn listing_a_line_twice_is_refused() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let bottom = line_at_y(&s, "Frame", 0.0);
    let err = s.execute("frame.member", &json!({"sketch": "Frame", "profile": tube(), "lines": [bottom, bottom]})).unwrap_err().to_string();
    assert!(err.contains("listed twice"), "{err}");
}

/// Edit Feature keeps each member's name, a renamed one too, through a change of profile; giving
/// the members a name renames them all.
#[test]
fn editing_the_feature_keeps_member_names_until_it_names_them() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let fid = run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube()}))["feature"].clone();
    let top = boxes(&mut s).into_iter().find(|(_, (lo, _))| (lo[1] - 380.0).abs() < 1e-6).unwrap().0;
    run(&mut s, "body.rename", json!({"body": top, "name": "Top rail"}));
    let names: Vec<String> = boxes(&mut s).into_keys().collect();
    let bigger = json!({"kind": "rect_tube", "width": 50, "height": 50, "wall": 3});
    run(&mut s, "timeline.redefine", json!({"feature": fid, "command": "frame.member", "params": {"sketch": "Frame", "profile": bigger}}));
    let after = boxes(&mut s);
    assert_eq!(after.keys().cloned().collect::<Vec<_>>(), names);
    // The top rail is the 50 mm tube now, centred on the line at y = 400.
    assert!(near3(after["Top rail"].0, [0.0, 375.0, -25.0]) && near3(after["Top rail"].1, [600.0, 425.0, 25.0]), "{after:?}");
    let params = json!({"sketch": "Frame", "profile": bigger, "body_name": "Rail"});
    run(&mut s, "timeline.redefine", json!({"feature": fid, "command": "frame.member", "params": params}));
    assert_eq!(boxes(&mut s).into_keys().collect::<Vec<_>>(), ["Rail", "Rail (2)", "Rail (3)", "Rail (4)"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(boxes(&mut s).into_keys().collect::<Vec<_>>(), names);
}

/// A 300 mm post up Z from the origin of `profile`, its member body `Post`, made by the feature
/// `Post member` from the 3D sketch `Post path`.
fn capped_post(profile: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Post path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Post path", "name": "Post member", "body_name": "Post", "profile": profile}));
    s
}

/// The face of `body` through `point` facing along `normal`, as the view picks it.
fn face_pick(s: &Session, body: &str, point: [f64; 3], normal: [f64; 3]) -> Value {
    let st = s.model.state();
    let b = st.body(body).unwrap();
    let at = cad_values::Vec3::new(point[0], point[1], point[2]);
    let n = cad_values::Vec3::new(normal[0], normal[1], normal[2]);
    let i = (0..b.body.face_count())
        .find(|i| b.body.planar_face(*i).is_some_and(|pl| pl.normal().dot(n) > 0.999 && (pl.origin - at).dot(n).abs() < 1e-6))
        .unwrap();
    json!({"body": body, "index": i, "face": point})
}

fn square_tube() -> Value {
    json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 0})
}

fn measured(s: &mut Session, name: &str) -> Measured {
    bodies(s).into_iter().find(|b| b.0 == name).unwrap_or_else(|| panic!("no body {name}"))
}

#[test]
fn an_end_cap_is_flush_with_the_outside_unless_offset() {
    let mut s = capped_post(square_tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let r = run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6}));
    assert_eq!(r["created_bodies"], json!(["Post End Cap"]), "{r}");
    // No offset: the plate is the profile's outside, 40 x 40, 6 thick, on top.
    let cap = measured(&mut s, "Post End Cap");
    assert!(rel(cap.1, 40.0 * 40.0 * 6.0) < 1e-9, "{cap:?}");
    assert!(near3(cap.2, [-20.0, -20.0, 300.0]) && near3(cap.3, [20.0, 20.0, 306.0]), "{cap:?}");
    // The bottom end faces down: its cap hangs below the post. Offset by half its thickness of
    // 4: a 36 x 36 plate.
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [bottom], "thickness": 4, "ratio": 0.5}));
    let cap = measured(&mut s, "Post End Cap (2)");
    assert!(near3(cap.2, [-18.0, -18.0, -4.0]) && near3(cap.3, [18.0, 18.0, 0.0]), "{cap:?}");
}

#[test]
fn an_end_cap_goes_on_a_butted_through_end() {
    for corner in ["butt", "auto"] {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": square_tube(), "corner": corner}));
        let (bottom, _) = bottom_and_left(&mut s);
        // The bottom member runs through: its start is cut square at x = -20, not at the line's end.
        let start = face_pick(&s, &bottom.0, [-20.0, -18.5, 0.0], [-1.0, 0.0, 0.0]);
        run(&mut s, "frame.end_cap", json!({"faces": [start], "thickness": 6}));
        let cap = measured(&mut s, &format!("{} End Cap", bottom.0));
        assert!((cap.3[0] + 20.0).abs() < 1e-6 && (cap.2[0] + 26.0).abs() < 1e-6, "{corner}: {cap:?}");
    }
}

#[test]
fn an_inward_end_cap_measures_a_member_as_cut() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": square_tube(), "corner": "butt"}));
    let (bottom, left) = bottom_and_left(&mut s);
    // The 600 member is built 640 long (20 past each end): 620 fits, though its line is 600.
    let start = face_pick(&s, &bottom.0, [-20.0, -18.5, 0.0], [-1.0, 0.0, 0.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [start], "thickness": 620, "direction": "inward"}));
    run(&mut s, "edit.undo", json!({}));
    // 640 does not fit.
    let e = s.execute("frame.end_cap", &json!({"faces": [start], "thickness": 640, "direction": "inward"})).unwrap_err().to_string();
    assert!(e.contains("needs a longer member"), "{e}");
    // The 400 member's end is butted against the bottom member: refused at the face, whatever
    // the thickness.
    let end = face_pick(&s, &left.0, [-18.5, 380.0, 0.0], [0.0, 1.0, 0.0]);
    let e = s.execute("frame.end_cap", &json!({"faces": [end], "thickness": 6, "direction": "inward"})).unwrap_err().to_string();
    assert!(e.contains("not an open end"), "{e}");
}

#[test]
fn an_end_cap_on_a_butted_or_coped_end_is_refused() {
    // Auto's U is fitted, flat on T's near face at y = 380 in square tube.
    for (corner, at) in [("butt", 380.0), ("coped_butt", 20.0), ("auto", 380.0)] {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": square_tube(), "corner": corner}));
        let (_, left) = bottom_and_left(&mut s);
        // U's butted end faces up at y = 380; its cope face, flat on T's near face, down at y = 20.
        let normal = if at > 200.0 { [0.0, 1.0, 0.0] } else { [0.0, -1.0, 0.0] };
        let face = face_pick(&s, &left.0, [-18.5, at, 0.0], normal);
        for direction in ["outward", "inward"] {
            let e = s.execute("frame.end_cap", &json!({"faces": [face], "thickness": 6, "direction": direction})).unwrap_err().to_string();
            assert!(e.contains("not an open end"), "{corner} {direction}: {e}");
        }
    }
}

#[test]
fn an_end_cap_on_a_mitred_end_is_refused() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": square_tube(), "corner": "mitre"}));
    let (bottom, _) = bottom_and_left(&mut s);
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let start = face_pick(&s, &bottom.0, [-19.0, -19.0, 0.0], [-h, h, 0.0]);
    let e = s.execute("frame.end_cap", &json!({"faces": [start], "thickness": 6})).unwrap_err().to_string();
    assert!(e.contains("not square"), "{e}");
}

/// A cap made while another is suppressed doesn't take that one's name: restored, each keeps its
/// own, so what refers to the second cap by name still finds it.
#[test]
fn an_end_cap_made_while_another_is_suppressed_keeps_a_name_of_its_own() {
    let mut s = capped_post(square_tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6, "name": "Top cap"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Top cap"}));
    let r = run(&mut s, "frame.end_cap", json!({"faces": [bottom], "thickness": 4, "name": "Bottom cap"}));
    assert_eq!(r["created_bodies"], json!(["Post End Cap (2)"]), "{r}");
    run(&mut s, "timeline.suppress", json!({"feature": "Top cap", "suppressed": false}));
    // The top cap on top, the bottom one below the post, each under the name it was made with.
    assert!(measured(&mut s, "Post End Cap").2[2] > 299.0);
    assert!(measured(&mut s, "Post End Cap (2)").3[2] < 1e-6);
}

#[test]
fn end_cap_corner_chamfers_cut_each_corner() {
    let mut s = capped_post(square_tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 5, "offset": 2, "chamfer": 4}));
    // 36 x 36 less four 4 x 4 corner triangles.
    let v = measured(&mut s, "Post End Cap").1;
    assert!(rel(v, (36.0 * 36.0 - 4.0 * 8.0) * 5.0) < 1e-9, "{v}");
}

#[test]
fn end_cap_on_a_rounded_tube_keeps_the_rounding_less_the_inset() {
    // Outer radius 6 (twice the wall): inset 3 leaves 34 x 34 with corners of radius 3.
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let before = s.doc.to_json();
    let e = s.execute("frame.end_cap", &json!({"faces": [top.clone()], "thickness": 6, "ratio": 0.5, "chamfer": 2})).unwrap_err().to_string();
    assert!(e.contains("at least the corner rounding"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "frame.end_cap", json!({"faces": [top.clone()], "thickness": 6, "ratio": 0.5}));
    let v = measured(&mut s, "Post End Cap").1;
    assert!(rel(v, (34.0 * 34.0 - (4.0 - PI) * 9.0) * 6.0) < MEASURED, "{v}");
    run(&mut s, "edit.undo", json!({}));
    // A chamfer as long as the rounding cuts it away: four 3 x 3 triangles off the 34 square.
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6, "ratio": 0.5, "chamfer": 3}));
    let v = measured(&mut s, "Post End Cap").1;
    assert!(rel(v, (34.0 * 34.0 - 4.0 * 4.5) * 6.0) < 1e-9, "{v}");
}

#[test]
fn an_end_cap_on_an_i_beam_closes_its_whole_end_square() {
    // An I-beam is open, so its cap is the 50 x 100 rectangle round it, in by 1: 48 x 98.
    let mut s = capped_post(json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7}));
    let post = measured(&mut s, "Post");
    let mid = [(post.2[0] + post.3[0]) / 2.0, (post.2[1] + post.3[1]) / 2.0, 300.0];
    let top = face_pick(&s, "Post", mid, [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6, "offset": 1}));
    let cap = measured(&mut s, "Post End Cap");
    assert!(rel(cap.1, 48.0 * 98.0 * 6.0) < 1e-9, "{cap:?}");
    // A 2 mm chamfer cuts the rectangle's four corners.
    run(&mut s, "edit.undo", json!({}));
    let top = face_pick(&s, "Post", mid, [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top.clone()], "thickness": 6, "offset": 1, "chamfer": 2}));
    let v = measured(&mut s, "Post End Cap").1;
    assert!(rel(v, (48.0 * 98.0 - 4.0 * 2.0) * 6.0) < 1e-9, "{v}");
    // An inset of half the beam's width leaves no plate, and nothing changes.
    run(&mut s, "edit.undo", json!({}));
    let before = s.doc.to_json();
    let e = s.execute("frame.end_cap", &json!({"faces": [top], "thickness": 6, "offset": 25})).unwrap_err().to_string();
    assert!(e.contains("leaves no plate"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn an_inward_end_cap_cuts_the_member_back() {
    let mut s = capped_post(json!({"kind": "round_tube", "diameter": 40, "wall": 3}));
    let ring = PI * (400.0 - 289.0);
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let r = run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 4, "ratio": 0.5, "direction": "inward"}));
    assert_eq!(r["changed_bodies"], json!(["Post"]), "{r}");
    let post = measured(&mut s, "Post");
    assert!(rel(post.1, ring * 296.0) < MEASURED, "{post:?}");
    assert!((post.3[2] - 296.0).abs() < 1e-6, "{post:?}");
    // Radius 20 less an inset of 2, 4 thick, flush with the old end.
    let cap = measured(&mut s, "Post End Cap");
    assert!(rel(cap.1, PI * 18.0 * 18.0 * 4.0) < MEASURED, "{cap:?}");
    assert!((cap.2[2] - 296.0).abs() < 1e-6 && (cap.3[2] - 300.0).abs() < 1e-6, "{cap:?}");
}

/// The post's body moved into a component placed 50 along Y, capped from the top of the design:
/// the cap is authored in the design's frame, the post is stored in its component's. The inward
/// cut is made where the post is, so it is cut back by the cap's thickness, not missed.
fn a_post_in_a_placed_component() -> Session {
    let mut s = capped_post(square_tube());
    let holder = run(&mut s, "component.create", json!({"name": "Holder", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": "Holder:1", "translate": [0, 50, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    std::sync::Arc::make_mut(&mut s.doc).body_components.insert("Post".into(), holder);
    s.refresh();
    s
}

#[test]
fn an_inward_end_cap_cuts_a_member_in_a_placed_component_where_it_stands() {
    let mut s = a_post_in_a_placed_component();
    let post = measured(&mut s, "Post");
    assert!(near3(post.2, [-20.0, 30.0, 0.0]) && near3(post.3, [20.0, 70.0, 300.0]), "{post:?}");
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let top = json!({"body": top["body"], "index": top["index"], "face": [18.5, 50.0, 300.0]});
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 4, "direction": "inward"}));
    // 40 x 40 x 3 tube, 296 long after the cut; the cap 40 x 40 x 4 where the end was.
    let post = measured(&mut s, "Post");
    assert!(near3(post.2, [-20.0, 30.0, 0.0]) && near3(post.3, [20.0, 70.0, 296.0]), "{post:?}");
    assert!(rel(post.1, (1600.0 - 34.0 * 34.0) * 296.0) < 1e-9, "{post:?}");
    let cap = measured(&mut s, "Post End Cap");
    assert!(near3(cap.2, [-20.0, 30.0, 296.0]) && near3(cap.3, [20.0, 70.0, 300.0]), "{cap:?}");
}

/// Moving the occurrence a capped member is placed by rebuilds the cap: the incremental model
/// gives what a model built from scratch does.
#[test]
fn moving_a_capped_members_occurrence_rebuilds_the_cap_as_from_scratch() {
    let mut s = a_post_in_a_placed_component();
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let top = json!({"body": top["body"], "index": top["index"], "face": [18.5, 50.0, 300.0]});
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 4, "direction": "inward"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Holder:1", "translate": [30, 0, 0]}));
    let warm = bodies(&mut s);
    let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let cold = bodies(&mut cold);
    assert_eq!(warm.len(), cold.len(), "{warm:?} vs {cold:?}");
    for (w, c) in warm.iter().zip(&cold) {
        assert!(w.0 == c.0 && rel(w.1, c.1) < 1e-9 && near3(w.2, c.2) && near3(w.3, c.3), "{w:?} vs {c:?}");
    }
}

/// Editing a cap down to its second end leaves that cap its own name: the first end's name goes
/// with the end, so what was set on it (a material, a reference) doesn't move to the other cap.
#[test]
fn an_end_cap_edit_that_drops_an_end_keeps_each_remaining_cap_its_name() {
    let mut s = capped_post(square_tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    let r = run(&mut s, "frame.end_cap", json!({"faces": [top, bottom.clone()], "thickness": 6, "name": "Caps"}));
    assert_eq!(r["created_bodies"], json!(["Post End Cap", "Post End Cap (2)"]), "{r}");
    run(&mut s, "timeline.redefine", json!({"feature": "Caps", "command": "frame.end_cap", "params": {"faces": [bottom], "thickness": 6}}));
    let st = s.model.state();
    assert!(st.body("Post End Cap").is_none(), "{:?}", st.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    drop(st);
    assert!(measured(&mut s, "Post End Cap (2)").3[2] < 1e-6, "the bottom cap keeps its name");
}

/// Editing a cap from one end onto another: the new end's cap is not given the removed end's
/// name, which stays kept back as a renamed body's is.
#[test]
fn an_end_cap_edit_onto_another_end_does_not_hand_it_the_removed_ends_name() {
    let mut s = capped_post(square_tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6, "name": "Cap"}));
    run(&mut s, "timeline.redefine", json!({"feature": "Cap", "command": "frame.end_cap", "params": {"faces": [bottom], "thickness": 6}}));
    assert!(s.model.state().body("Post End Cap").is_none());
    assert!(measured(&mut s, "Post End Cap (2)").3[2] < 1e-6, "the bottom end's cap has a name of its own");
}

/// An end added before one the cap already closes doesn't take that one's name: the kept end's
/// cap keeps it, and the new one is numbered after it.
#[test]
fn an_end_added_before_a_kept_end_leaves_that_cap_its_name() {
    let mut s = capped_post(square_tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [bottom.clone()], "thickness": 6, "name": "Cap"}));
    run(&mut s, "timeline.redefine", json!({"feature": "Cap", "command": "frame.end_cap", "params": {"faces": [top, bottom], "thickness": 6}}));
    assert!(measured(&mut s, "Post End Cap").3[2] < 1e-6, "the bottom cap keeps its name");
    assert!(measured(&mut s, "Post End Cap (2)").2[2] > 299.0, "the new top cap is numbered after it");
}

#[test]
fn end_caps_follow_member_edits_renames_undo_and_reopen() {
    let mut s = capped_post(square_tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top, bottom], "thickness": 6, "ratio": 0.5, "name": "Caps"}));
    run(&mut s, "body.rename", json!({"body": "Post", "name": "Column"}));
    let params = json!({"sketch": "Post path", "body_name": "Column", "profile": {"kind": "rect_tube", "width": 60, "height": 40, "wall": 3, "outer_radius": 0}});
    run(&mut s, "timeline.redefine", json!({"feature": "Post member", "command": "frame.member", "params": params}));
    let cap = measured(&mut s, "Post End Cap");
    assert!(rel(cap.1, 54.0 * 34.0 * 6.0) < 1e-9, "{cap:?}");
    assert!(near3(cap.2, [-27.0, -17.0, 300.0]), "{cap:?}");
    assert!(measured(&mut s, "Post End Cap (2)").2[2] < -5.9);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(rel(reopened.model.state().body("Post End Cap").unwrap().mesh().measure().volume, 54.0 * 34.0 * 6.0) < 1e-7);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().body("Post End Cap").is_none());
    run(&mut s, "edit.redo", json!({}));
    assert!(rel(measured(&mut s, "Post End Cap").1, 34.0 * 34.0 * 6.0) < 1e-9);
}

#[test]
fn end_caps_refuse_bad_picks_and_values_atomically() {
    let mut s = capped_post(square_tube());
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let side = face_pick(&s, "Post", [20.0, 0.0, 150.0], [1.0, 0.0, 0.0]);
    let block = face_pick(&s, "Block", [105.0, 5.0, 10.0], [0.0, 0.0, 1.0]);
    // The same end face picked at another point on it is still the same end.
    let top_again = face_pick(&s, "Post", [0.0, 18.5, 300.0], [0.0, 0.0, 1.0]);
    let good = json!({"faces": [top.clone()], "thickness": 6});
    let cases = [
        (json!({"faces": [side]}), "not an end"),
        (json!({"faces": [block]}), "not on a frame member"),
        (json!({"faces": [top.clone(), top.clone()]}), "twice"),
        (json!({"faces": [top, top_again.clone()]}), "twice"),
        (json!({"faces": [top_again.clone(), top_again], "direction": "inward"}), "twice"),
        (json!({"faces": []}), ""),
        (json!({"offset": 20}), "leaves no plate"),
        (json!({"ratio": 4}), "leaves no plate"),
        (json!({"offset": 1, "ratio": 0.5}), "not both"),
        (json!({"chamfer": 25}), "too large"),
        (json!({"thickness": -1}), "thickness"),
        (json!({"thickness": "1e99 mm"}), ""),
        (json!({"thickness": 0}), "thickness"),
        (json!({"ratio": "-1"}), "ratio"),
        (json!({"direction": "sideways"}), ""),
        (json!({"direction": "inward", "thickness": 300, "offset": 0}), "longer member"),
        (json!({"unsupported": true}), ""),
    ];
    for (change, why) in cases {
        let mut p = good.clone();
        for (k, v) in change.as_object().unwrap() {
            p[k] = v.clone();
        }
        let before = s.doc.to_json();
        let e = s.execute("frame.end_cap", &p).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains(why), "{p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
    // An angle is open too: its cap is the 40 x 40 square round it, in by 1 (half of 2).
    let mut s = capped_post(json!({"kind": "angle", "width": 40, "height": 40, "thickness": 4}));
    let end = face_pick(&s, "Post", [-18.0, -19.0, 300.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [end], "thickness": 2, "ratio": 0.5}));
    let v = measured(&mut s, "Post End Cap").1;
    assert!(rel(v, 38.0 * 38.0 * 2.0) < 1e-9, "{v}");
}

/// Members longer than 810 mm mirrored as bodies measure as their sources, across a named plane
/// and across a plane by origin and normal: SMLib's mirror gave each straight edge as a B-spline
/// 1,234,567 edge lengths long, which the copy's measure refused ("invalid B-rep record: flat
/// arrays", #14413, #15379).
#[test]
fn long_members_mirrored_as_bodies_measure_as_their_sources() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rails"}));
    run(&mut s, "sketch.line", json!({"points": [[100, 0], [100, 1100]]}));
    run(&mut s, "sketch.line", json!({"points": [[300, -200], [300, 1800]]}));
    run(&mut s, "sketch.finish", json!({}));
    let channel = json!({"kind": "channel", "height": 152.4, "width": 76.2, "web": 6.4, "flange": 9, "root_radius": 12.2, "toe_radius": 2.4});
    run(&mut s, "frame.member", json!({"sketch": "Rails", "lines": ["l1"], "profile": channel, "body_name": "Channel"}));
    run(&mut s, "frame.member", json!({"sketch": "Rails", "lines": ["l2"], "profile": tube(), "body_name": "Tube"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Channel", "Tube"], "plane": "YZ"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Channel"], "plane": {"origin": [1000, 0, 0], "normal": [1, 0, 0]}}));
    let bs = bodies(&mut s);
    let get = |name: &str| bs.iter().find(|b| b.0 == name).cloned().unwrap_or_else(|| panic!("no {name} in {bs:?}"));
    for (source, copy, x0) in [("Channel", "Channel (2)", 0.0), ("Tube", "Tube (2)", 0.0), ("Channel", "Channel (3)", 1000.0)] {
        let (a, b) = (get(source), get(copy));
        assert!(rel(b.1, a.1) < 1e-9, "{copy}: volume {} against {}", b.1, a.1);
        // Mirrored in x = x0: x runs the other way, y and z stay.
        assert!(near3(b.2, [2.0 * x0 - a.3[0], a.2[1], a.2[2]]) && near3(b.3, [2.0 * x0 - a.2[0], a.3[1], a.3[2]]), "{copy}: {b:?} from {a:?}");
    }
}

/// A frame member feature mirrors and patterns as a feature: each copy is every member it made,
/// placed by the mirror or the pattern, and the copies follow the member's lines. Mirroring the
/// feature was refused ("cannot be patterned or mirrored yet").
#[test]
fn a_member_feature_mirrors_and_patterns_and_follows_its_lines() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "700 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rails"}));
    run(&mut s, "sketch.line", json!({"points": [[100, 0], [100, "L"]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Rails", "profile": square_tube(), "name": "Rail member", "body_name": "Rail"}));
    run(&mut s, "solid.mirror", json!({"features": ["Rail member"], "plane": "YZ"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Rail member"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 300}));
    let check = |s: &mut Session, length: f64| {
        let bs = bodies(s);
        assert_eq!(bs.len(), 3, "{bs:?}");
        for b in &bs {
            assert!(rel(b.1, 444.0 * length) < 1e-9, "{b:?}");
        }
        let at = |lo: [f64; 3], hi: [f64; 3]| bs.iter().any(|b| near3(b.2, lo) && near3(b.3, hi));
        assert!(at([80.0, 0.0, -20.0], [120.0, length, 20.0]), "the rail: {bs:?}");
        assert!(at([-120.0, 0.0, -20.0], [-80.0, length, 20.0]), "its mirror in x = 0: {bs:?}");
        assert!(at([80.0, 0.0, 280.0], [120.0, length, 320.0]), "its copy 300 up: {bs:?}");
    };
    check(&mut s, 700.0);
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "760 mm"}));
    check(&mut s, 760.0);
}

/// The side of the capped post that faces +X.
fn post_side(s: &Session) -> Value {
    face_pick(s, "Post", [20.0, 0.0, 150.0], [1.0, 0.0, 0.0])
}

fn turn_step(s: &Session) -> &solidcraft_doc::Feature {
    s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMemberTurn { .. })).unwrap()
}

#[test]
fn rotate_member_adds_a_rotate_step() {
    let mut s = capped_post(square_tube());
    let face = post_side(&s);
    let r = run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "30 deg"}));
    assert!(r.to_string().contains("Rotate1"), "{r}");
    let info = run(&mut s, "timeline.inspect", json!({"feature": "Rotate1"}));
    assert!(info.to_string().contains("frame_member_turn"), "{info}");
}

#[test]
fn rotate_member_refuses_a_face_not_on_a_member() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    let face = face_pick(&s, "Cube", [10.0, 5.0, 5.0], [1.0, 0.0, 0.0]);
    let before = s.doc.to_json();
    let e = s.execute("frame.rotate_member", &json!({"face": face, "angle": "30 deg"})).unwrap_err().to_string();
    assert!(e.contains("Select a face of a frame member"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn rotate_step_saves_and_reopens() {
    let mut s = capped_post(square_tube());
    let face = post_side(&s);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "30 deg"}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let (a, b) = (turn_step(&s), turn_step(&reopened));
    let (
        solidcraft_doc::FeatureKind::FrameMemberTurn { member: ma, angle: aa, .. },
        solidcraft_doc::FeatureKind::FrameMemberTurn { member: mb, angle: ab, .. },
    ) = (&a.kind, &b.kind)
    else {
        panic!("not a turn");
    };
    assert_eq!((ma, aa), (mb, ab));
    assert_eq!(aa.as_ref() as &str, "30 deg");
    assert!(!ma.line.is_empty());
}

#[test]
fn a_rotate_step_reports_a_lost_member() {
    let mut s = capped_post(square_tube());
    let face = post_side(&s);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "30 deg"}));
    let step = turn_step(&s).id;
    run(&mut s, "timeline.suppress", json!({"feature": "Post member"}));
    let e = s.model.result(step).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(e.contains("Its frame member is gone"), "{e}");
    run(&mut s, "timeline.suppress", json!({"feature": "Post member", "suppressed": false}));
    assert!(s.model.result(step).is_some_and(|r| r.error.is_none()));
    if let Some(f) = s.doc_mut().feature_mut(step)
        && let solidcraft_doc::FeatureKind::FrameMemberTurn { member, .. } = &mut f.kind
    {
        member.line = "nope".into();
    }
    s.refresh();
    let e = s.model.result(step).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(e.contains("Line `nope` of its frame member is gone"), "{e}");
}

/// A post in the component `Part`, made while `Part` is active, and its side picked through
/// the occurrence.
fn post_in_a_component() -> (Session, Value) {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part"}));
    let occurrence = part["occurrence"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Post path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Post path", "name": "Post member", "body_name": "Post", "profile": square_tube()}));
    let mut face = post_side(&s);
    face["path"] = json!([occurrence]);
    (s, face)
}

#[test]
fn rotate_member_refuses_a_member_in_another_occurrence() {
    let (mut s, face) = post_in_a_component();
    let before = s.doc.to_json();
    let e = s.execute("frame.rotate_member", &json!({"face": face, "angle": "30 deg"})).unwrap_err().to_string();
    assert!(e.contains("not supported yet: rotating a member inside a component"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// With the top level active, a member inside a component is refused as not supported, not with
/// "Activate the member's component" (activating it can't help); the member names the refusal
/// pins on the Frame Member go back with it.
#[test]
fn rotate_member_refuses_a_component_member_with_the_top_level_active() {
    let (mut s, face) = post_in_a_component();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let before = s.doc.to_json();
    let e = s.execute("frame.rotate_member", &json!({"face": face, "angle": "30 deg"})).unwrap_err().to_string();
    assert!(e.contains("not supported yet: rotating a member inside a component"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// A 40 × 40 square tube on the sloped line (0, 0, 0)–(300, 0, 300), its member body `Brace`,
/// made by the feature `Brace member`. Its profile's x runs along world Y.
fn brace() -> Session {
    brace_at("origin")
}

/// [`brace`] with the profile point `anchor` on the line.
fn brace_at(anchor: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Brace path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [300, 0, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Brace path", "name": "Brace member", "body_name": "Brace", "profile": square_tube(), "anchor": anchor}),
    );
    s
}

/// The side of the brace whose outward normal is the profile's x turned `deg` about the line.
fn brace_side(s: &Session, deg: f64) -> Value {
    let t = deg.to_radians();
    let y = [-1.0 / 2f64.sqrt(), 0.0, 1.0 / 2f64.sqrt()];
    let n = [t.det_sin() * y[0], t.det_cos(), t.det_sin() * y[2]];
    face_pick(s, "Brace", [150.0 + 20.0 * n[0], 20.0 * n[1], 150.0 + 20.0 * n[2]], n)
}

fn brace_box(s: &mut Session) -> ([f64; 3], [f64; 3]) {
    let b = measured(s, "Brace");
    (b.2, b.3)
}

fn same_box(a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3])) -> bool {
    near3(a.0, b.0) && near3(a.1, b.1)
}

/// The brace turned once by `angle` from a fresh design.
fn brace_turned(angle: &str) -> ([f64; 3], [f64; 3]) {
    let mut s = brace();
    let face = brace_side(&s, 0.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": angle}));
    brace_box(&mut s)
}

#[test]
fn a_rotate_step_turns_its_member_about_the_profile_centre() {
    let mut s = brace();
    let flat = measured(&mut s, "Brace");
    let face = brace_side(&s, 0.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "45 deg"}));
    let turned = measured(&mut s, "Brace");
    // Square on, the brace is 40 wide across Y; turned 45° its corners stick out 40√2.
    assert!(rel(flat.3[1] - flat.2[1], 40.0) < 1e-9, "{flat:?}");
    assert!(rel(turned.3[1] - turned.2[1], 40.0 * 2f64.sqrt()) < 1e-9, "{turned:?}");
    assert!(rel(turned.1, flat.1) < 1e-9, "{turned:?} vs {flat:?}");
    // It spins about the profile's centre: its centre of mass stays put.
    assert!(near3(turned.4, flat.4), "{turned:?} vs {flat:?}");
}

/// The pivot is the profile's centre wherever the profile sits on the line: a brace laid by its
/// bottom-left corner spins in place, not about the line.
#[test]
fn an_anchored_member_turns_about_its_profile_centre() {
    let mut s = brace_at("bottom_left");
    let flat = measured(&mut s, "Brace");
    // The tube's centre is its centre of mass; its +x side faces +Y, 20 out from it.
    let c = flat.4;
    let face = face_pick(&s, "Brace", [c[0], c[1] + 20.0, c[2]], [0.0, 1.0, 0.0]);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "45 deg"}));
    let turned = measured(&mut s, "Brace");
    assert!(!same_box((turned.2, turned.3), (flat.2, flat.3)), "{turned:?}");
    assert!(near3(turned.4, flat.4), "{turned:?} vs {flat:?}");
}

#[test]
fn rotate_follows_suppress_delete_marker_and_edit() {
    let mut s = brace();
    let flat = brace_box(&mut s);
    let face = brace_side(&s, 0.0);
    run(&mut s, "frame.rotate_member", json!({"face": face.clone(), "angle": "45 deg"}));
    let turned = brace_box(&mut s);
    assert!(!same_box(turned, flat), "{turned:?}");

    run(&mut s, "timeline.suppress", json!({"feature": "Rotate1"}));
    assert!(same_box(brace_box(&mut s), flat), "suppressed");
    run(&mut s, "timeline.suppress", json!({"feature": "Rotate1", "suppressed": false}));
    assert!(same_box(brace_box(&mut s), turned), "unsuppressed");

    let at = s.doc.features.iter().position(|f| f.name == "Rotate1").unwrap();
    run(&mut s, "timeline.rollback", json!({"position": at}));
    assert!(same_box(brace_box(&mut s), flat), "rolled back before the step");
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert!(same_box(brace_box(&mut s), turned), "rolled forward");

    // The edit runs with the step suppressed, so the face is picked on the member as laid.
    run(&mut s, "timeline.redefine", json!({"feature": "Rotate1", "command": "frame.rotate_member", "params": {"face": face, "angle": "0 deg"}}));
    assert!(same_box(brace_box(&mut s), flat), "edited to 0 deg");
    run(&mut s, "timeline.redefine", json!({"feature": "Rotate1", "command": "frame.rotate_member", "params": {"face": face, "angle": "45 deg"}}));
    assert!(same_box(brace_box(&mut s), turned), "edited back to 45 deg");

    run(&mut s, "timeline.delete", json!({"feature": "Rotate1"}));
    assert!(same_box(brace_box(&mut s), flat), "deleted");
}

#[test]
fn the_later_rotate_step_wins() {
    let mut s = brace();
    let face = brace_side(&s, 0.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "20 deg"}));
    let face = brace_side(&s, 20.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "45 deg"}));
    let got = brace_box(&mut s);
    let want = brace_turned("45 deg");
    assert!(same_box(got, want), "{got:?} vs {want:?}");
    assert!(!same_box(got, brace_turned("20 deg")), "the earlier step doesn't win");
}

/// Two steps on the line, the later one's angle broken: the earlier one turns the member, and
/// is the line's turn as the design reads it.
#[test]
fn a_bad_later_rotate_step_leaves_the_earlier_one_standing() {
    let mut s = brace();
    let face = brace_side(&s, 0.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "20 deg"}));
    let face = brace_side(&s, 20.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "45 deg"}));
    let later = s.doc.features.iter().find(|f| f.name == "Rotate2").unwrap().id;
    if let Some(f) = s.doc_mut().feature_mut(later)
        && let solidcraft_doc::FeatureKind::FrameMemberTurn { angle, .. } = &mut f.kind
    {
        *angle = "nope".into();
    }
    s.refresh();
    let frame = s.doc.features.iter().find(|f| f.name == "Brace member").unwrap().id;
    let turns = solidcraft_doc::frame::member_turns(&s.doc, &s.doc.evaluation_values(), solidcraft_doc::FeatureId(frame));
    let angles: Vec<&str> = turns.values().map(|(e, _)| e.as_str()).collect();
    assert_eq!(angles, ["20 deg"]);
    let got = brace_box(&mut s);
    assert!(same_box(got, brace_turned("20 deg")), "{got:?}");
}

#[test]
fn a_rotate_angle_parameter_drives_the_turn() {
    let mut s = brace();
    let flat = brace_box(&mut s);
    run(&mut s, "parameters.add", json!({"name": "tilt", "expression": "20 deg"}));
    let face = brace_side(&s, 0.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "tilt"}));
    let got = brace_box(&mut s);
    assert!(!same_box(got, flat) && same_box(got, brace_turned("20 deg")), "{got:?}");
    run(&mut s, "parameters.change", json!({"name": "tilt", "expression": "40 deg"}));
    let got = brace_box(&mut s);
    let want = brace_turned("40 deg");
    assert!(same_box(got, want), "{got:?} vs {want:?}");
}

/// A unitless parameter that gains an angle unit keeps its number (`30` to `30 rad`): the turn
/// follows the unit all the same.
#[test]
fn a_rotate_angle_parameter_given_a_unit_turns_again() {
    let mut s = brace();
    run(&mut s, "parameters.add", json!({"name": "tilt", "expression": "30", "unit": "none"}));
    let face = brace_side(&s, 0.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "tilt"}));
    let before = brace_box(&mut s);
    run(&mut s, "parameters.change", json!({"name": "tilt", "expression": "30 rad", "unit": "rad"}));
    let got = brace_box(&mut s);
    let want = brace_turned("30 rad");
    assert!(!same_box(got, before) && same_box(got, want), "{before:?} {got:?} vs {want:?}");
}

#[test]
fn a_rotate_step_before_its_frame_turns_nothing() {
    let mut s = brace();
    let flat = brace_box(&mut s);
    let face = brace_side(&s, 0.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "45 deg"}));
    assert!(!same_box(brace_box(&mut s), flat));
    let step = turn_step(&s).id;
    let frame = s.doc.features.iter().position(|f| f.name == "Brace member").unwrap();
    run(&mut s, "timeline.reorder", json!({"feature": "Rotate1", "position": frame, "allow_errors": true}));
    let e = s.model.result(step).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(e.contains("Its frame member must come earlier in the timeline"), "{e}");
    assert!(same_box(brace_box(&mut s), flat));
}

#[test]
fn an_end_cap_follows_a_turned_member() {
    let mut s = capped_post(square_tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6}));
    let face = post_side(&s);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "30 deg"}));
    let post = measured(&mut s, "Post");
    let cap = measured(&mut s, "Post End Cap");
    // Turned 30°, the 40 × 40 section spans 20 (cos 30° + sin 30°) each side in X and Y.
    let half = 20.0 * (30f64.to_radians().det_cos() + 30f64.to_radians().det_sin());
    assert!(near3(post.2, [-half, -half, 0.0]) && near3(post.3, [half, half, 300.0]), "{post:?}");
    assert!(near3([cap.2[0], cap.2[1], 0.0], [post.2[0], post.2[1], 0.0]), "{cap:?} vs {post:?}");
    assert!(near3([cap.3[0], cap.3[1], 0.0], [post.3[0], post.3[1], 0.0]), "{cap:?} vs {post:?}");
    assert!((cap.2[2] - 300.0).abs() < 1e-6 && (cap.3[2] - 306.0).abs() < 1e-6, "{cap:?}");
}

#[test]
fn a_turned_member_keeps_its_face_names() {
    let mut s = capped_post(square_tube());
    let face = post_side(&s);
    let index = face["index"].as_u64().unwrap() as usize;
    let name = solidcraft_doc::naming::face_names(s.model.state().body("Post").unwrap())[index].clone();
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "30 deg"}));
    let st = s.model.state();
    let post = st.body("Post").unwrap();
    let now = solidcraft_doc::naming::face_names(post).iter().position(|n| *n == name).unwrap_or_else(|| panic!("no face {name}"));
    // The same side, turned 30° about Z with the member.
    let t = 30f64.to_radians();
    let n = post.body.planar_face(now).unwrap().normal();
    assert!(near3([n.x, n.y, n.z], [t.det_cos(), t.det_sin(), 0.0]), "{name}: {n:?}");
}

/// A Rotate step whose angle can't be worked out reports it itself; its Frame Member builds as
/// if the step weren't there (Ruling 8).
#[test]
fn a_rotate_step_with_a_bad_angle_errors_alone() {
    let mut s = brace();
    let flat = brace_box(&mut s);
    let face = brace_side(&s, 0.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "45 deg"}));
    assert!(!same_box(brace_box(&mut s), flat));
    let step = turn_step(&s).id;
    let frame = s.doc.features.iter().find(|f| f.name == "Brace member").unwrap().id;
    // Not a number, not an angle, and a parameter the design hasn't got.
    for (bad, says) in [("1 / 0 * 1 deg", ""), ("45 mm", ""), ("nope", "unknown parameter `nope`")] {
        if let Some(f) = s.doc_mut().feature_mut(step)
            && let solidcraft_doc::FeatureKind::FrameMemberTurn { angle, .. } = &mut f.kind
        {
            *angle = bad.into();
        }
        s.refresh();
        let e = s.model.result(step).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(!e.is_empty() && e.contains(says), "{bad}: the step reports its angle: {e}");
        assert!(s.model.result(frame).is_some_and(|r| r.error.is_none()), "{bad}: the frame builds");
        assert!(same_box(brace_box(&mut s), flat), "{bad}: unturned");
    }
}

fn ref_line(s: &mut Session, plane: &str, points: Value) {
    run(s, "sketch.create", json!({"plane": plane, "name": "Ref"}));
    run(s, "sketch.line", json!({"points": points, "ids": ["ref"]}));
    run(s, "sketch.finish", json!({}));
}

/// The brace turned `before` degrees (when given), then its side picked at that turn laid
/// parallel to a line in the XY plane at 45 degrees: the picked side's family (it and its
/// opposite) is perpendicular to the line afterwards.
fn parallel_to_after(before: Option<&str>) {
    let mut s = brace();
    ref_line(&mut s, "XY", json!([[200, -50], [250, 0]]));
    let start: f64 = before.map_or(0.0, |b| b.trim_end_matches(" deg").parse().unwrap());
    if let Some(angle) = before {
        let face = brace_side(&s, 0.0);
        run(&mut s, "frame.rotate_member", json!({"face": face, "angle": angle}));
    }
    let face = brace_side(&s, start);
    run(&mut s, "frame.rotate_member", json!({"face": face, "parallel_to": {"sketch": "Ref", "curve": "ref"}}));
    let step = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMemberTurn { .. })).unwrap();
    let solidcraft_doc::FeatureKind::FrameMemberTurn { angle, .. } = &step.kind else { panic!("not a turn") };
    let deg: f64 = angle.as_ref().trim_end_matches(" deg").parse().unwrap();
    // The nearest turn: within a quarter turn of the previous one.
    assert!(deg - start > -90.0 - 1e-9 && deg - start <= 90.0 + 1e-9, "{angle}");
    // The picked side now faces `deg` round (the turn is absolute); its normal is perpendicular to the line.
    let picked = brace_side(&s, deg);
    let i = picked["index"].as_u64().unwrap() as usize;
    let st = s.model.state();
    let n = st.body("Brace").unwrap().body.planar_face(i).unwrap().normal();
    assert!((n.x + n.y).abs() < 1e-9, "{n:?} after {before:?}");
}

#[test]
fn parallel_to_lines_a_sloped_member_side_up_with_a_line() {
    parallel_to_after(None);
    parallel_to_after(Some("30 deg"));
}

/// A member turned more than a full turn: Parallel To finds the nearest turn to the one it shows,
/// within a quarter turn of its remainder.
#[test]
fn parallel_to_works_from_the_remainder_of_a_full_turn() {
    let mut s = brace();
    ref_line(&mut s, "XY", json!([[200, -50], [250, 0]]));
    let face = brace_side(&s, 0.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "390 deg"}));
    let face = brace_side(&s, 30.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "parallel_to": {"sketch": "Ref", "curve": "ref"}}));
    let step = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMemberTurn { .. })).unwrap();
    let solidcraft_doc::FeatureKind::FrameMemberTurn { angle, .. } = &step.kind else { panic!("not a turn") };
    let deg: f64 = angle.as_ref().trim_end_matches(" deg").parse().unwrap();
    assert!(deg - 30.0 > -90.0 - 1e-9 && deg - 30.0 <= 90.0 + 1e-9, "{angle}");
}

#[test]
fn parallel_to_null_falls_back_to_the_angle() {
    let mut s = brace();
    let face = brace_side(&s, 0.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "30 deg", "parallel_to": null}));
    let solidcraft_doc::FeatureKind::FrameMemberTurn { angle, .. } = &turn_step(&s).kind else { panic!("not a turn") };
    assert_eq!(angle.as_ref() as &str, "30 deg");
}

#[test]
fn rotate_member_refuses_a_member_outside_the_active_component() {
    let mut s = brace();
    let face = brace_side(&s, 0.0);
    run(&mut s, "component.create", json!({"name": "Other"}));
    let before = s.doc.to_json();
    let e = s.execute("frame.rotate_member", &json!({"face": face, "angle": "30 deg"})).unwrap_err().to_string();
    assert!(e.contains("Activate the member's component"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// An edit of a Rotate step can't move it to another member (the dialog opens with the member
/// fixed).
#[test]
fn a_rotate_step_keeps_its_member_through_an_edit() {
    let mut s = brace();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Post path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[-100, 0, 0], [-100, 0, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Post path", "name": "Post member", "body_name": "Post", "profile": square_tube()}));
    let face = brace_side(&s, 0.0);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "30 deg"}));
    let other = face_pick(&s, "Post", [-80.0, 0.0, 150.0], [1.0, 0.0, 0.0]);
    let before = s.doc.to_json();
    let e = s
        .execute("timeline.redefine", &json!({"feature": "Rotate1", "command": "frame.rotate_member", "params": {"face": other, "angle": "30 deg"}}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("A Rotate step keeps its member"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    // `timeline.edit` setting the member's fields straight is refused the same way.
    let post = s.doc.features.iter().find(|f| f.name == "Post member").unwrap().id;
    let e = s.execute("timeline.edit", &json!({"feature": "Rotate1", "set": {"member.feature": post}})).unwrap_err().to_string();
    assert!(e.contains("A Rotate step keeps its member"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// The current turn Parallel To adds its delta to is reduced by whole turns first, as the member
/// is built: a huge turn keeps its delta instead of landing half a turn off.
#[test]
fn parallel_to_reduces_a_huge_current_turn_as_the_member_is_built() {
    use crate::cmd::frame_rotate_member::half_turns;
    use std::f64::consts::TAU;
    for r in [0.0, -PI / 6.0, 190f64.to_radians(), 1e300, -1e300, 1e300f64.to_radians()] {
        let h = half_turns(r);
        assert!((-PI..PI).contains(&h), "{r}: {h}");
        let off = (h - r.rem_euclid(TAU)).rem_euclid(TAU);
        assert!(off < 1e-9 || TAU - off < 1e-9, "{r}: {h} is {off} off the built turn");
    }
    assert!((half_turns(-PI / 6.0) + PI / 6.0).abs() < 1e-12, "-30° stays -30°");
}

#[test]
fn parallel_to_refuses_an_end_face_a_curve_and_a_line_along_the_member() {
    let mut s = brace();
    ref_line(&mut s, "XY", json!([[200, -50], [200, 50]]));
    let h = 1.0 / 2f64.sqrt();
    let end = face_pick(&s, "Brace", [300.0, 18.5, 300.0], [h, 0.0, h]);
    let side = brace_side(&s, 0.0);
    let line = json!({"sketch": "Ref", "curve": "ref"});
    let e = s.execute("frame.rotate_member", &json!({"face": end, "parallel_to": line})).unwrap_err().to_string();
    assert!(e.contains("The member's face must be a flat side"), "{e}");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Round"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "ring"}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("frame.rotate_member", &json!({"face": side, "parallel_to": {"sketch": "Round", "curve": "ring"}})).unwrap_err().to_string();
    assert!(e.contains("Select a straight edge, a sketch line or an axis"), "{e}");
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Along"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, -100]], "ids": ["al"]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("frame.rotate_member", &json!({"face": side, "parallel_to": {"sketch": "Along", "curve": "al"}})).unwrap_err().to_string();
    assert!(e.contains("That line runs along the member: its sides are already parallel to it"), "{e}");
}

/// A post up Z from the origin with `profile`, and sketch lines beside it in the XY plane: `right` (x = 60), `below`
/// (y = -70), `slope` (through (0, 50), rising 5 degrees), `left` (x = -60), `middle` (through the post's centre).
fn post_with_lines(profile: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Post path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Post path", "body_name": "Post", "profile": profile}));
    let rise = 100.0 * 5f64.to_radians().det_tan();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lines"}));
    for (id, points) in [
        ("right", json!([[60, -50], [60, 50]])),
        ("below", json!([[50, -70], [-50, -70]])),
        ("slope", json!([[0, 50], [100, 50.0 + rise]])),
        ("left", json!([[-60, -50], [-60, 50]])),
        ("middle", json!([[-50, -50], [50, 50]])),
    ] {
        run(&mut s, "sketch.line", json!({"points": points, "ids": [id]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn line_of(id: &str) -> Value {
    json!({"sketch": "Lines", "curve": id})
}

fn post_box(s: &mut Session) -> ([f64; 3], [f64; 3]) {
    let b = measured(s, "Post");
    (b.2, b.3)
}

/// Line 1 and Line 2: the turned member moves until its outside just touches both, as long as it was and square to
/// where it stood; another angle then turns it about where it stands.
#[test]
fn rotate_member_moves_the_turned_member_to_touch_two_lines() {
    let mut s = post_with_lines(square_tube());
    let face = face_pick(&s, "Post", [20.0, 0.0, 150.0], [1.0, 0.0, 0.0]);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "30 deg", "line_1": line_of("right"), "line_2": line_of("below")}));
    let half = 20.0 * (30f64.to_radians().det_cos() + 30f64.to_radians().det_sin());
    let (lo, hi) = post_box(&mut s);
    assert!(near3(lo, [60.0 - 2.0 * half, -70.0, 0.0]) && near3(hi, [60.0, 2.0 * half - 70.0, 300.0]), "{lo:?} {hi:?}");
    // Reopened, it stands there still.
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(same_box(post_box(&mut again), (lo, hi)));
    // Another angle on the step keeps its centre.
    let solidcraft_doc::FeatureKind::FrameMemberTurn { move_across, move_up, .. } = turn_step(&s).kind.clone() else { panic!("not a turn") };
    let id = turn_step(&s).id;
    let params = json!({"face": face, "angle": "0 deg", "move_across": move_across.unwrap().to_string(), "move_up": move_up.unwrap().to_string()});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.rotate_member", "params": params}));
    let (lo, hi) = post_box(&mut s);
    assert!(near3(lo, [40.0 - half, half - 90.0, 0.0]) && near3(hi, [80.0 - half, half - 50.0, 300.0]), "{lo:?} {hi:?}");
}

/// One line with Parallel To: the member's side lies on the Parallel To line and its outside touches the other. A
/// rounded tube touches with its corner's arc.
#[test]
fn rotate_member_touches_one_line_and_parallel_to() {
    let mut s = post_with_lines(json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 8}));
    let face = face_pick(&s, "Post", [0.0, 20.0, 150.0], [0.0, 1.0, 0.0]);
    run(&mut s, "frame.rotate_member", json!({"face": face, "parallel_to": line_of("slope"), "line_1": line_of("left")}));
    let (sin, cos) = (5f64.to_radians().det_sin(), 5f64.to_radians().det_cos());
    let half = 12.0 * (cos + sin) + 8.0;
    let (lo, hi) = post_box(&mut s);
    let (x, y) = ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0);
    assert!((lo[0] + 60.0).abs() < 1e-6 && (hi[0] - lo[0] - 2.0 * half).abs() < 1e-6, "{lo:?} {hi:?}");
    // Its flat side lies on the line: the centre is half a side below it, square to it.
    assert!(((50.0 - y) * cos + x * sin - 20.0).abs() < 1e-6, "{x} {y}");
}

/// One line alone moves the member straight to it.
#[test]
fn rotate_member_touches_one_line() {
    let mut s = post_with_lines(square_tube());
    let face = face_pick(&s, "Post", [20.0, 0.0, 150.0], [1.0, 0.0, 0.0]);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "0 deg", "line_2": line_of("right")}));
    assert!(same_box(post_box(&mut s), ([20.0, -20.0, 0.0], [60.0, 20.0, 300.0])));
    // From where it stands now: a later step's lines move it on, and the later step wins.
    let face = face_pick(&s, "Post", [60.0, 0.0, 150.0], [1.0, 0.0, 0.0]);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "0 deg", "line_1": line_of("below")}));
    assert!(same_box(post_box(&mut s), ([20.0, -70.0, 0.0], [60.0, -30.0, 300.0])));
}

/// A move that was a mass, so left the member where it was, moves it once its parameter loses the unit.
#[test]
fn a_move_parameter_that_loses_its_mass_moves_the_member() {
    let mut s = post_with_lines(square_tube());
    run(&mut s, "parameters.add", json!({"name": "by", "expression": "1", "unit": "none"}));
    let face = face_pick(&s, "Post", [20.0, 0.0, 150.0], [1.0, 0.0, 0.0]);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "0 deg", "move_across": "by"}));
    let moved = post_box(&mut s);
    assert!(!same_box(moved, ([-20.0, -20.0, 0.0], [20.0, 20.0, 300.0])), "{moved:?}");
    run(&mut s, "parameters.change", json!({"name": "by", "expression": "1 g", "unit": "g"}));
    assert!(same_box(post_box(&mut s), ([-20.0, -20.0, 0.0], [20.0, 20.0, 300.0])), "{:?}", post_box(&mut s));
    run(&mut s, "parameters.change", json!({"name": "by", "expression": "1", "unit": "none"}));
    assert!(same_box(post_box(&mut s), moved), "{:?}", post_box(&mut s));
}

/// The axes of a part that was moved and not captured yet are where they are shown, for Parallel To and for the lines.
#[test]
fn rotate_member_takes_a_moved_parts_axes_where_they_are_shown() {
    let mut s = post_with_lines(square_tube());
    let part = run(&mut s, "component.create", json!({"name": "Jig", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let o = s.doc.occurrence_of(part).unwrap().id;
    let turn = 30f64.to_radians();
    s.pending_moves.insert(o, crate::doc::rigid(Vec3::X * 60.0, Vec3::ZERO, Vec3::Z, turn));
    let face = face_pick(&s, "Post", [20.0, 0.0, 150.0], [1.0, 0.0, 0.0]);
    let (x, y) = (format!("o:{o}/origin/X"), format!("o:{o}/origin/Y"));
    run(&mut s, "frame.rotate_member", json!({"face": face, "parallel_to": x, "line_1": y}));
    // Against both axes the post's centre is (-20, 20) in the part, 60 along X and turned 30 degrees.
    let (c, n) = (turn.det_cos(), turn.det_sin());
    let (at, half) = ([60.0 - 20.0 * c - 20.0 * n, 20.0 * c - 20.0 * n], 20.0 * (c + n));
    let want = ([at[0] - half, at[1] - half, 0.0], [at[0] + half, at[1] + half, 300.0]);
    assert!(same_box(post_box(&mut s), want), "{:?} {want:?}", post_box(&mut s));
}

/// The Frame Member's own turn of the member adds to the step's angle, and the lines are touched as it then stands.
#[test]
fn rotate_member_touches_lines_with_the_members_own_turn() {
    let mut s = post_with_lines(square_tube());
    let member = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().clone();
    let id = solidcraft_doc::frame::member_line_ids(&s.model.state(), &member.kind).unwrap().remove(0);
    let params = json!({"sketch": "Post path", "body_name": "Post", "profile": square_tube(), "turns": {id: 10}});
    run(&mut s, "timeline.redefine", json!({"feature": member.id, "command": "frame.member", "params": params}));
    let n = [10f64.to_radians().det_cos(), 10f64.to_radians().det_sin(), 0.0];
    let face = face_pick(&s, "Post", [20.0 * n[0], 20.0 * n[1], 150.0], n);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "20 deg", "line_1": line_of("right"), "line_2": line_of("below")}));
    let wide = 40.0 * (30f64.to_radians().det_cos() + 30f64.to_radians().det_sin());
    assert!(same_box(post_box(&mut s), ([60.0 - wide, -70.0, 0.0], [60.0, wide - 70.0, 300.0])), "{:?}", post_box(&mut s));
}

/// What is laid on the member goes with it: its End Cap.
#[test]
fn an_end_cap_follows_a_member_moved_to_its_lines() {
    let mut s = post_with_lines(square_tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 5, "body_name": "Cap"}));
    let cap = bodies(&mut s).into_iter().map(|b| b.0).find(|n| n != "Post").unwrap();
    let face = face_pick(&s, "Post", [20.0, 0.0, 150.0], [1.0, 0.0, 0.0]);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "0 deg", "line_1": line_of("right"), "line_2": line_of("below")}));
    let b = measured(&mut s, &cap);
    assert!(near3(b.2, [20.0, -70.0, 300.0]) && near3(b.3, [60.0, -30.0, 305.0]), "{:?} {:?}", b.2, b.3);
}

#[test]
fn rotate_member_refuses_lines_it_cant_touch() {
    let mut s = post_with_lines(square_tube());
    let face = face_pick(&s, "Post", [20.0, 0.0, 150.0], [1.0, 0.0, 0.0]);
    let before = s.doc.to_json();
    for (one, two, says) in [
        (line_of("right"), line_of("left"), "parallel"),
        (line_of("right"), line_of("middle"), "centre"),
        (json!({"axis": "Z"}), Value::Null, "along the member"),
        (json!({"edge": [1e308, 0, 0]}), Value::Null, "Select a straight edge"),
    ] {
        let p = json!({"face": face, "angle": "0 deg", "line_1": one, "line_2": two});
        let e = s.execute("frame.rotate_member", &p).unwrap_err().to_string();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
    for bad in ["1e9 mm", "nan mm", "nothing"] {
        assert!(s.execute("frame.rotate_member", &json!({"face": face, "angle": "0 deg", "move_across": bad})).is_err(), "{bad}");
        assert_eq!(s.doc.to_json(), before, "{bad}");
    }
}

/// Hostile Rotate Member input is refused, never a panic; a huge finite angle builds the same
/// member as its remainder (a full turn changes nothing).
#[test]
fn rotate_member_hostile_params_never_panic() {
    let mut s = brace();
    let face = brace_side(&s, 0.0);
    let before = s.doc.to_json();
    let mut path_face = face.clone();
    path_face["path"] = json!([1, 2, 3]);
    let mut far_face = face.clone();
    far_face["index"] = json!(999999);
    for p in [
        json!({"face": face, "angle": "nan deg"}),
        json!({"face": far_face, "angle": "30 deg"}),
        json!({"face": path_face, "angle": "30 deg"}),
        json!({"face": face, "parallel_to": {"edge": [1e308, 0, 0]}}),
        json!({"face": face, "angle": "30 deg", "bogus": 1}),
        json!({"face": face}),
    ] {
        assert!(s.execute("frame.rotate_member", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
    // 1e300 deg is finite: accepted, and the member still builds, as the same turn's remainder.
    let huge = brace_turned("1e300 deg");
    let remainder = (1e300_f64.to_radians().rem_euclid(std::f64::consts::TAU)).to_degrees();
    assert!(same_box(huge, brace_turned(&format!("{remainder} deg"))), "{huge:?}");
}

// ---------------------------------------------------------------------------------------------
// Groups: several groups of lines of one profile, each placed and named its own way

/// The rectangle frame's rails (bottom and top) and posts (left and right), by line id.
fn rails_and_posts(s: &Session) -> (Vec<String>, Vec<String>) {
    let rails = vec![line_at_y(s, "Frame", 0.0), line_at_y(s, "Frame", 400.0)];
    let posts = vec![line_at_x(s, "Frame", 0.0), line_at_x(s, "Frame", 600.0)];
    (rails, posts)
}

fn grouped(rails: &[String], posts: &[String]) -> Value {
    json!({"sketch": "Frame", "profile": {"kind": "angle", "width": 60, "height": 40, "thickness": 5}, "groups": [
        {"lines": rails, "anchor": "bottom_left", "body_name": "Rail"},
        {"lines": posts, "anchor": "bottom_left", "angle": "90 deg", "body_name": "Post"},
    ]})
}

#[test]
fn groups_place_and_name_their_members_their_own_way() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (rails, posts) = rails_and_posts(&s);
    run(&mut s, "frame.member", grouped(&rails, &posts));
    let bs = boxes(&mut s);
    assert_eq!(bs.keys().collect::<Vec<_>>(), ["Post", "Post (2)", "Rail", "Rail (2)"], "{bs:?}");
    // Group placement is a command rule: rails keep their 40 mm leg up, while posts turn their
    // 60 mm leg up. Command cases belong here rather than in the retired kernel-case suite.
    let size = |name: &str| {
        let (lo, hi) = bs[name];
        [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]
    };
    for (name, want) in
        [("Rail", [600.0, 60.0, 40.0]), ("Rail (2)", [600.0, 60.0, 40.0]), ("Post", [40.0, 400.0, 60.0]), ("Post (2)", [40.0, 400.0, 60.0])]
    {
        assert!(near3(size(name), want), "{name}: {:?} {bs:?}", size(name));
    }
    assert!(bs.values().all(|(lo, _)| lo[2].abs() < 1e-6), "the bottom-left anchor keeps every heel on z = 0: {bs:?}");
    // The 60x40x5 angle has area 60*5 + 35*5, plus its r=5 root round and minus two r=2.5 toes.
    let area = 475.0 + 12.5 * (1.0 - PI / 4.0);
    let volume = total_volume(&mut s);
    assert!(rel(volume, area * 2000.0) < MEASURED, "{volume} vs {}", area * 2000.0);
}

#[test]
fn rotate_member_uses_its_groups_placement_and_preserves_other_members() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Posts path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    for x in [0, 100, 200] {
        run(&mut s, "sketch.line3d", json!({"points": [[x, 0, 0], [x, 0, 300]]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let sketch = s.doc.find_feature("Posts path").unwrap().id;
    let lines: Vec<String> = s.model.state().sketch(sketch).unwrap().sketch.wires.iter().map(|w| w.id.clone()).collect();
    assert_eq!(lines.len(), 3);
    run(
        &mut s,
        "frame.member",
        json!({
            "sketch": "Posts path", "name": "Posts",
            "profile": {"kind": "rect_tube", "width": 60, "height": 40, "wall": 2, "outer_radius": 0},
            "groups": [
                {"lines": [&lines[0]], "body_name": "Flat"},
                {"lines": [&lines[1], &lines[2]], "anchor": "bottom_left", "angle": "90 deg", "mirror": true, "body_name": "Turned"}
            ]
        }),
    );
    let before = boxes(&mut s);
    let side = face_pick(&s, "Turned", [60.0, 30.0, 150.0], [-1.0, 0.0, 0.0]);
    run(&mut s, "frame.rotate_member", json!({"face": side, "angle": "90 deg"}));
    let check = |s: &mut Session| {
        let after = boxes(s);
        for name in ["Flat", "Turned (2)"] {
            assert!(same_box(after[name], before[name]), "{name} must stay put: {after:?}");
        }
        // The group's corner anchor puts its centre at (80, 30). The extra quarter
        // turn exchanges its 40 x 60 bounds for 60 x 40 about that same centre.
        assert!(same_box(after["Turned"], ([50.0, 10.0, 0.0], [110.0, 50.0, 300.0])), "{after:?}");
        let solidcraft_doc::FeatureKind::FrameMemberTurn { member, .. } = &turn_step(s).kind else { panic!("not a turn") };
        let pivot = solidcraft_doc::end_cap::member_pivot(&s.doc, &s.model.state(), member).unwrap();
        assert!(near3([pivot.x, pivot.y, pivot.z], [80.0, 30.0, 150.0]), "{pivot:?}");
    };
    check(&mut s);
    // End caps use member_section as well: the cap must follow the turned group,
    // rather than either the flat group's section or the original corner anchor.
    let top = face_pick(&s, "Turned", [109.0, 30.0, 300.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 4}));
    let check_cap = |s: &mut Session| {
        let cap = measured(s, "Turned End Cap");
        assert!(same_box((cap.2, cap.3), ([50.0, 10.0, 300.0], [110.0, 50.0, 304.0])), "{cap:?}");
    };
    check_cap(&mut s);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut reopened);
    check_cap(&mut reopened);
}

#[test]
fn end_caps_use_each_member_groups_section_placement() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Posts path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    for x in [0, 100] {
        run(&mut s, "sketch.line3d", json!({"points": [[x, 0, 0], [x, 0, 300]]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let sketch = s.doc.find_feature("Posts path").unwrap().id;
    let lines: Vec<String> = s.model.state().sketch(sketch).unwrap().sketch.wires.iter().map(|w| w.id.clone()).collect();
    assert_eq!(lines.len(), 2);
    run(
        &mut s,
        "frame.member",
        json!({
            "sketch": "Posts path", "profile": {"kind": "rect_tube", "width": 60, "height": 40, "wall": 2, "outer_radius": 0},
            "groups": [
                {"lines": [&lines[0]], "body_name": "Flat"},
                {"lines": [&lines[1]], "anchor": "bottom_left", "angle": "90 deg", "mirror": true, "body_name": "Turned"}
            ]
        }),
    );
    let flat = face_pick(&s, "Flat", [29.0, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let turned = face_pick(&s, "Turned", [61.0, 30.0, 300.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [flat, turned], "thickness": 4}));
    let check = |s: &mut Session| {
        for (name, lo, hi) in
            [("Flat End Cap", [-30.0, -20.0, 300.0], [30.0, 20.0, 304.0]), ("Turned End Cap", [60.0, 0.0, 300.0], [100.0, 60.0, 304.0])]
        {
            let cap = measured(s, name);
            assert!(near3(cap.2, lo) && near3(cap.3, hi), "{cap:?}");
            assert!(rel(cap.1, 60.0 * 40.0 * 4.0) < 1e-9, "{cap:?}");
        }
    };
    check(&mut s);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut reopened);
}

/// Each group keeps its own located profile point (`locate`), also after saving and reopening.
#[test]
fn each_group_locates_its_members_by_its_own_profile_point() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rails"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [1000, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 500], [1000, 500]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "frame.member",
        json!({
            "sketch": "Rails", "profile": {"kind": "angle", "width": 60, "height": 40, "thickness": 5},
            "groups": [{"lines": ["l1"], "locate": [0, 0], "body_name": "Heel"}, {"lines": ["l2"], "locate": [10, 5], "body_name": "Offset"}]
        }),
    );
    let check = |s: &mut Session| {
        let bs = boxes(s);
        // [0, 0] puts the angle's heel on its line; [10, 5] moves the profile back 10 across, 5 down.
        assert!(near3(bs["Heel"].0, [0.0, 0.0, 0.0]) && near3(bs["Heel"].1, [1000.0, 60.0, 40.0]), "{bs:?}");
        assert!(near3(bs["Offset"].0, [0.0, 490.0, -5.0]) && near3(bs["Offset"].1, [1000.0, 550.0, 35.0]), "{bs:?}");
    };
    check(&mut s);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut reopened);
}

#[test]
fn one_group_is_saved_as_the_flat_form() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (rails, _) = rails_and_posts(&s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "groups": [{"lines": rails, "mirror": true, "body_name": "Rail"}]}));
    let saved = serde_json::to_value(&s.doc.features.last().unwrap().kind).unwrap();
    assert!(saved.get("groups").is_none(), "{saved}");
    assert_eq!((&saved["lines"], &saved["mirror"], &saved["body_name"]), (&json!(rails), &json!(true), &json!("Rail")));
    assert_eq!(boxes(&mut s).keys().collect::<Vec<_>>(), ["Rail", "Rail (2)"]);
}

#[test]
fn bad_groups_are_refused() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (rails, posts) = rails_and_posts(&s);
    let with = |groups: Value| json!({"sketch": "Frame", "profile": tube(), "groups": groups});
    for (p, why) in [
        (with(json!([])), "`groups`"),
        (with(json!("all")), "`groups`"),
        (with(json!([1, 2])), "`groups`"),
        (with(json!([{"lines": rails}, {}])), "group 2: `lines`"),
        (with(json!([{"lines": rails}, {"lines": []}])), "group 2: `lines`"),
        (with(json!([{"lines": rails}, {"lines": [&posts[0], &posts[0]]}])), "listed twice"),
        (with(json!([{"lines": rails}, {"lines": [&rails[0]]}])), "in two groups"),
        (with(json!([{"lines": rails}, {"lines": posts, "anchor": "middle"}])), "group 2: `anchor`"),
        (with(json!([{"lines": rails}, {"lines": posts, "angle": "a lot"}])), "angle"),
        (with(json!([{"lines": rails}, {"lines": posts, "mirror": "yes"}])), "group 2: `mirror`"),
        (with(json!([{"lines": rails}, {"lines": posts, "body_name": ""}])), "group 2: `body_name`"),
        (with(json!([{"lines": rails}, {"lines": ["nope"]}])), "nope"),
        (json!({"sketch": "Frame", "profile": tube(), "lines": rails, "groups": [{"lines": posts}]}), "not beside"),
        (json!({"sketch": "Frame", "profile": tube(), "mirror": true, "groups": [{"lines": posts}]}), "not beside"),
        (json!({"sketch": "Frame", "profile": tube(), "locate": [0, 0], "groups": [{"lines": posts}]}), "not beside"),
        (with(json!([{"lines": rails}, {"lines": posts, "locate": [1]}])), "group 2: `locate`"),
        (with(json!([{"lines": rails}, {"lines": posts, "locate": [0, 1e9]}])), "group 2: `locate`"),
    ] {
        let err = s.execute("frame.member", &p).unwrap_err().to_string();
        assert!(err.contains(why), "{p}: {err}");
    }
    assert!(bodies(&mut s).is_empty(), "nothing was made");
}

#[test]
fn groups_refuse_flat_continuous_even_without_parameter_checks() {
    for level in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Warn, crate::schema::ParamCheck::Strict] {
        let mut s = Session { param_check: level, ..Session::default() };
        rectangle_frame(&mut s);
        let (rails, posts) = rails_and_posts(&s);
        let before = s.doc.to_json();
        for continuous in [json!(true), json!(false), json!(0), json!("yes")] {
            let mut p = grouped(&rails, &posts);
            p["continuous"] = continuous;
            let err = s.execute("frame.member", &p).unwrap_err().to_string();
            let placement_error = "give `continuous` in each of `groups`, not beside them";
            assert!(err.contains(placement_error), "{p}: {err}");
            assert!(crate::schema::issues("frame.member", &p).iter().any(|i| i.message == placement_error));
            assert_eq!(s.doc.to_json(), before, "a refused call changes nothing");
        }
        // Continuous is a recognized flat key. With groups, only null counts as absent,
        // consistently in the handler and the contract at every parameter-check level.
        let mut p = grouped(&rails, &posts);
        p["continuous"] = Value::Null;
        run(&mut s, "frame.member", p);
    }
}

#[test]
fn groups_refuse_unsupported_finishing_and_pairs_without_changing_the_design() {
    for level in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Warn, crate::schema::ParamCheck::Strict] {
        let mut s = Session { param_check: level, ..Session::default() };
        rectangle_frame(&mut s);
        let (rails, posts) = rails_and_posts(&s);
        let sketch = s.doc.find_feature("Frame").unwrap().id;
        let points: Vec<String> = s.doc.sketch(sketch).unwrap().points.iter().map(|p| p.id.clone()).collect();
        let pair = json!({"a": {"sketch": sketch, "point": points[0]}, "b": {"sketch": sketch, "point": points[1]}});
        let before = s.doc.to_json();
        let mirrored = |p: &mut Value| p["groups"][1]["mirror"] = json!(true);
        for (extra, mirror, want) in [
            // Finishing without a corner type finishes nothing.
            (json!({"flip": true}), false, "only with a corner type"),
            (json!({"fit_ends": true}), false, "only with a corner type"),
            (json!({"coped": true}), false, "only with a corner type"),
            (json!({"gap": "2 mm"}), false, "only with a corner type"),
            (json!({"pairs": [pair]}), false, "not supported yet: frame member groups with point pairs"),
            // Groups finished together share one section.
            (json!({"corner": "mitre"}), true, "not supported yet: corners between mirrored and unmirrored"),
        ] {
            let mut p = grouped(&rails, &posts);
            p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            if mirror {
                mirrored(&mut p);
            }
            let err = s.execute("frame.member", &p).unwrap_err().to_string();
            assert!(err.contains(want), "{p}: {err}");
            assert_eq!(s.doc.to_json(), before, "refusing an unsupported combination is atomic");
        }
    }
}

/// Groups with a corner type are one frame: its corners are finished across the groups, and a
/// corner override between a rail and a post sets that one joint's type, order and gap. A square
/// tube looks the same turned a quarter, so the posts' group turn changes nothing: the grouped
/// frame is the flat frame, member for member, named by its groups.
#[test]
fn groups_with_a_corner_type_finish_their_corners_together() {
    let build = |grouped_lines: bool, extra: Value| {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        let (rails, posts) = rails_and_posts(&s);
        let mut p = if grouped_lines {
            json!({"sketch": "Frame", "profile": tube(), "groups": [
                {"lines": rails, "body_name": "Rail"},
                {"lines": posts, "angle": "90 deg", "body_name": "Post"},
            ]})
        } else {
            json!({"sketch": "Frame", "profile": tube()})
        };
        let corner = json!([{"members": [&posts[0], &rails[0]], "kind": "butt", "gap": "3 mm"}]);
        let extra = if extra == json!("override") { json!({"corner": "mitre", "corners": corner}) } else { extra };
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(&mut s, "frame.member", p);
        let b = bodies(&mut s);
        // (volume, box), by where each member lies: bodies come in group order, flat ones in drawing order.
        let mut got: Vec<(f64, [f64; 3], [f64; 3])> = b.iter().map(|x| (x.1, x.2, x.3)).collect();
        got.sort_by(|a, c| (a.1[0] + a.2[0], a.1[1] + a.2[1]).partial_cmp(&(c.1[0] + c.2[0], c.1[1] + c.2[1])).unwrap());
        (got, b.iter().map(|x| x.0.clone()).collect::<Vec<_>>())
    };
    for extra in [json!({"corner": "mitre"}), json!({"corner": "butt", "gap": "2 mm"}), json!("override")] {
        let (flat, _) = build(false, extra.clone());
        let (joined, names) = build(true, extra.clone());
        for (k, (f, j)) in flat.iter().zip(&joined).enumerate() {
            assert!(rel(j.0, f.0) < 1e-9 && near3(j.1, f.1) && near3(j.2, f.2), "{extra}: member {k}: {j:?} vs flat {f:?}");
        }
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(sorted, ["Post", "Post (2)", "Rail", "Rail (2)"], "{extra}");
    }
    // The override butts the first post against the bottom rail with its own 3 mm gap, unlike a mitre.
    let (mitred, _) = build(true, json!({"corner": "mitre"}));
    let (overridden, _) = build(true, json!("override"));
    assert!(overridden.iter().zip(&mitred).any(|(o, m)| rel(o.0, m.0) > 1e-3), "the override changes that corner: {overridden:?} vs {mitred:?}");
    // Each group keeps its own placement in one frame: the angle rails keep their 40 mm leg up, the
    // posts turned a quarter put their 60 mm leg up, and the mitres shorten nobody's section.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (rails, posts) = rails_and_posts(&s);
    let mut p = grouped(&rails, &posts);
    p["corner"] = json!("mitre");
    run(&mut s, "frame.member", p);
    let bs = boxes(&mut s);
    let size = |name: &str| {
        let (lo, hi) = bs[name];
        [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]
    };
    for (name, across) in [("Rail", [60.0, 40.0]), ("Rail (2)", [60.0, 40.0]), ("Post", [40.0, 60.0]), ("Post (2)", [40.0, 60.0])] {
        let got = size(name);
        let (w, h) = if name.starts_with("Rail") { (got[1], got[2]) } else { (got[0], got[2]) };
        assert!((w - across[0]).abs() < 1e-6 && (h - across[1]).abs() < 1e-6, "{name}: {got:?} {bs:?}");
    }
}

/// Under Auto, round tubes in two groups, the second turned a half turn, build as the same frame
/// unturned: a round tube's section is the same at any turn, so only its seam could differ.
#[test]
fn auto_corners_of_round_tubes_in_a_half_turned_group_build() {
    let round = json!({"kind": "round_tube", "diameter": 40, "wall": 3});
    let build = |posts_angle: &str| {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        let (rails, posts) = rails_and_posts(&s);
        run(
            &mut s,
            "frame.member",
            json!({"sketch": "Frame", "profile": round, "corner": "auto", "groups": [
                {"lines": rails, "body_name": "Rail"},
                {"lines": posts, "angle": posts_angle, "body_name": "Post"},
            ]}),
        );
        let mut got: Vec<(f64, [f64; 3], [f64; 3])> = bodies(&mut s).iter().map(|x| (x.1, x.2, x.3)).collect();
        got.sort_by(|a, c| (a.1[0] + a.2[0], a.1[1] + a.2[1]).partial_cmp(&(c.1[0] + c.2[0], c.1[1] + c.2[1])).unwrap());
        got
    };
    let plain = build("0 deg");
    let turned = build("180 deg");
    assert_eq!(turned.len(), plain.len(), "{turned:?}");
    for (k, (t, p)) in turned.iter().zip(&plain).enumerate() {
        assert!(rel(t.0, p.0) < 1e-6 && near3(t.1, p.1) && near3(t.2, p.2), "member {k}: {t:?} vs unturned {p:?}");
    }
}

#[test]
fn copied_grouped_members_keep_global_names_and_the_surviving_groups_names() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (rails, posts) = rails_and_posts(&s);
    let id = run(&mut s, "frame.member", grouped(&rails, &posts))["feature"].as_u64().unwrap();
    // Copies name bodies by position. Group boundaries must not restart that position.
    s.doc_mut().feature_mut(id).unwrap().body_names = ["Copy Rail A", "Copy Rail B", "Copy Post A", "Copy Post B"].map(String::from).to_vec();
    s.refresh();
    let before = boxes(&mut s);
    assert_eq!(before.keys().map(String::as_str).collect::<Vec<_>>(), ["Copy Post A", "Copy Post B", "Copy Rail A", "Copy Rail B"]);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(boxes(&mut reopened), before);
    let mut p = grouped(&rails, &posts);
    p["groups"] = json!([p["groups"][1].clone()]);
    run(&mut reopened, "timeline.redefine", json!({"feature": id, "command": "frame.member", "params": p}));
    let after = boxes(&mut reopened);
    assert_eq!(after.keys().map(String::as_str).collect::<Vec<_>>(), ["Copy Post A", "Copy Post B"]);
    for name in ["Copy Post A", "Copy Post B"] {
        assert!(same_box(after[name], before[name]), "{name}");
    }
}

#[test]
fn group_rotations_keep_their_parameter_names_after_reordering_or_removing_an_earlier_group() {
    fn rotations(s: &Session, id: u64) -> Vec<(String, String)> {
        let f = s.doc.feature(id).unwrap();
        f.kind
            .inputs()
            .into_iter()
            .zip(&f.param_names)
            .filter(|((label, _, _), _)| *label == "Rotation")
            .map(|((_, expression, _), name)| (name.clone(), expression))
            .collect()
    }
    fn value(s: &mut Session, name: &str) -> f64 {
        let list = run(s, "parameters.list", json!({}));
        list["parameters"].as_array().unwrap().iter().find(|p| p["name"] == name).and_then(|p| p["value"].as_f64()).unwrap()
    }
    for remove_earlier in [false, true] {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        let (rails, posts) = rails_and_posts(&s);
        let mut p = grouped(&rails, &posts);
        p["groups"][0]["angle"] = json!("15 deg");
        run(&mut s, "frame.member", p.clone());
        let id = s.doc.features.last().unwrap().id;
        let names = rotations(&s, id);
        assert_eq!(names.len(), 2);
        for (i, name) in ["RailRotation", "PostRotation"].iter().enumerate() {
            run(&mut s, "parameters.rename", json!({"name": names[i].0, "new_name": name}));
        }
        run(&mut s, "parameters.add", json!({"name": "FollowPost", "expression": "PostRotation", "unit": "deg"}));
        // Reopen before the edit, too: the identity is derived from saved groups and line ids.
        s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let groups = p["groups"].as_array_mut().unwrap();
        if remove_earlier {
            groups.remove(0);
        } else {
            groups.reverse();
            // Line order within the same group does not change its identity either.
            groups[0]["lines"].as_array_mut().unwrap().reverse();
        }
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.member", "params": p}));
        let expected = if remove_earlier {
            vec![("PostRotation".to_string(), "90 deg".to_string())]
        } else {
            vec![("PostRotation".to_string(), "90 deg".to_string()), ("RailRotation".to_string(), "15 deg".to_string())]
        };
        for _ in 0..2 {
            assert_eq!(rotations(&s, id), expected);
            assert_eq!(value(&mut s, "PostRotation"), 90.0);
            assert_eq!(value(&mut s, "FollowPost"), 90.0, "expressions still read the surviving group's angle");
            if !remove_earlier {
                assert_eq!(value(&mut s, "RailRotation"), 15.0);
            }
            s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        }
        run(&mut s, "parameters.change", json!({"name": "PostRotation", "expression": "75 deg"}));
        assert_eq!(rotations(&s, id)[0], ("PostRotation".to_string(), "75 deg".to_string()));
        assert_eq!(value(&mut s, "FollowPost"), 75.0);
    }
}

#[test]
fn a_flat_member_keeps_its_rotation_name_when_its_line_selection_changes() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (rails, posts) = rails_and_posts(&s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "lines": rails, "angle": "15 deg"}));
    let f = s.doc.features.last().unwrap();
    let id = f.id;
    let index = f.kind.inputs().iter().position(|(label, _, _)| *label == "Rotation").unwrap();
    let name = f.param_names[index].clone();
    run(&mut s, "parameters.rename", json!({"name": name, "new_name": "RailRotation"}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": id, "command": "frame.member", "params": {
            "sketch": "Frame", "profile": tube(), "lines": posts, "angle": "30 deg"
        }}),
    );
    let f = s.doc.feature(id).unwrap();
    let inputs = f.kind.inputs();
    let index = inputs.iter().position(|(label, _, _)| *label == "Rotation").unwrap();
    assert_eq!(f.param_names[index], "RailRotation");
    assert_eq!(inputs[index].1, "30 deg");
}

#[test]
fn a_flat_member_keeps_its_named_rotation_and_references_when_switching_path_sketches() {
    fn check(s: &mut Session, id: u64, expression: &str, value: f64) {
        let f = s.doc.feature(id).unwrap();
        let inputs = f.kind.inputs();
        let index = inputs.iter().position(|(label, _, _)| *label == "Rotation").unwrap();
        assert_eq!(f.param_names[index], "MemberRotation");
        assert_eq!(inputs[index].1, expression);
        let list = run(s, "parameters.list", json!({}));
        for name in ["MemberRotation", "FollowRotation"] {
            let row = list["parameters"].as_array().unwrap().iter().find(|p| p["name"] == name).unwrap();
            assert_eq!(row["value"].as_f64(), Some(value), "{name}: {row}");
        }
    }
    let mut s = Session::default();
    rectangle_frame(&mut s);
    // Both paths precede the member in the timeline, so the new path is a valid dependency.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Other frame"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [1000, 0], "p1": [1600, 400]}));
    run(&mut s, "sketch.finish", json!({}));
    let other_path = s.doc.find_feature("Other frame").unwrap().id;
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "angle": "15 deg"}));
    let f = s.doc.features.last().unwrap();
    let id = f.id;
    let index = f.kind.inputs().iter().position(|(label, _, _)| *label == "Rotation").unwrap();
    let name = f.param_names[index].clone();
    run(&mut s, "parameters.rename", json!({"name": name, "new_name": "MemberRotation"}));
    run(&mut s, "parameters.add", json!({"name": "FollowRotation", "expression": "MemberRotation", "unit": "deg"}));
    check(&mut s, id, "15 deg", 15.0);
    s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut s, id, "15 deg", 15.0);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": id, "command": "frame.member", "params": {
            "sketch": "Other frame", "profile": tube(), "angle": "30 deg"
        }}),
    );
    assert!(matches!(&s.doc.feature(id).unwrap().kind,
        solidcraft_doc::FeatureKind::FrameMember { path_sketch, groups, .. }
            if path_sketch.as_ref().is_some_and(|sketch| sketch.0 == other_path) && groups.is_empty()));
    check(&mut s, id, "30 deg", 30.0);
    s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut s, id, "30 deg", 30.0);
    run(&mut s, "parameters.change", json!({"name": "MemberRotation", "expression": "75 deg"}));
    check(&mut s, id, "75 deg", 75.0);
    s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut s, id, "75 deg", 75.0);
}

/// A design's groups survive saving and reopening; an edit keeps every member's name but those of
/// a group given another name, and a member renamed by hand keeps its new name.
#[test]
fn groups_survive_reopening_and_edits_keep_their_names() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (rails, posts) = rails_and_posts(&s);
    run(&mut s, "frame.member", grouped(&rails, &posts));
    let fid = s.doc.features.last().unwrap().id;
    let before = boxes(&mut s);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(boxes(&mut reopened), before);
    run(&mut s, "body.rename", json!({"body": "Post (2)", "name": "Right post"}));
    // Turn the posts back: same names, the rails untouched.
    let mut p = grouped(&rails, &posts);
    p["groups"][1]["angle"] = json!("0 deg");
    run(&mut s, "timeline.redefine", json!({"feature": fid, "command": "frame.member", "params": p.clone()}));
    let after = boxes(&mut s);
    assert_eq!(after.keys().collect::<Vec<_>>(), ["Post", "Rail", "Rail (2)", "Right post"], "{after:?}");
    assert_eq!((after["Rail"], after["Rail (2)"]), (before["Rail"], before["Rail (2)"]));
    assert_ne!(after["Post"], before["Post"], "the post turned");
    // The rails' group renamed: its members take the new name, the posts keep theirs.
    p["groups"][0]["body_name"] = json!("Beam");
    run(&mut s, "timeline.redefine", json!({"feature": fid, "command": "frame.member", "params": p}));
    assert_eq!(boxes(&mut s).keys().collect::<Vec<_>>(), ["Beam", "Beam (2)", "Post", "Right post"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(boxes(&mut s).keys().collect::<Vec<_>>(), ["Post", "Rail", "Rail (2)", "Right post"]);
}

/// A flat feature turned into groups keeps its members' names (no group renamed them).
#[test]
fn a_flat_feature_split_into_groups_keeps_its_names() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (rails, posts) = rails_and_posts(&s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube()}));
    let fid = s.doc.features.last().unwrap().id;
    let before = boxes(&mut s);
    let p = json!({"sketch": "Frame", "profile": tube(), "groups": [{"lines": rails}, {"lines": posts, "anchor": "bottom"}]});
    run(&mut s, "timeline.redefine", json!({"feature": fid, "command": "frame.member", "params": p}));
    let after = boxes(&mut s);
    assert_eq!(after.keys().collect::<Vec<_>>(), before.keys().collect::<Vec<_>>());
    for line in &rails {
        let name = &s.doc.feature(fid).map(|f| f.kind.clone()).and_then(|k| match k {
            solidcraft_doc::FeatureKind::FrameMember { names, .. } => names.get(line).cloned(),
            _ => None,
        });
        let name = name.as_ref().unwrap();
        assert_eq!(after[name], before[name], "the rail {name} stayed put");
    }
}

// ---------------------------------------------------------------------------------------------
// Trim/Extend (frame.trim)

/// A 45 × 45 bar: its volume is 2025 mm² × its length.
/// The member bodies a `frame.member` run made (not every body of the model), in line order.
fn made(r: &Value) -> Vec<String> {
    r["created_bodies"].as_array().unwrap().iter().map(|b| b.as_str().unwrap().to_string()).collect()
}

/// A member of 45 × 45 bar per line, each line its own 3D sketch line (a separate feature per
/// group, so each group's bodies are known by its `body_name`).
fn members_3d(s: &mut Session, name: &str, lines: &[([f64; 3], [f64; 3])]) -> Vec<String> {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    for (a, b) in lines {
        run(s, "sketch.line3d", json!({"points": [a, b]}));
    }
    run(s, "sketch.finish", json!({}));
    made(&run(s, "frame.member", json!({"sketch": name, "profile": bar45(), "body_name": name})))
}

/// The T-slot tower of #4003 in 45 × 45 bar, footprint `w`: 4 uprights 1500 long at the corners,
/// rings of 4 rails (bottoms at 0, 700 and 1455) flush with the outside, and 2 cross members in the
/// middle ring at x = w / 2. Every line runs through its profile's centre, 22.5 in from the
/// outside. Returns (uprights, rails, cross members).
fn tower(s: &mut Session, w: f64) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (c, f) = (22.5, w - 22.5);
    let uprights = members_3d(
        s,
        "Upright",
        &[([c, c, 0.0], [c, c, 1500.0]), ([f, c, 0.0], [f, c, 1500.0]), ([f, f, 0.0], [f, f, 1500.0]), ([c, f, 0.0], [c, f, 1500.0])],
    );
    let mut lines = Vec::new();
    for z in [22.5, 722.5, 1477.5] {
        lines.extend([([c, c, z], [f, c, z]), ([c, f, z], [f, f, z]), ([c, c, z], [c, f, z]), ([f, c, z], [f, f, z])]);
    }
    let rails = members_3d(s, "Rail", &lines);
    let cross = members_3d(s, "Cross", &[([w / 2.0, c, 722.5], [w / 2.0, f, 722.5]), ([w / 2.0 + 100.0, c, 722.5], [w / 2.0 + 100.0, f, 722.5])]);
    (uprights, rails, cross)
}

/// Butt the rails against the uprights, then the cross members against the middle ring's rails
/// along X (the 5th and 6th rails).
fn butt_tower(s: &mut Session, uprights: &[String], rails: &[String], cross: &[String]) -> (Value, Value) {
    let a = run(s, "frame.trim", json!({"members": rails, "to": uprights}));
    let b = run(s, "frame.trim", json!({"members": cross, "to": [rails[4], rails[5]]}));
    (a, b)
}

fn trim_stock(s: &mut Session, name: &str, profile: Value, corner: &str, paths: &[&[[i32; 3]]]) -> Vec<String> {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    for points in paths {
        run(s, "sketch.line3d", json!({"points": points}));
    }
    run(s, "sketch.finish", json!({}));
    made(&run(s, "frame.member", json!({"sketch": name, "profile": profile, "corner": corner, "body_name": name})))
}

fn trim_tube(width: i32) -> Value {
    json!({"kind": "rect_tube", "width": width, "height": width, "wall": 3})
}

fn trim_post(s: &mut Session, profile: Value, x: i32, y: i32) -> String {
    trim_stock(s, "Post", profile, "none", &[&[[x, y, 300], [x, y, 500]]])[0].clone()
}

const T_RAILS: &[&[[i32; 3]]] = &[&[[-300, 0, 0], [300, 0, 0]], &[[0, 25, 0], [0, 300, 0]]];

#[test]
fn corner_trim_stops_the_whole_section_at_level_rails() {
    let split: &[&[[i32; 3]]] = &[&[[0, 0, 0], [300, 0, 0], [600, 0, 0]]];
    let elbow: &[&[[i32; 3]]] = &[&[[300, 0, 0], [0, 0, 0], [0, 300, 0]]];
    let three: &[&[[i32; 3]]] = &[&[[-300, 0, 0], [0, 0, 0]], &[[0, 0, 0], [300, 0, 0]], &[[0, 0, 0], [0, 0, -300]]];
    for (paths, corner, rail, width, x, y) in [
        (three, "none", 50, 50, 4, 3),
        (split, "none", 40, 60, 305, 0),
        (elbow, "none", 50, 50, 5, -5),
        (elbow, "mitre", 50, 50, 5, -5),
        (elbow, "auto", 50, 50, 5, -5),
        (T_RAILS, "none", 50, 60, 0, 0),
    ] {
        let mut s = Session::default();
        let rails = trim_stock(&mut s, "Rail", trim_tube(rail), corner, paths);
        let post = trim_post(&mut s, trim_tube(width), x, y);
        run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
        let (volume, lo, hi) = bar_volume_and_box(&mut s, &post);
        let top = f64::from(rail) / 2.0;
        // Square annulus less the four rounded corners, outside radius 6 and inside radius 3.
        let area = f64::from(width * width - (width - 6).pow(2)) - (4.0 - PI) * (36.0 - 9.0);
        assert!((lo[2] - top).abs() < 1e-6 && (hi[2] - 500.0).abs() < 1e-6, "{paths:?} {corner} {lo:?} {hi:?}");
        assert!(rel(volume, area * (500.0 - top)) < 1e-7, "{volume}");
    }
}

/// A square tube with 3 mm walls and concentric 6 and 3 mm corner radii.
fn check_flat_post(s: &mut Session, post: &str, width: f64, bottom: f64, top: f64) {
    let (volume, lo, hi) = bar_volume_and_box(s, post);
    let area = width.det_powi(2) - (width - 6.0).det_powi(2) - (4.0 - PI) * 27.0;
    assert!((lo[2] - bottom).abs() < 1e-6 && (hi[2] - top).abs() < 1e-6, "{lo:?} {hi:?}");
    assert!(rel(volume, area * (top - bottom)) < 1e-7, "{volume}");
}

#[test]
fn corner_trim_seats_on_the_beam_above_splayed_legs() {
    let paths: &[&[[i32; 3]]] = &[&[[-300, 0, 0], [300, 0, 0]], &[[0, 0, 0], [0, 100, -300]], &[[0, 0, 0], [0, -100, -300]]];
    for (count, y, gap) in [(2, -5, 0), (3, 0, 0), (3, -5, 2)] {
        let mut s = Session::default();
        let rails = trim_stock(&mut s, "Rail", trim_tube(50), "none", &paths[..count]);
        let post = trim_post(&mut s, trim_tube(50), 0, y);
        run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "gap": gap}));
        check_flat_post(&mut s, &post, 50.0, 25.0 + f64::from(gap), 500.0);
        check_corner_trim(&mut s, &post, &rails[..1], f64::from(gap));
    }
}

#[test]
fn corner_trim_seats_on_finite_rafters_that_fall_away_from_the_post() {
    let paths: &[&[[i32; 3]]] = &[&[[300, 0, -150], [0, 0, 0], [0, 300, -150]], &[[0, 0, 0], [-300, 0, -150]], &[[0, 0, 0], [0, -300, -150]]];
    for count in [1, 3] {
        let mut s = Session::default();
        let rails = trim_stock(&mut s, "Rail", trim_tube(50), "none", &paths[..count]);
        let post = trim_post(&mut s, trim_tube(50), 0, 0);
        run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
        assert!(rails.iter().any(|rail| distance(&mut s, &post, rail) == 0.0));
        let st = s.model.state();
        let body = &st.body(&post).unwrap().body;
        for rail in rails {
            let target = &st.body(&rail).unwrap().body;
            assert!(solidcraft_kernel::boolean(body, target, solidcraft_kernel::BoolOp::Intersect).unwrap().is_none());
        }
    }
}

#[test]
fn corner_trim_overhanging_a_split_pipe_keeps_a_flat_reusable_end() {
    let mut s = Session::default();
    let pipe = json!({"kind": "round_tube", "diameter": 50, "wall": 3});
    let rails = trim_stock(&mut s, "Rail", pipe, "none", &[&[[0, 0, 0], [300, 0, 0], [600, 0, 0]]]);
    let post = trim_post(&mut s, trim_tube(60), 305, 0);
    run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
    check_flat_post(&mut s, &post, 60.0, 25.0, 500.0);
    let brace = trim_stock(&mut s, "Brace", trim_tube(30), "none", &[&[[505, 0, 400], [405, 0, 400]]]);
    run(&mut s, "frame.trim", json!({"members": brace, "to": [post]}));
    trim_post_to_level(&mut s, &post, "end", 450);
    let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for f in &opened.doc.features {
        assert_eq!(opened.model.result(f.id).unwrap().error, None, "{}", f.name);
    }
    check_flat_post(&mut opened, &post, 60.0, 25.0, 450.0);
    assert!((bar_volume_and_box(&mut opened, &brace[0]).1[0] - 335.0).abs() < 1e-6);
}

#[test]
fn corner_trim_keeps_a_pipe_fit_on_the_other_end_after_cached_reopen() {
    let mut s = Session::default();
    let pipe = json!({"kind": "round_tube", "diameter": 50, "wall": 3});
    let rails = trim_stock(&mut s, "Rail", pipe, "none", &[&[[0, 0, 0], [300, 0, 0], [600, 0, 0]]]);
    let post = trim_post(&mut s, trim_tube(30), 305, 0);
    run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
    let saved = s.model.saved(&s.doc).unwrap();
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let model = solidcraft_doc::Model::adopt(&doc, &saved).unwrap();
    assert_eq!(model.last_recomputed, 0);
    let mut opened = Session::new(doc);
    opened.model = model;
    trim_post_to_level(&mut opened, &post, "end", 450);
    let (_, lo, hi) = bar_volume_and_box(&mut opened, &post);
    // The two outer walls meet the pipe at sqrt(25² - 15²).
    assert!((lo[2] - 20.0).abs() < 1e-6 && (hi[2] - 450.0).abs() < 1e-6);
    check_corner_trim(&mut opened, &post, &rails, 0.0);
}

#[test]
fn corner_trim_stops_at_the_larger_tube_when_the_smaller_rim_fits_in_its_bore() {
    let mut s = Session::default();
    let mut rails = trim_stock(&mut s, "Big", trim_tube(50), "none", &[&[[0, 0, 0], [300, 0, 0]]]);
    rails.extend(trim_stock(&mut s, "Small", trim_tube(40), "none", &[&[[300, 0, 0], [600, 0, 0]]]));
    let post = trim_post(&mut s, trim_tube(60), 310, 0);
    run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
    check_flat_post(&mut s, &post, 60.0, 25.0, 500.0);
}

#[test]
fn corner_trim_at_a_steep_butt_stops_above_the_leg() {
    for x in [300, 305, 310] {
        let mut s = Session::default();
        let scale = 100.0 / 5.0_f64.det_hypot(300.0);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rails"}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [300, 0, 0], [300.0 + 5.0 * scale, 0, -300.0 * scale]]}));
        run(&mut s, "sketch.finish", json!({}));
        let rails = made(&run(&mut s, "frame.member", json!({"sketch": "Rails", "profile": trim_tube(50), "corner": "butt"})));
        let post = trim_post(&mut s, trim_tube(50), x, 0);
        run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
        check_flat_post(&mut s, &post, 50.0, 25.0, 500.0);
    }
}

#[test]
fn corner_trim_refuses_a_short_post_split_by_the_ridge() {
    let mut s = Session::default();
    let rails = trim_stock(&mut s, "Rail", trim_tube(50), "mitre", &[&[[-200, 0, -150], [0, 0, 0], [200, 0, -150]]]);
    let post = trim_stock(&mut s, "Post", trim_tube(50), "none", &[&[[0, 0, 0], [0, 0, 20]]])[0].clone();
    // The seat rises from 12.5 at either side to 31.25 at the centre, above the top of the post.
    let err = s.execute("frame.trim", &json!({"members": [post], "to": rails, "end": "start"})).unwrap_err().to_string();
    assert!(err.contains("whole end"), "{err}");
    check_flat_post(&mut s, &post, 50.0, 0.0, 20.0);
}

#[test]
fn corner_trim_short_post_uses_only_the_exposed_part_of_the_ridge() {
    let mut s = Session::default();
    let rails = trim_stock(&mut s, "Rail", trim_tube(50), "mitre", &[&[[0, 0, 0], [300, 0, 0], [500, 0, -150]]]);
    let post = trim_stock(&mut s, "Post", trim_tube(50), "none", &[&[[290, 0, 30], [290, 0, 45]]])[0].clone();
    run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "end": "start"}));
    check_corner_trim(&mut s, &post, &rails, 0.0);
    // At x=315 the sloped face reaches 31.25 - 0.75 * 15 = 20.
    let (_, lo, hi) = bar_volume_and_box(&mut s, &post);
    assert!((lo[2] - 20.0).abs() < 1e-6 && (hi[2] - 45.0).abs() < 1e-6);
}

#[test]
fn corner_trim_collapses_neighbouring_level_stops() {
    for (width, y, split) in [(50, 0, true), (60, 0, true), (60, 32, false)] {
        let mut s = Session::default();
        let mut rails = trim_stock(&mut s, "A", trim_tube(30), "none", &[&[[0, 0, 0], [300, 0, 0], [600, 0, 0]]]);
        let other: &[[i32; 3]] = if split { &[[0, 32, 0], [300, 32, 0], [600, 32, 0]] } else { &[[0, 32, 0], [600, 32, 0]] };
        rails.extend(trim_stock(&mut s, "B", trim_tube(30), "none", &[other]));
        let post = trim_post(&mut s, trim_tube(width), 305, y);
        run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
        check_flat_post(&mut s, &post, f64::from(width), 15.0, 500.0);
    }
}

fn trim_pipe() -> Value {
    json!({"kind": "round_tube", "diameter": 50, "wall": 3})
}

#[test]
fn corner_trim_replaces_a_portal_foot_without_changing_its_mitre() {
    for (dz, level) in [(-150, 10), (150, 28)] {
        for portal in [false, true] {
            let mut s = Session::default();
            let rails = trim_stock(&mut s, "Rail", trim_tube(50), "mitre", &[&[[0, 0, 0], [300, 0, 0], [500, 0, dz]]]);
            let points = [[310, 0, 300], [310, 0, 500], [310, 400, 500]];
            let post = trim_stock(&mut s, "Post", trim_tube(50), "mitre", &[&points[..if portal { 3 } else { 2 }]])[0].clone();
            run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "end": "start"}));
            if portal {
                let saved = s.model.saved(&s.doc).unwrap();
                let pieces: Vec<_> = (0..saved.bodies.len()).map(|i| vec![(i, 1 << 20)]).collect();
                let (thinned, _, _) = saved.thinned(&pieces, 0).unwrap();
                let last = solidcraft_doc::Model::adopt_final_only(&s.doc, &thinned).unwrap();
                assert_eq!(last.last_recomputed, 0);
                assert_eq!(last.state().bodies.len(), s.model.state().bodies.len());
                s.model = solidcraft_doc::Model::adopt(&s.doc, &saved).unwrap();
                assert_eq!(s.model.last_recomputed, 0);
            }
            trim_post_to_level(&mut s, &post, "start", level);
            if portal {
                // The mitre adds as much material above the centre as it removes below.
                let (volume, lo, hi) = bar_volume_and_box(&mut s, &post);
                assert!((lo[2] - f64::from(level)).abs() < 1e-6 && (hi[2] - 525.0).abs() < 1e-6);
                assert!(rel(volume, (564.0 - (4.0 - PI) * 27.0) * f64::from(500 - level)) < 1e-7);
            } else {
                check_flat_post(&mut s, &post, 50.0, f64::from(level), 500.0);
            }
        }
    }
}

#[test]
fn corner_trim_keeps_jointed_stock_face_names_after_cached_reopen() {
    let mut s = Session::default();
    let rails = trim_stock(&mut s, "Rail", trim_tube(50), "mitre", &[&[[0, 0, 0], [300, 0, 0], [500, 0, -150]]]);
    let post = trim_stock(&mut s, "Post", trim_tube(50), "mitre", &[&[[310, 0, 300], [310, 0, 500], [310, 400, 500]]])[0].clone();
    let sides = |s: &Session| {
        let names = solidcraft_doc::naming::face_names(s.model.state().body(&post).unwrap());
        [([335.0, 0.0, 400.0], [1.0, 0.0, 0.0]), ([285.0, 0.0, 400.0], [-1.0, 0.0, 0.0])].map(|(point, normal)| {
            let pick = face_pick(s, &post, point, normal);
            names[pick["index"].as_u64().unwrap() as usize].clone()
        })
    };
    let original = sides(&s);
    run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "end": "start"}));
    let saved = s.model.saved(&s.doc).unwrap();
    s.model = solidcraft_doc::Model::adopt(&s.doc, &saved).unwrap();
    assert_eq!(s.model.last_recomputed, 0);
    trim_post_to_level(&mut s, &post, "start", 40);
    assert_eq!(sides(&s), original);
}

#[test]
fn corner_trim_preserves_side_sketches_across_second_trim_and_resize() {
    let dir = tempfile::tempdir().unwrap();
    let profile = json!({"kind": "rect_tube", "width": "W", "height": "W", "wall": 3});
    for (z_end, level) in [(150, 28), (-150, 10)] {
        for x in [290, 300, 310] {
            for corner in ["mitre", "butt"] {
                let mut s = Session::default();
                run(&mut s, "parameters.add", json!({"name": "W", "expression": "50 mm"}));
                let rails = trim_stock(&mut s, "Rail", profile.clone(), corner, &[&[[0, 0, 0], [300, 0, 0], [500, 0, z_end]]]);
                let post = trim_stock(&mut s, "Post", profile.clone(), corner, &[&[[x, 0, 300], [x, 0, 500], [x, 400, 500]]])[0].clone();
                run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "end": "start"}));
                trim_post_to_level(&mut s, &post, "start", level);
                let xf = f64::from(x);
                let faces = [
                    ("PosX", [xf + 25.0, 0.0, 350.0], [1.0, 0.0, 0.0]),
                    ("NegX", [xf - 25.0, 0.0, 350.0], [-1.0, 0.0, 0.0]),
                    ("PosY", [xf, 25.0, 350.0], [0.0, 1.0, 0.0]),
                    ("NegY", [xf, -25.0, 350.0], [0.0, -1.0, 0.0]),
                ];
                for (tag, pt, n) in faces {
                    let pick = face_pick(&s, &post, pt, n);
                    run(&mut s, "sketch.create", json!({"plane": pick, "name": tag}));
                    let plane = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().plane;
                    let ([ox, oy, oz], px, py): ([f64; 3], [f64; 3], [f64; 3]) = (plane.origin.into(), plane.x.into(), plane.y.into());
                    let pn = [px[1] * py[2] - px[2] * py[1], px[2] * py[0] - px[0] * py[2], px[0] * py[1] - px[1] * py[0]];
                    assert!((pn[0] * n[0] + pn[1] * n[1] + pn[2] * n[2] - 1.0).abs() < 1e-6, "{z_end} {x} {corner} {tag}");
                    let at = [pt[0] - ox, pt[1] - oy, pt[2] - oz];
                    let dot = |d: [f64; 3]| at[0] * d[0] + at[1] * d[1] + at[2] * d[2];
                    run(&mut s, "sketch.circle.center", json!({"center": [dot(px), dot(py)], "radius": 4}));
                    run(&mut s, "sketch.finish", json!({}));
                    run(&mut s, "solid.extrude", json!({"sketch": tag, "distance": 5, "operation": "new", "body_name": tag}));
                }
                let path = dir.path().join(format!("c_{z_end}_{x}_{corner}.sc"));
                run(&mut s, "file.save", json!({"path": path}));

                let check = |s: &mut Session, mode: &str| {
                    run(s, "parameters.change", json!({"name": "W", "expression": "56 mm"}));
                    assert_eq!(errors(s), Vec::<(String, String)>::new(), "{mode} {z_end} {x} {corner}");
                    for (tag, expected_lo, expected_hi) in [
                        ("PosX", [xf + 28.0, -4.0, 346.0], [xf + 33.0, 4.0, 354.0]),
                        ("NegX", [xf - 33.0, -4.0, 346.0], [xf - 28.0, 4.0, 354.0]),
                        ("PosY", [xf - 4.0, 28.0, 346.0], [xf + 4.0, 33.0, 354.0]),
                        ("NegY", [xf - 4.0, -33.0, 346.0], [xf + 4.0, -28.0, 354.0]),
                    ] {
                        let (_, lo, hi) = bar_volume_and_box(s, tag);
                        for axis in 0..3 {
                            assert!(
                                (lo[axis] - expected_lo[axis]).abs() < 1e-3 && (hi[axis] - expected_hi[axis]).abs() < 1e-3,
                                "{mode} {z_end} {x} {corner} {tag}: lo={lo:?} hi={hi:?} want {expected_lo:?}..{expected_hi:?}"
                            );
                        }
                    }
                };
                // Check both in-session resize and save -> open -> resize.
                check(&mut s, "live");
                let mut reopened = Session::default();
                run(&mut reopened, "doc.open", json!({"path": path}));
                check(&mut reopened, "reopened");
            }
        }
    }
}

#[test]
fn corner_trim_replays_only_the_opposite_pipe_fit() {
    for corner in ["none", "mitre"] {
        let mut s = Session::default();
        let rails =
            trim_stock(&mut s, "Rail", trim_pipe(), "none", &[&[[0, 0, 0], [300, 0, 0], [600, 0, 0]], &[[0, 0, 800], [300, 0, 800], [600, 0, 800]]]);
        let post = trim_stock(&mut s, "Post", trim_tube(30), corner, &[&[[305, 0, 300], [305, 0, 500]]])[0].clone();
        run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
        let both = bar_volume_and_box(&mut s, &post).0;
        trim_post_to_level(&mut s, &post, "start", 22);
        let (volume, lo, hi) = bar_volume_and_box(&mut s, &post);
        // The two pipe cuts are mirror images about z=400.
        let area = 324.0 - (4.0 - PI) * 27.0;
        assert!(rel(volume, both / 2.0 + area * 378.0) < 1e-7);
        assert!((lo[2] - 22.0).abs() < 1e-6 && (hi[2] - 780.0).abs() < 1e-6);
        check_corner_trim(&mut s, &post, &rails[2..], 0.0);
    }
}

#[test]
fn corner_trim_equal_width_post_on_a_split_pipe_stays_flat_when_extended() {
    for (corner, a, b) in [("mitre", 300, 500), ("none", 30, 45), ("mitre", 30, 45)] {
        let mut s = Session::default();
        let rails = trim_stock(&mut s, "Rail", trim_pipe(), "none", &[&[[0, 0, 0], [300, 0, 0], [600, 0, 0]]]);
        let post = trim_stock(&mut s, "Post", trim_tube(50), corner, &[&[[310, 0, a], [310, 0, b]]])[0].clone();
        run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
        check_flat_post(&mut s, &post, 50.0, 25.0, f64::from(b));
        trim_post_to_level(&mut s, &post, "end", 600);
        check_flat_post(&mut s, &post, 50.0, 25.0, 600.0);
        check_corner_trim(&mut s, &post, &rails, 0.0);
    }
}

#[test]
fn corner_trim_ignores_a_lower_split_rail_in_either_order() {
    for (w, z, gap) in [(50, -5, 0), (60, -200, 0), (60, -5, 2)] {
        let mut s = Session::default();
        let mut rails = trim_stock(&mut s, "Seat", trim_tube(30), "none", &[&[[0, 0, 0], [600, 0, 0]]]);
        rails.extend(trim_stock(&mut s, "Lower", trim_tube(30), "none", &[&[[0, 32, z], [300, 32, z], [600, 32, z]]]));
        if w == 60 {
            rails.reverse();
        }
        let post = trim_post(&mut s, trim_tube(w), 305, 0);
        let r = run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "gap": gap}));
        let warning = r["warning"].as_str().unwrap();
        assert!(warning.contains("Lower") && !warning.contains("Seat"));
        check_flat_post(&mut s, &post, f64::from(w), 15.0 + f64::from(gap), 500.0);
    }
}

#[test]
fn corner_trim_stops_on_a_higher_unsplit_rail_under_the_edge() {
    let mut s = Session::default();
    let mut rails = trim_stock(&mut s, "Lower", trim_tube(30), "none", &[&[[0, 0, 0], [300, 0, 0], [600, 0, 0]]]);
    rails.extend(trim_stock(&mut s, "Seat", trim_tube(30), "none", &[&[[0, 32, 5], [600, 32, 5]]]));
    let post = trim_post(&mut s, trim_tube(50), 305, 0);
    run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
    check_flat_post(&mut s, &post, 50.0, 20.0, 500.0);
    check_corner_trim(&mut s, &post, &rails[2..], 0.0);
}

#[test]
fn corner_trim_stops_on_the_pipe_under_an_offset_wall() {
    let mut s = Session::default();
    let rails = trim_stock(&mut s, "Rail", trim_pipe(), "butt", &[&[[300, 0, 0], [0, 0, 0], [0, 300, 0]]]);
    let post = trim_post(&mut s, trim_tube(20), -12, -12);
    run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
    check_corner_trim(&mut s, &post, &rails[..1], 0.0);
}

#[test]
fn corner_trim_does_not_extend_past_a_pipe_end_or_a_narrower_rail() {
    let mut s = Session::default();
    let rails = trim_stock(&mut s, "Rail", trim_pipe(), "none", &[&[[300, 0, 0], [0, 0, 0], [0, 300, 0]]]);
    let post = trim_post(&mut s, trim_tube(30), 10, -5);
    run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
    check_flat_post(&mut s, &post, 30.0, 25.0, 500.0);
    check_corner_trim(&mut s, &post, &rails, 0.0);

    let mut s = Session::default();
    let mut rails = trim_stock(&mut s, "Small", trim_tube(40), "none", &[&[[0, 0, 0], [300, 0, 0]]]);
    rails.extend(trim_stock(&mut s, "Pipe", trim_pipe(), "none", &[&[[300, 0, 0], [600, 0, 0]]]));
    let post = trim_post(&mut s, trim_tube(50), 305, 0);
    let r = run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
    assert!(r["warning"].as_str().unwrap().contains("Small"));
    check_flat_post(&mut s, &post, 50.0, 25.0, 500.0);
}

#[test]
fn corner_trim_uses_the_higher_side_of_unequal_level_rails_in_an_l() {
    let mut s = Session::default();
    let mut rails = trim_stock(&mut s, "Small", trim_tube(40), "none", &[&[[300, 0, 0], [0, 0, 0]]]);
    rails.extend(trim_stock(&mut s, "Pipe", trim_pipe(), "none", &[&[[0, 0, 0], [0, 300, 0]]]));
    let post = trim_post(&mut s, trim_tube(50), 5, -5);
    let r = run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
    assert!(r["warning"].as_str().unwrap().contains("Small"));
    check_flat_post(&mut s, &post, 50.0, 25.0, 500.0);
    check_corner_trim(&mut s, &post, &rails[1..], 0.0);
}

#[test]
fn corner_trim_refuses_incomplete_body_cuts_and_unsupported_pipe_nodes() {
    for bodies in [true, false] {
        let mut s = Session::default();
        let (to, w, x, y) = if bodies {
            let rails = trim_stock(&mut s, "Rail", trim_tube(50), "none", &[&[[0, 0, 0], [300, 0, 0], [600, 0, 0]]]);
            (json!([{"body": rails[0]}, {"body": rails[1]}]), 60, 305, 0)
        } else {
            let rails = trim_stock(&mut s, "Rail", trim_pipe(), "none", &[&[[0, 0, 0], [300, 0, -150]], &[[0, 0, 0], [0, 300, -150]]]);
            (json!(rails), 50, 4, 3)
        };
        let post = trim_post(&mut s, trim_tube(w), x, y);
        let err = s.execute("frame.trim", &json!({"members": [post], "to": to})).unwrap_err().to_string();
        assert!(err.contains("whole end"), "{err}");
        check_flat_post(&mut s, &post, f64::from(w), 300.0, 500.0);
    }
}

#[test]
fn corner_trim_leaning_post_meets_the_sloping_pipe() {
    let mut s = Session::default();
    let rails = trim_stock(&mut s, "Rail", trim_pipe(), "mitre", &[&[[0, 0, 0], [300, 0, 0], [500, 0, -150]]]);
    let post = trim_stock(&mut s, "Post", trim_tube(50), "none", &[&[[320, 30, 300], [330, 50, 500]]])[0].clone();
    let r = run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
    check_corner_trim(&mut s, &post, &rails[1..], 0.0);
    assert!(distance(&mut s, &post, &rails[0]) > 0.0);
    assert!(r["warning"].as_str().unwrap().contains("`Rail`"));
}

#[test]
fn corner_trim_reports_the_uncut_side_of_an_unmitred_ridge() {
    let mut s = Session::default();
    let rails = trim_stock(&mut s, "Rail", trim_tube(50), "none", &[&[[0, 0, 0], [300, 0, 0], [500, 0, -150]]]);
    let post = trim_post(&mut s, trim_tube(50), 310, 0);
    let r = run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
    let warning = r["warning"].as_str().unwrap();
    assert!(warning.contains(&rails[1]) && !warning.contains("`Rail`"), "{warning}");
    assert!(distance(&mut s, &post, &rails[1]) > 0.0);
    check_flat_post(&mut s, &post, 50.0, 25.0, 500.0);
}

#[test]
fn corner_trim_measures_the_weld_gap_at_the_finite_hip() {
    let mut s = Session::default();
    let rails = trim_stock(&mut s, "Rail", trim_tube(50), "none", &[&[[0, 0, 0], [300, 0, -150]], &[[0, 0, 0], [0, 300, -150]]]);
    let post = trim_post(&mut s, trim_tube(50), 0, 0);
    run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "gap": 2}));
    check_corner_trim(&mut s, &post, &rails, 2.0);
}

#[test]
fn corner_trim_diagonal_brace_on_a_split_pipe_uses_the_common_tangent() {
    let mut s = Session::default();
    let rails = trim_stock(&mut s, "Rail", trim_pipe(), "none", &[&[[0, 0, 0], [300, 0, 0], [600, 0, 0]]]);
    // The 45° centre line crosses z=0 at x=303 and the tangent at x=328.
    let brace = trim_stock(&mut s, "Brace", trim_tube(50), "none", &[&[[453, 0, 150], [653, 0, 350]]]);
    run(&mut s, "frame.trim", json!({"members": brace, "to": rails}));
    let (volume, lo, _) = bar_volume_and_box(&mut s, &brace[0]);
    assert!((lo[2] - 25.0).abs() < 1e-6);
    assert!(rel(volume, (564.0 - (4.0 - PI) * 27.0) * 325.0 * std::f64::consts::SQRT_2) < 1e-7);
    check_corner_trim(&mut s, &brace[0], &rails, 0.0);
}

#[test]
fn corner_trim_square_foot_on_a_split_i_beam_keeps_the_saved_cap_face() {
    let mut s = Session::default();
    let beam = json!({"kind": "i_beam", "height": 60, "width": 50, "web": 5, "flange": 6});
    let rails = trim_stock(&mut s, "Rail", beam, "none", &[&[[0, 0, 0], [300, 0, 0], [600, 0, 0]]]);
    let post = trim_post(&mut s, trim_tube(50), 305, 0);
    let mut single = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let trim = s.doc.features.len();
    run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "gap": 6}));
    run(&mut single, "frame.trim", json!({"members": [post], "to": [rails[1]], "gap": 6}));
    for session in [&mut single, &mut s] {
        check_flat_post(session, &post, 50.0, 36.0, 500.0);
        let foot = face_pick(session, &post, [281.5, 0.0, 36.0], [0.0, 0.0, -1.0]);
        run(session, "frame.end_cap", json!({"faces": [foot], "thickness": 6}));
    }
    // A saved two-target trim used the same extrusion face as the single butt.
    // Keep the old anchor intact as the trim rebuilds against both lengths.
    let mut saved = solidcraft_doc::Document::from_json(&single.doc.to_json()).unwrap();
    saved.features[trim].kind = s.doc.features[trim].kind.clone();
    let mut opened = Session::new(solidcraft_doc::Document::from_json(&saved.to_json()).unwrap());
    for f in &opened.doc.features {
        assert_eq!(opened.model.result(f.id).unwrap().error, None, "{}", f.name);
    }
    check_flat_post(&mut opened, &post, 50.0, 36.0, 500.0);
}

#[test]
fn corner_trim_rounded_sketch_profiles_keep_the_ordinary_butt() {
    for (command, profile, height) in [
        ("sketch.ellipse", json!({"center": [0, 0], "major": [30, 0], "minor_radius": 20, "axes": false}), 20.0),
        ("sketch.slot.center_to_center", json!({"p0": [0, -15], "p1": [0, 15], "width": 40}), 35.0),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Section"}));
        run(&mut s, command, profile);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [300, 0, 0], [600, 0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        let rails = made(&run(&mut s, "frame.member", json!({"sketch": "Rail", "profile_sketch": "Section", "corner": "none", "body_name": "Rail"})));
        let post = trim_post(&mut s, trim_tube(50), 305, 0);
        let r = run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
        let warning = r["warning"].as_str().unwrap();
        assert!(warning.contains("`Rail`") && !warning.contains(&rails[1]), "{warning}");
        check_flat_post(&mut s, &post, 50.0, height, 500.0);
    }
}

#[test]
fn corner_trim_weld_gap_past_an_unmitred_ridge_uses_only_the_slope() {
    let mut s = Session::default();
    let rails = trim_stock(&mut s, "Rail", trim_tube(50), "none", &[&[[0, 0, 0], [300, 0, 0], [500, 0, -150]]]);
    let post = trim_post(&mut s, trim_tube(50), 326, 0);
    let r = run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "gap": 2}));
    let warning = r["warning"].as_str().unwrap();
    assert!(warning.contains("`Rail`") && !warning.contains(&rails[1]), "{warning}");
    // At the right edge x=351 the offset face has 0.6 * 51 + 0.8 * z = 27.
    assert!((bar_volume_and_box(&mut s, &post).1[2] + 4.5).abs() < 1e-6);
    check_corner_trim(&mut s, &post, &rails[1..], 2.0);
}

#[test]
fn corner_trim_a_level_rail_clears_a_neighbouring_ridge_or_pipe() {
    for (z, dz, corner) in [(-5, -150, "mitre"), (0, -150, "mitre"), (0, 0, "none")] {
        for split in [false, true] {
            for (width, gap) in [(50, 0), (50, 2), (60, 0)] {
                let mut s = Session::default();
                let seat: &[[i32; 3]] = if split { &[[0, 0, 0], [300, 0, 0], [600, 0, 0]] } else { &[[0, 0, 0], [600, 0, 0]] };
                let mut rails = trim_stock(&mut s, "Seat", trim_tube(30), "none", &[seat]);
                let profile = if dz == 0 { json!({"kind": "round_tube", "diameter": 30, "wall": 3}) } else { trim_tube(30) };
                rails.extend(trim_stock(&mut s, "Beside", profile, corner, &[&[[0, 32, z], [300, 32, z], [500, 32, z + dz]]]));
                let post = trim_post(&mut s, trim_tube(width), 305, 0);
                for _ in 0..2 {
                    run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "gap": gap}));
                    check_flat_post(&mut s, &post, f64::from(width), 15.0 + f64::from(gap), 500.0);
                    rails.reverse();
                }
            }
        }
    }
}

#[test]
fn corner_trim_an_explicit_seat_limits_the_neighbouring_pipe_cut() {
    for (pick, clearance) in [("face", 1), ("side", 2), ("plane", 2)] {
        for (split, gap) in [(false, 0), (true, 2)] {
            let mut s = Session::default();
            let profile = if pick == "side" { trim_pipe() } else { trim_tube(50) };
            let seat = trim_stock(&mut s, "Seat", profile, "none", &[&[[0, 0, 0], [600, 0, 0]]]);
            let y = 50 + clearance;
            let path = [[0, y, 0], [300, y, 0], [600, y, 0]];
            let whole = [[0, y, 0], [600, y, 0]];
            let beside = trim_stock(&mut s, "Beside", trim_pipe(), "none", &[if split { &path } else { &whole }]);
            let post = trim_post(&mut s, trim_tube(60), 305, 0);
            let target = match pick {
                "face" => {
                    run(
                        &mut s,
                        "solid.hole",
                        json!({"position": [100, 0, 25], "direction": [0, 0, -1], "diameter": 8, "depth": 10, "body": seat[0]}),
                    );
                    json!({"plane": face_pick(&s, &seat[0], [200.0, 0.0, 25.0], [0.0, 0.0, 1.0])})
                }
                "side" => json!({"member": seat[0], "side": "top"}),
                _ => json!({"plane": {"origin": [0, 0, 25], "normal": [0, 0, 1]}}),
            };
            let mut to = vec![target];
            to.extend(beside.iter().map(|name| json!(name)));
            if split {
                to.reverse();
            }
            let result = run(&mut s, "frame.trim", json!({"members": [post], "to": to, "gap": gap}));
            assert!(result["warning"].as_str().is_some_and(|w| w.contains("Beside") && !w.contains("Seat") && !w.contains("target ")), "{result}");
            check_flat_post(&mut s, &post, 60.0, 25.0 + f64::from(gap), 500.0);
            check_corner_trim(&mut s, &post, &seat, f64::from(gap));
            for pipe in beside {
                assert!(distance(&mut s, &post, &pipe) > f64::from(gap));
            }
        }
    }
}

#[test]
fn corner_trim_picked_edge_and_vertex_stop_at_the_drilled_rail() {
    for pick in [json!({"line": {"edge": [200, 19, 25]}}), json!({"point": {"vertex": [0, 19, 25]}})] {
        for (z, gap) in [(0, 0), (0, 2), (6, 0), (6, 2)] {
            let mut s = Session::default();
            let rail = trim_stock(&mut s, "Seat", trim_tube(50), "none", &[&[[0, 0, 0], [600, 0, 0]]]);
            let pipe = trim_stock(&mut s, "Beside", trim_pipe(), "none", &[&[[0, 51, z], [600, 51, z]]]);
            let post = trim_post(&mut s, trim_tube(60), 305, 0);
            run(&mut s, "solid.hole", json!({"position": [100, 0, 25], "direction": [0, 0, -1], "diameter": 8, "depth": 10, "body": rail[0]}));
            run(&mut s, "frame.trim", json!({"members": [post], "to": [pipe[0], pick], "gap": gap}));
            check_flat_post(&mut s, &post, 60.0, 25.0 + f64::from(gap), 500.0);
            check_corner_trim(&mut s, &post, &rail, f64::from(gap));
            assert!(distance(&mut s, &post, &pipe[0]) > f64::from(gap));
        }
    }
}

#[test]
fn corner_trim_picked_slope_stays_when_the_pipe_clears_it() {
    for angle in [-15.0_f64, 15.0] {
        let (sn, cs) = (angle.to_radians().det_sin(), angle.to_radians().det_cos());
        for (pick, gap) in [("face", 0), ("side", 2), ("plane", 2)] {
            let mut s = Session::default();
            let path = [[305.0 - 300.0 * cs, 0.0, -300.0 * sn], [305.0 + 300.0 * cs, 0.0, 300.0 * sn]];
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slope"}));
            run(&mut s, "sketch.options", json!({"sketch_3d": true}));
            run(&mut s, "sketch.line3d", json!({"points": path}));
            run(&mut s, "sketch.finish", json!({}));
            let rail = made(&run(&mut s, "frame.member", json!({"sketch": "Slope", "profile": trim_tube(40), "body_name": "Slope"})));
            let pipe = trim_stock(&mut s, "Beside", trim_pipe(), "none", &[&[[0, 45, -8], [600, 45, -8]]]);
            let post = trim_post(&mut s, trim_tube(60), 305, 0);
            let top = [305.0 - 20.0 * sn, 0.0, 20.0 * cs];
            let target = match pick {
                "face" => json!({"plane": {"face": top}}),
                "side" => json!({"member": rail[0], "side": "top"}),
                _ => json!({"plane": {"origin": top, "normal": [-sn, 0.0, cs]}}),
            };
            run(&mut s, "frame.trim", json!({"members": [post], "to": [target, pipe[0]], "gap": gap}));
            // The top plane is 20 mm from the axis. Its lowest point on the post is 30 mm off centre.
            let (_, lo, _) = bar_volume_and_box(&mut s, &post);
            let bottom = (20.0 + f64::from(gap) - 30.0 * sn.abs()) / cs;
            assert!((lo[2] - bottom).abs() < 1e-6, "{pick} {angle} {lo:?}");
            check_corner_trim(&mut s, &post, &rail, f64::from(gap));
            assert!(distance(&mut s, &post, &pipe[0]) > f64::from(gap));
        }
    }
}

#[test]
fn corner_trim_sloping_plane_beside_a_spliced_square_tube() {
    let angle = 15.0_f64.to_radians();
    let (sn, cs) = (angle.det_sin(), angle.det_cos());
    let normal = Vec3::new(0.0, -sn, cs);
    let plane = cad_values::Plane::from_normal(Vec3::ZERO, normal).unwrap();
    let pick = json!({"plane": {"origin": [305, 0, 0], "normal": [0.0, -sn, cs]}});
    // At y=25..30 the plane rises towards the splice. Raise the tube
    // from well clear, through the weld gap, into the post itself.
    for z in [-32, -16, -12] {
        let mut s = Session::default();
        let rails = trim_stock(&mut s, "Beside", trim_tube(50), "none", &[&[[0, 50, z], [300, 50, z], [600, 50, z]]]);
        let post = trim_post(&mut s, trim_tube(60), 305, 0);
        run(&mut s, "frame.trim", json!({"members": [post], "to": [pick, rails[0], rails[1]], "gap": 2}));
        let state = s.model.state();
        let body = &state.body(&post).unwrap().body;
        let limit = plane.offset(2.0).flipped(false);
        assert!(!solidcraft_kernel::reaches_past_plane(body, &limit, body.tolerance()).unwrap());
        let foot = (0..body.face_count()).filter_map(|i| body.planar_face(i)).find(|p| p.normal().z < -0.9).unwrap();
        assert!(foot.normal().dot(normal) < -1.0 + 1e-12);
        if z == -32 {
            assert!((plane.height(foot.origin) - 2.0).abs() < 1e-6);
            for rail in &rails {
                assert!(distance(&mut s, &post, rail) > 16.0);
            }
        } else {
            assert!(plane.height(foot.origin) > 2.0);
            check_corner_trim(&mut s, &post, &rails, 2.0);
        }
    }
}

#[test]
fn corner_trim_sloping_rail_beside_level_square_tubes() {
    let angle = 15.0_f64.to_radians();
    let (sn, cs) = (angle.det_sin(), angle.det_cos());
    let path = [[305.0 - 300.0 * cs, 0.0, -300.0 * sn], [305.0 + 300.0 * cs, 0.0, 300.0 * sn]];
    let top = |y| [305.0 + 100.0 * cs - 20.0 * sn, y, 100.0 * sn + 20.0 * cs];
    let face = json!({"plane": {"face": top(0.0)}});
    let edge = json!({"line": {"edge": top(14.0)}});
    for pick in [face, json!({"member": "Seat", "side": "top"}), edge, json!("Seat")] {
        for (mitre, gap) in [(false, 0), (true, 2)] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Seat"}));
            run(&mut s, "sketch.options", json!({"sketch_3d": true}));
            run(&mut s, "sketch.line3d", json!({"points": path}));
            run(&mut s, "sketch.finish", json!({}));
            let seat = made(&run(&mut s, "frame.member", json!({"sketch": "Seat", "profile": trim_tube(40), "body_name": "Seat"})));
            let rails = if mitre {
                trim_stock(&mut s, "Beside", trim_tube(50), "mitre", &[&[[0, 49, -12], [305, 49, -12], [305, 349, -12]]])
            } else {
                trim_stock(&mut s, "Beside", trim_tube(50), "none", &[&[[0, 49, -12], [600, 49, -12]], &[[0, -49, -12], [600, -49, -12]]])
            };
            let post = trim_post(&mut s, trim_tube(60), 305, 0);
            run(&mut s, "frame.trim", json!({"members": [post], "to": [rails[0], rails[1], pick], "gap": gap}));
            let gap = f64::from(gap);
            check_corner_trim(&mut s, &post, &seat, gap);
            let (_, lo, _) = bar_volume_and_box(&mut s, &post);
            assert!((lo[2] - (20.0 + gap - 30.0 * sn) / cs).abs() < 1e-6, "{pick} {lo:?}");
            let spare = distance(&mut s, &post, &rails[0]) - gap;
            assert!((0.3..0.5).contains(&spare), "{pick} {spare}");
            assert!(distance(&mut s, &post, &rails[1]) > gap);
        }
    }
}

#[test]
fn corner_trim_whole_slope_touching_a_spliced_pipe() {
    check_slope_beside_pipe(&[[0, 45, -12], [300, 45, -12], [600, 45, -12]], false);
}

#[test]
fn corner_trim_whole_slope_touching_a_clear_pipe() {
    check_slope_beside_pipe(&[[0, 45, -6], [600, 45, -6]], false);
}

#[test]
fn corner_trim_whole_slope_backs_off_for_the_pipe_gap() {
    // The flank reaches z=20 at y=30. The sloping foot clears the
    // pipe there, but falls short of the 2 mm weld gap.
    check_slope_beside_pipe(&[[0, 45, 0], [600, 45, 0]], true);
}

fn check_slope_beside_pipe(path: &[[i32; 3]], pipe_limits: bool) {
    let mut s = Session::default();
    let angle = 4.0_f64.to_radians();
    let (sn, cs) = (angle.det_sin(), angle.det_cos());
    let slope = [[305.0 - 300.0 * cs, 0.0, -300.0 * sn], [305.0 + 300.0 * cs, 0.0, 300.0 * sn]];
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Seat"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": slope}));
    run(&mut s, "sketch.finish", json!({}));
    let mut rails = made(&run(&mut s, "frame.member", json!({"sketch": "Seat", "profile": trim_tube(40), "corner": "none", "body_name": "Seat"})));
    rails.extend(trim_stock(&mut s, "N", trim_pipe(), "none", &[path]));
    let post = trim_post(&mut s, trim_tube(60), 305, 0);
    run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "gap": 2}));
    let (volume, lo, _) = bar_volume_and_box(&mut s, &post);
    let state = s.model.state();
    let body = &state.body(&post).unwrap().body;
    let foot = (0..body.face_count()).filter_map(|i| body.planar_face(i)).find(|p| p.normal().z < -0.9).unwrap();
    assert!(foot.normal().dot(Vec3::new(-sn, 0.0, cs)) < -1.0 + 1e-12);
    let bottom = (22.0 - 30.0 * sn) / cs;
    if pipe_limits {
        assert!(lo[2] > bottom);
        check_corner_trim(&mut s, &post, &rails[1..], 2.0);
        assert!(distance(&mut s, &post, &rails[0]) > 2.0);
    } else {
        // The rail top plus gap is 22 mm along the normal. Symmetry
        // makes the average cut height equal to the height at x=305.
        let area = 60.0 * 60.0 - 54.0 * 54.0 - (4.0 - PI) * 27.0;
        assert!((volume - area * (500.0 - 22.0 / cs)).abs() < 1e-3, "{volume}");
        assert!((lo[2] - bottom).abs() < 1e-6);
        check_corner_trim(&mut s, &post, &rails[..1], 2.0);
        for pipe in &rails[1..] {
            assert!(distance(&mut s, &post, pipe) > 2.0);
        }
    }
}

#[test]
fn corner_trim_picked_slope_stops_early_for_pipe_material_or_a_short_gap() {
    let angle = 15.0_f64.to_radians();
    let plane = json!({"plane": {"origin": [305, 0, 0], "normal": [angle.det_sin(), 0.0, angle.det_cos()]}});
    for (z, gap) in [(0, 0), (-25, 2)] {
        let mut s = Session::default();
        let pipe = trim_stock(&mut s, "Beside", trim_pipe(), "none", &[&[[0, 45, z], [600, 45, z]]]);
        let post = trim_post(&mut s, trim_tube(60), 305, 0);
        run(&mut s, "frame.trim", json!({"members": [post], "to": [plane, pipe[0]], "gap": gap}));
        check_corner_trim(&mut s, &post, &pipe, f64::from(gap));
    }
}

#[test]
fn corner_trim_a_higher_pipe_only_lifts_a_picked_plane_for_clearance() {
    for gap in [0, 2] {
        let mut s = Session::default();
        let pipe = trim_stock(&mut s, "Beside", trim_pipe(), "none", &[&[[0, 52, 12], [600, 52, 12]]]);
        let post = trim_post(&mut s, trim_tube(60), 305, 0);
        let plane = json!({"plane": {"origin": [0, 0, 25], "normal": [0, 0, 1]}});
        run(&mut s, "frame.trim", json!({"members": [post], "to": [pipe[0], plane], "gap": gap}));
        // The nearest wall at y=30 is 22 mm from the pipe axis. The
        // bare pipe clears z=25, but the 2 mm gap needs more than z=27.
        let bottom = if gap == 0 { 25.0 } else { 12.0 + (27.0_f64 * 27.0 - 22.0 * 22.0).sqrt() };
        check_flat_post(&mut s, &post, 60.0, bottom, 500.0);
        assert!(distance(&mut s, &post, &pipe[0]) >= f64::from(gap) - 1e-6);
    }
}

#[test]
fn corner_trim_an_offset_pipe_cannot_lower_the_seat() {
    for (split, gap) in [(false, 0), (false, 2), (true, 2)] {
        let mut s = Session::default();
        let mut rails = trim_stock(&mut s, "Seat", trim_pipe(), "none", &[&[[0, 0, 0], [600, 0, 0]]]);
        let other: &[[i32; 3]] = if split { &[[0, 52, 0], [300, 52, 0], [600, 52, 0]] } else { &[[0, 52, 0], [600, 52, 0]] };
        rails.extend(trim_stock(&mut s, "Beside", trim_pipe(), "none", &[other]));
        let post = trim_post(&mut s, trim_tube(60), 305, 0);
        for _ in 0..2 {
            let r = run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "gap": gap}));
            let warning = r["warning"].as_str().unwrap();
            assert!(warning.contains("Beside") && !warning.contains("Seat"), "{warning}");
            check_flat_post(&mut s, &post, 60.0, 25.0 + f64::from(gap), 500.0);
            check_corner_trim(&mut s, &post, &["Seat".into()], f64::from(gap));
            rails.reverse();
        }
    }
}

#[test]
fn corner_trim_a_pipe_ridge_must_reach_the_post_to_raise_its_foot() {
    for corner in ["mitre", "none", "butt"] {
        for (z, gap) in [(0, 0), (0, 2), (1, 2)] {
            let mut s = Session::default();
            let mut rails = trim_stock(&mut s, "Seat", trim_tube(30), "none", &[&[[0, 0, 0], [600, 0, 0]]]);
            let pipe = json!({"kind": "round_tube", "diameter": 30, "wall": 3});
            rails.extend(trim_stock(&mut s, "Ridge", pipe, corner, &[&[[0, 32, z], [300, 32, z], [500, 32, z - 150]]]));
            let post = trim_post(&mut s, trim_tube(50), 305, 0);
            let r = run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "gap": gap}));
            assert!(r["warning"].as_str().unwrap().contains("Ridge"), "{r}");
            // The nearest wall is 7 mm off the ridge axis. Even at z=1,
            // sqrt(7² + 16²) exceeds the 15 mm radius plus the 2 mm gap.
            check_flat_post(&mut s, &post, 50.0, 15.0 + f64::from(gap), 500.0);
            check_corner_trim(&mut s, &post, &rails[..1], f64::from(gap));
            for rail in &rails[1..] {
                assert!(distance(&mut s, &post, rail) > f64::from(gap));
            }
        }
    }
}

#[test]
fn corner_trim_a_brace_clears_both_lengths_of_a_stepped_chord() {
    for (diameter, wall) in [(50, 5), (40, 3)] {
        let mut s = Session::default();
        let mut rails = trim_stock(&mut s, "First", trim_pipe(), "none", &[&[[0, 0, 0], [300, 0, 0]]]);
        let pipe = json!({"kind": "round_tube", "diameter": diameter, "wall": wall});
        rails.extend(trim_stock(&mut s, "Next", pipe, "none", &[&[[300, 0, 0], [600, 0, 0]]]));
        let brace = trim_stock(&mut s, "Brace", trim_tube(50), "none", &[&[[447, 0, 150], [647, 0, 350]]]);
        run(&mut s, "frame.trim", json!({"members": brace, "to": rails, "gap": 2}));
        assert!((bar_volume_and_box(&mut s, &brace[0]).1[2] - 27.0).abs() < 1e-6);
        check_corner_trim(&mut s, &brace[0], &rails[..1], 2.0);
        assert!((distance(&mut s, &brace[0], &rails[1]) - if diameter == 50 { 2.0 } else { 7.0 }).abs() < 1e-6);
    }
}

#[test]
fn corner_trim_a_brace_at_a_split_chord_clears_the_post_at_the_node() {
    let mut s = Session::default();
    let mut rails = trim_stock(&mut s, "Rail", trim_pipe(), "none", &[&[[0, 0, 0], [300, 0, 0], [600, 0, 0]]]);
    rails.extend(trim_stock(&mut s, "Other", trim_tube(50), "none", &[&[[300, 0, 25], [300, 0, 500]]]));
    let angle = 55.0_f64.to_radians();
    let p = |r: f64| [335.0 + r * angle.det_sin(), 0.0, r * angle.det_cos()];
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Brace"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [p(200.0), p(500.0)]}));
    run(&mut s, "sketch.finish", json!({}));
    let brace = made(&run(&mut s, "frame.member", json!({"sketch": "Brace", "profile": trim_tube(50), "corner": "none"})));
    let r = run(&mut s, "frame.trim", json!({"members": brace, "to": rails, "gap": 2}));
    assert!(r["warning"].as_str().unwrap().contains("Other"), "{r}");
    assert!((bar_volume_and_box(&mut s, &brace[0]).1[2] - 27.0).abs() < 1e-6);
    check_corner_trim(&mut s, &brace[0], &rails[1..2], 2.0);
    assert!(distance(&mut s, &brace[0], &rails[2]) > 2.0);
}

#[test]
fn corner_trim_saved_flat_feet_on_a_split_pipe_keep_their_caps_and_sketches() {
    for profile in [trim_tube(30), json!({"kind": "round_tube", "diameter": 30, "wall": 3})] {
        let mut s = Session::default();
        let rails = trim_stock(&mut s, "Rail", trim_pipe(), "none", &[&[[0, 0, 0], [300, 0, 0], [600, 0, 0]]]);
        let post = trim_post(&mut s, profile, 305, 0);
        let trim = s.doc.features.len();
        let mut both = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        run(&mut both, "frame.trim", json!({"members": [post], "to": rails}));
        // The original trim used only the length under the post's centre.
        // Capture its actual face name, then restore both picks in the saved history.
        run(&mut s, "frame.trim", json!({"members": [post], "to": [rails[1]]}));
        let foot = face_pick(&s, &post, [291.5, 0.0, 25.0], [0.0, 0.0, -1.0]);
        for cap in [true, false] {
            let mut design = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            if cap {
                run(&mut design, "frame.end_cap", json!({"faces": [foot], "thickness": 3}));
            } else {
                run(&mut design, "sketch.create", json!({"plane": foot, "name": "OnFoot"}));
                run(&mut design, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
                run(&mut design, "sketch.finish", json!({}));
            }
            let mut saved = solidcraft_doc::Document::from_json(&design.doc.to_json()).unwrap();
            saved.features[trim].kind = both.doc.features[trim].kind.clone();
            let mut opened = Session::new(solidcraft_doc::Document::from_json(&saved.to_json()).unwrap());
            for f in &opened.doc.features {
                assert_eq!(opened.model.result(f.id).unwrap().error, None, "{}", f.name);
            }
            assert!((bar_volume_and_box(&mut opened, &post).1[2] - 25.0).abs() < 1e-6);
            assert!(rel(bar_volume_and_box(&mut opened, &post).0, bar_volume_and_box(&mut s, &post).0) < 1e-7);
        }
    }
}

#[test]
fn corner_trim_a_saved_sketch_or_cap_keeps_its_foot_when_the_second_length_is_selected() {
    for (rise, portal) in [(150, false), (0, false), (0, true)] {
        let mut s = Session::default();
        let profile = if rise == 0 { trim_pipe() } else { json!({"kind": "i_beam", "height": 60, "width": 50, "web": 5, "flange": 6}) };
        let rails = trim_stock(&mut s, "Rail", profile, "none", &[&[[0, 0, -rise], [300, 0, 0], [600, 0, rise]]]);
        let points = [[310, 0, 300], [310, 0, 500], [310, -400, 500]];
        let post = trim_stock(&mut s, "Post", trim_tube(30), if portal { "mitre" } else { "none" }, &[&points[..if portal { 3 } else { 2 }]]);
        let mut both = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let trim = s.doc.features.len();
        run(&mut both, "frame.trim", json!({"members": [post[0]], "to": rails, "gap": 6}));
        run(&mut s, "frame.trim", json!({"members": [post[0]], "to": [rails[1]], "gap": 6}));
        if rise == 0 {
            let foot = face_pick(&s, &post[0], [296.5, 0.0, 31.0], [0.0, 0.0, -1.0]);
            run(&mut s, "frame.end_cap", json!({"faces": [foot], "thickness": 3}));
        } else {
            let st = s.model.state();
            let b = &st.body(&post[0]).unwrap().body;
            let i = (0..b.face_count()).find(|&i| b.planar_face(i).is_some_and(|p| p.normal().z < -0.5)).unwrap();
            let q = solidcraft_doc::end_cap::face_inside_point(b, i).unwrap();
            run(&mut s, "sketch.create", json!({"plane": {"face": [q.x, q.y, q.z], "index": i, "body": post[0]}}));
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
            run(&mut s, "sketch.finish", json!({}));
        }
        let mut saved = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        saved.features[trim].kind = both.doc.features[trim].kind.clone();
        let mut opened = Session::new(solidcraft_doc::Document::from_json(&saved.to_json()).unwrap());
        for f in &opened.doc.features {
            assert_eq!(opened.model.result(f.id).unwrap().error, None, "{}", f.name);
        }
        assert!(rel(bar_volume_and_box(&mut opened, &post[0]).0, bar_volume_and_box(&mut s, &post[0]).0) < 1e-7);
    }
}

#[test]
fn corner_trim_cap_needs_a_complete_square_end() {
    let mut s = Session::default();
    let rails = trim_stock(&mut s, "Rail", trim_tube(50), "mitre", &[&[[0, 0, 0], [300, 0, 0], [500, 0, 150]]]);
    let post = trim_post(&mut s, trim_tube(50), 290, 0);
    run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
    let foot = face_pick(&s, &post, [266.5, 0.0, 25.0], [0.0, 0.0, -1.0]);
    let err = s.execute("frame.end_cap", &json!({"faces": [foot], "thickness": 6})).unwrap_err().to_string();
    assert!(err.contains("full square end"), "{err}");
    let top = face_pick(&s, &post, [266.5, 0.0, 500.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6}));
}

fn trim_post_to_level(s: &mut Session, post: &str, end: &str, z: i32) {
    let plane = json!({"origin": [0, 0, z], "normal": [0, 0, 1]});
    run(s, "frame.trim", json!({"members": [post], "to": {"plane": plane}, "end": end}));
}

#[test]
fn corner_trim_replaces_only_the_selected_end_of_a_fitted_post() {
    for replace in [true, false] {
        let mut s = Session::default();
        let rails = trim_stock(&mut s, "Rail", trim_tube(50), "mitre", &[&[[0, 0, 0], [300, 0, 0], [500, 0, 150]]]);
        let post = trim_post(&mut s, trim_tube(50), 310, 0);
        run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
        let original = bar_volume_and_box(&mut s, &post).0;
        if replace {
            trim_post_to_level(&mut s, &post, "start", 28);
            check_flat_post(&mut s, &post, 50.0, 28.0, 500.0);
        }
        trim_post_to_level(&mut s, &post, "end", 600);
        if replace {
            check_flat_post(&mut s, &post, 50.0, 28.0, 600.0);
        } else {
            check_corner_trim(&mut s, &post, &rails, 0.0);
            let area = 564.0 - (4.0 - PI) * 27.0;
            assert!(rel(bar_volume_and_box(&mut s, &post).0, original + 100.0 * area) < 1e-7);
        }
    }
}

#[test]
fn corner_trim_keeps_the_post_as_a_target_and_preserves_its_foot_on_reload() {
    let ridge: &[&[[i32; 3]]] = &[&[[0, 0, 0], [300, 0, 0], [500, 0, -150]]];
    for (x, y, corner, paths) in [(0, 10, "none", T_RAILS), (310, 0, "mitre", ridge)] {
        let mut s = Session::default();
        let rails = trim_stock(&mut s, "Rail", trim_tube(50), corner, paths);
        let post = trim_post(&mut s, trim_tube(50), x, y);
        run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
        let (original, lo, _) = bar_volume_and_box(&mut s, &post);
        let brace = trim_stock(&mut s, "Brace", trim_tube(30), "none", &[&[[x + 200, y, 400], [x + 100, y, 400]]]);
        run(&mut s, "frame.trim", json!({"members": brace, "to": [post]}));
        let plane = json!({"origin": [0, 0, 450], "normal": [0, 0, 1]});
        run(&mut s, "frame.trim", json!({"members": [post], "to": {"plane": plane}, "end": "end"}));
        let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for state in [&mut s, &mut opened] {
            for feature in &state.doc.features {
                assert_eq!(state.model.result(feature.id).unwrap().error, None, "{}", feature.name);
            }
            let (_, start, _) = bar_volume_and_box(state, &brace[0]);
            assert!((start[0] - f64::from(x + 25)).abs() < 1e-6);
            let (volume, base, hi) = bar_volume_and_box(state, &post);
            assert!(near3(base, lo) && (hi[2] - 450.0).abs() < 1e-6);
            let area = 2500.0 - 1936.0 - (4.0 - PI) * 27.0;
            assert!(rel(volume, original - 50.0 * area) < 1e-7, "{volume}");
        }
    }
}

#[test]
fn corner_trim_offsets_the_two_planes_to_their_common_seam() {
    for (dz, gap, x) in [(-150, 2, 310), (-150, 10, 310), (-150, 2, 285), (-150, 10, 336), (150, 2, 290), (150, 10, 290)] {
        let mut s = Session::default();
        let rails = trim_stock(&mut s, "Rail", trim_tube(50), "mitre", &[&[[0, 0, 0], [300, 0, 0], [500, 0, dz]]]);
        let post = trim_post(&mut s, trim_tube(50), x, 0);
        let result = run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "gap": gap}));
        assert!(result["warning"].is_null(), "{result}");
        let (volume, lo, _) = bar_volume_and_box(&mut s, &post);
        let d = 25.0 + f64::from(gap);
        let sign = f64::from(dz.signum());
        let state = s.model.state();
        let body = &state.body(&post).unwrap().body;
        for p in (0..body.vertex_count()).filter_map(|i| body.vertex_point(i)).filter(|p| p.z < 100.0) {
            let slope = (d + sign * 0.6 * (p.x - 300.0)) / 0.8;
            let expected = if dz < 0 { d.min(slope) } else { d.max(slope) };
            assert!((p.z - expected).abs() < 1e-6, "{p:?} vs {expected}");
        }
        // z = d and 0.8 z - sign * 0.6 (x - 300) = d meet at x = 300 - sign * d/3.
        // Integrate the slope over the tube to the right of the seam. The rounded
        // corners remove area A and first moment M from each quadrant.
        let a = (1.0 - PI / 4.0) * 27.0;
        let m = 19.0 * a + (216.0 - 27.0) / 6.0;
        let area = 564.0 - 4.0 * a;
        let moment = (50.0 * 625.0 - 44.0 * 484.0) / 2.0 - 2.0 * m;
        if x == 336 {
            // The bare seam misses the left wall, but its offset cuts that wall flat.
            assert!(body.nearest_face(Vec3::new(311.0, 0.0, d)).unwrap().0 < 1e-6);
        } else if x == 285 {
            // Only the last millimetre of the rounded wall reaches the slope.
            assert!((lo[2] - (d - 0.75)).abs() < 1e-6, "{lo:?}");
        } else {
            let offset = f64::from(x - 300) + sign * d / 3.0;
            let want = (500.0 - d) * area - sign * 0.75 * (moment + offset * area / 2.0 + 3.0 * offset * offset);
            assert!(rel(volume, want) < 1e-7, "{dz} {gap}: {volume} vs {want}");
        }
    }
}

#[test]
fn corner_trim_to_angle_rails_leaves_a_sound_round_post() {
    for dz in [-150, 150] {
        let mut s = Session::default();
        let angle = json!({"kind": "angle", "width": 50, "height": 50, "thickness": 5});
        let rails = trim_stock(&mut s, "Rail", angle, "mitre", &[&[[0, 0, 0], [300, 0, 0], [600, 0, dz]]]);
        let post = trim_post(&mut s, json!({"kind": "round_tube", "diameter": 42, "wall": 3}), 310, 0);
        run(&mut s, "frame.trim", json!({"members": [post], "to": rails, "gap": 2}));
        let state = s.model.state();
        let body = &state.body(&post).unwrap().body;
        assert!(body.is_manifold_solid().unwrap() && body.validity().is_empty());
        assert_eq!(body.lumps().unwrap().len(), 1);
    }
}

#[test]
fn a_body_trim_chooses_the_nearer_end_after_the_plane_moves_it() {
    for reverse in [false, true] {
        let mut s = Session::default();
        let bar = members_3d(&mut s, "Bar", &[([0.0, 0.0, 0.0], [1000.0, 0.0, 0.0])]);
        run(&mut s, "solid.box", json!({"length": 10, "width": 200, "height": 100, "corner": [100, -100, -50], "body_name": "Plate"}));
        let mut to = [json!({"plane": {"origin": [-1000, 0, 0], "normal": [1, 0, 0]}}), json!({"body": "Plate"})];
        if reverse {
            to.reverse();
        }
        run(&mut s, "frame.trim", json!({"members": bar, "to": to}));
        let (volume, lo, hi) = bar_volume_and_box(&mut s, &bar[0]);
        assert!((lo[0] + 1000.0).abs() < 1e-6 && (hi[0] - 100.0).abs() < 1e-6);
        assert!(rel(volume, 45.0 * 45.0 * 1100.0) < 1e-9, "{volume}");
    }
}

fn corner_rails(s: &mut Session, profile: &Value, corner: &str, tip: [i32; 2]) -> Vec<String> {
    run(s, "sketch.create", json!({"plane": "XZ"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [300, 0]], "ids": ["rail_flat"]}));
    run(s, "sketch.line", json!({"points": ["rail_flat.end", tip], "ids": ["rail_slope"]}));
    run(s, "sketch.finish", json!({}));
    made(&run(s, "frame.member", json!({"sketch": "Sketch1", "profile": profile, "corner": corner})))
}

fn corner_post(s: &mut Session, profile: &Value, x: i32) -> String {
    run(s, "sketch.create", json!({"plane": "XZ"}));
    run(s, "sketch.line", json!({"points": [[x, -300], [x, -100]]}));
    run(s, "sketch.finish", json!({}));
    made(&run(s, "frame.member", json!({"sketch": "Sketch2", "profile": profile})))[0].clone()
}

fn check_corner_trim(s: &mut Session, post: &str, rails: &[String], gap: f64) {
    let state = s.model.state();
    let body = &state.body(post).unwrap().body;
    assert!(!body.is_mesh() && body.is_manifold_solid().unwrap());
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    for rail in rails {
        let target = &state.body(rail).unwrap().body;
        assert!(solidcraft_kernel::boolean(body, target, solidcraft_kernel::BoolOp::Intersect).unwrap().is_none(), "{rail}");
        // Measure the gap on all trimmed faces, including the radii of a
        // body cope. Also check the reported contact in the zero-gap case.
        let faces = |b: &solidcraft_kernel::Body| (0..b.face_count()).collect::<Vec<_>>();
        let closest = solidcraft_kernel::faces_closest(body, &faces(body), target, &faces(target)).unwrap().unwrap();
        // A cylinder/cylinder intersection on a body cope is fitted to
        // the B-rep's edge tolerance. The planar lands are checked separately.
        let tolerance = (0..body.edge_count()).filter_map(|i| body.edge_tolerance(i)).fold(body.tolerance(), f64::max);
        assert!(closest.exact && (closest.distance - gap).abs() <= tolerance, "{rail}: {closest:?}, expected {gap} ± {tolerance}");
        if gap == 0.0 {
            assert_eq!(distance(s, post, rail), 0.0);
        }
        let i = run(s, "inspect.interference", json!({"bodies": [post, rail]}));
        assert_eq!(i["interferences"], json!([]), "{i}");
    }
}

#[test]
fn a_trim_follows_both_sides_of_a_mitred_corner_in_either_order() {
    let tube = json!({"kind": "rect_tube", "width": 50, "height": 50, "wall": 3});
    let mut previous = None;
    for reverse in [false, true] {
        let mut s = Session::default();
        let mut rails = corner_rails(&mut s, &tube, "mitre", [500, 150]);
        let post = corner_post(&mut s, &tube, 310);
        assert_eq!(post, "Rect Tube 50x50x3 (3)");
        if reverse {
            rails.reverse();
        }
        let result = run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
        assert!(result["warning"].is_null(), "{result}");
        check_corner_trim(&mut s, &post, &rails, 0.0);
        // XZ sketch y points down. The top surfaces meet at x = 300 + 25/3.
        // With u = x - 310 the post length is 275 + 3/4 max(0, u + 5/3).
        // Integrate over the right half of the tube, plus the triangular rise
        // across the two 3 mm walls between the seam and u = 0. Each missing
        // rounded corner has area (1 - pi/4) r² and moment r³/6 about u = 19.
        let missing = (1.0 - PI / 4.0) * (36.0 - 9.0);
        let area = 50.0 * 50.0 - 44.0 * 44.0 - 4.0 * missing;
        let moment = (50.0 * 625.0 - 44.0 * 484.0) / 2.0 - 2.0 * (19.0 * missing + (216.0 - 27.0) / 6.0);
        let offset = 5.0 / 3.0;
        let want = 275.0 * area + 0.75 * (moment + offset * area / 2.0 + 3.0 * offset * offset);
        let (volume, lo, hi) = bar_volume_and_box(&mut s, &post);
        assert!(near3(lo, [285.0, -25.0, 5.0]) && near3(hi, [335.0, 25.0, 300.0]), "{lo:?} {hi:?}");
        assert!(rel(volume, want) < 1e-7, "{volume} vs {want}");
        if let Some(first) = previous {
            assert_eq!(first, (volume, lo, hi));
        }
        previous = Some((volume, lo, hi));
        let saved = s.model.saved(&s.doc).unwrap();
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert_eq!(solidcraft_doc::Model::adopt(&doc, &saved).unwrap().last_recomputed, 0);
    }
}

#[test]
fn a_corner_trim_keeps_a_weld_gap_and_names_an_unused_target() {
    for (cope, gap) in [(false, 2.0), (true, 2.0), (true, 0.0)] {
        let mut s = Session::default();
        let tube = json!({"kind": "rect_tube", "width": 50, "height": 50, "wall": 3});
        let rails = corner_rails(&mut s, &tube, "mitre", [500, 150]);
        let post = corner_post(&mut s, &tube, 310);
        let far = members_3d(&mut s, "Distant", &[([800.0, 0.0, 0.0], [900.0, 0.0, 0.0])]);
        let mut to: Vec<_> = rails.iter().map(|name| if cope { json!({"body": name}) } else { json!(name) }).collect();
        to.push(json!(far[0]));
        let result = run(&mut s, "frame.trim", json!({"members": [post], "to": to, "gap": gap}));
        let warning = result["warning"].as_str().unwrap();
        assert!(warning.contains(&far[0]) && !warning.contains("Rect Tube"), "{result}");
        check_corner_trim(&mut s, &post, &rails, gap);
        // Directly below the two 3 mm walls, the rail tops are z = 25
        // and z = 31.25 - 0.75 (x - 300). Measure normal to each face.
        let state = s.model.state();
        for (rail, point) in rails.iter().zip([Vec3::new(286.5, 0.0, 25.0), Vec3::new(333.5, 0.0, 6.125)]) {
            assert!(state.body(rail).unwrap().body.nearest_face(point).unwrap().0 < 1e-8);
            let d = state.body(&post).unwrap().body.nearest_face(point).unwrap().0;
            assert!((d - gap).abs() < 1e-8, "{rail}: {d} vs {gap}");
        }
    }
}

#[test]
fn a_trim_fits_touching_targets_at_both_ends_and_keeps_single_stops_flat() {
    for corners in [false, true] {
        let mut s = Session::default();
        let mut lines = Vec::new();
        for (z, xs) in [(0.0, &[-100.0, -5.0, 5.0, 100.0][..]), (400.0, &[-100.0, 0.0, 100.0][..])] {
            if corners {
                for pair in xs.windows(2) {
                    lines.push(([pair[0], 0.0, z], [pair[1], 0.0, z]));
                }
            } else {
                lines.push(([-100.0, 0.0, z], [100.0, 0.0, z]));
            }
        }
        let rails = members_3d(&mut s, "Rails", &lines);
        let post = members_3d(&mut s, "Post", &[([0.0, 0.0, 100.0], [0.0, 0.0, 300.0])]);
        let result = run(&mut s, "frame.trim", json!({"members": post, "to": rails, "gap": 2}));
        assert!(result["warning"].is_null(), "{result}");
        check_corner_trim(&mut s, &post[0], &rails, 2.0);
        let (volume, lo, hi) = bar_volume_and_box(&mut s, &post[0]);
        assert!(near3(lo, [-22.5, -22.5, 24.5]) && near3(hi, [22.5, 22.5, 375.5]), "{lo:?} {hi:?}");
        assert!(rel(volume, 45.0 * 45.0 * 351.0) < 1e-9, "{volume}");
    }
}

#[test]
fn a_trim_reaches_acute_mitres_and_square_butts_from_above() {
    for (corner, tip, y, profile) in [
        ("mitre", [-150, 200], 0.0, json!({"kind": "round_tube", "diameter": 24, "wall": 3})),
        ("butt", [0, 250], 25.0, json!({"kind": "angle", "width": 24, "height": 24, "thickness": 4, "root_radius": 0, "toe_radius": 0})),
    ] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[-300, 0], [0, 0], tip]}));
        run(&mut s, "sketch.finish", json!({}));
        let rails = made(&run(
            &mut s,
            "frame.member",
            json!({"sketch": "Sketch1", "profile": {"kind": "rect_tube", "width": 50, "height": 50, "wall": 3}, "corner": corner}),
        ));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        run(&mut s, "sketch.line3d", json!({"points": [[0, y, 100], [0, y, 300]]}));
        run(&mut s, "sketch.finish", json!({}));
        let post = made(&run(&mut s, "frame.member", json!({"sketch": "Sketch2", "profile": profile, "anchor": "center"})));
        let result = run(&mut s, "frame.trim", json!({"members": post, "to": rails, "end": "start"}));
        assert!(result["warning"].is_null(), "{result}");
        check_corner_trim(&mut s, &post[0], &rails, 0.0);
        let (_, lo, hi) = bar_volume_and_box(&mut s, &post[0]);
        assert!((lo[2] - 25.0).abs() < 1e-6 && (hi[2] - 300.0).abs() < 1e-6);
    }
}

#[test]
fn a_trim_follows_the_cylinders_of_two_touching_pipes() {
    let mut s = Session::default();
    let pipe = json!({"kind": "round_tube", "diameter": 50, "wall": 3});
    let rails = corner_rails(&mut s, &pipe, "none", [600, 0]);
    let post = corner_post(&mut s, &json!({"kind": "rect_tube", "width": 30, "height": 30, "wall": 3}), 300);
    let result = run(&mut s, "frame.trim", json!({"members": [post], "to": rails}));
    assert!(result["warning"].is_null(), "{result}");
    check_corner_trim(&mut s, &post, &rails, 0.0);
    // At the post's two outer walls, z² + 15² = 25².
    let (_, lo, _) = bar_volume_and_box(&mut s, &post);
    assert!((lo[2] - 20.0).abs() < 1e-6, "{lo:?}");
}

#[test]
fn a_trim_reports_only_targets_unused_across_the_whole_batch() {
    let mut s = Session::default();
    let posts = members_3d(&mut s, "Posts", &[([0.0, 0.0, 0.0], [0.0, 0.0, 100.0]), ([0.0, 200.0, 0.0], [0.0, 200.0, 100.0])]);
    let rails = members_3d(&mut s, "Rails", &[0.0, 200.0, 400.0].map(|y| ([-50.0, y, 200.0], [50.0, y, 200.0])));
    let result = run(&mut s, "frame.trim", json!({"members": posts, "to": rails}));
    let warning = result["warning"].as_str().unwrap();
    assert!(warning.contains(&rails[2]) && !warning.contains(&rails[1]) && !warning.contains("`Rails`"), "{result}");
}

#[test]
fn a_side_given_must_face_the_member() {
    let mut s = Session::default();
    // A post along Y at x = 0 and a rail along X from x = 100 that falls short of it. The post's
    // profile x is world −X (y × d with y up and d along +Y), so its left side faces +X.
    let post = members_3d(&mut s, "Post", &[([0.0, -100.0, 0.0], [0.0, 100.0, 0.0])]);
    let rail = members_3d(&mut s, "Rail", &[([100.0, 0.0, 0.0], [300.0, 0.0, 0.0])]);
    // Its start extends to the post's side facing it (x = 22.5) by default, and so with that side.
    let f = run(&mut s, "frame.trim", json!({"members": rail, "to": post}))["feature"].clone();
    let left = json!({"members": rail, "to": [{"member": post[0], "side": "left"}]});
    run(&mut s, "timeline.redefine", json!({"feature": f, "command": "frame.trim", "params": left}));
    // The far side faces away from the rail, and the top runs along it: both refused.
    for side in ["right", "top"] {
        let p = json!({"members": rail, "to": [{"member": post[0], "side": side}]});
        let err = s.execute("timeline.redefine", &json!({"feature": f, "command": "frame.trim", "params": p})).unwrap_err().to_string();
        assert!(err.contains("faces away"), "{side}: {err}");
    }
}

#[test]
fn bad_trims_are_refused_with_the_reason() {
    let mut s = Session::default();
    let (uprights, rails, cross) = tower(&mut s, 600.0);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    for (p, why) in [
        (json!({"to": uprights}), "`members`"),
        (json!({"members": rails}), "`to`"),
        (json!({"members": [], "to": uprights}), "`members`"),
        (json!({"members": ["Block"], "to": uprights}), "not a frame member"),
        (json!({"members": rails, "to": ["Block"]}), "not a frame member"),
        (json!({"members": [rails[0], rails[0]], "to": uprights}), "twice"),
        (json!({"members": rails, "to": uprights, "end": "middle"}), "`end`"),
        (json!({"members": rails, "to": uprights, "gap": -1}), "`gap`"),
        (json!({"members": rails, "to": uprights, "gap": "a lot"}), "gap"),
        (json!({"members": rails, "to": [{"member": uprights[0], "side": "front"}]}), "`side`"),
        // The uprights' feature is Member1; the sketch it runs along is named Upright.
        (json!({"members": [{"feature": "Member1", "line": "nope"}], "to": rails}), "nope"),
        (json!({"members": [{"feature": "Upright", "line": "l1"}], "to": rails}), "not a frame member feature"),
        // A cross member meets no upright.
        (json!({"members": cross, "to": uprights}), "meets none"),
        (json!({"members": [rails[0]], "to": [rails[0]]}), "itself"),
        // The first rail's start meets the upright, and YZ (x = 0) is nearer its start too.
        (json!({"members": [rails[0]], "to": [uprights[0], {"plane": "YZ"}]}), "both trim"),
    ] {
        let err = s.execute("frame.trim", &p).unwrap_err().to_string();
        assert!(err.contains(why), "{p}: {err}");
    }
    // A member a later feature changed is not rebuilt (its change would be lost).
    run(&mut s, "solid.move", json!({"bodies": [rails[0]], "translate": [0, 0, 5]}));
    let err = s.execute("frame.trim", &json!({"members": [rails[0]], "to": uprights})).unwrap_err().to_string();
    assert!(err.contains("changed after"), "{err}");
    // The moved target's original sketch line is stale too: it must not silently trim
    // another member to the side where the target used to be.
    let err = s.execute("frame.trim", &json!({"members": [rails[2]], "to": [rails[0]]})).unwrap_err().to_string();
    assert!(err.contains("changed after"), "{err}");
    // Not while a sketch is open.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    assert!(s.execute("frame.trim", &json!({"members": [rails[1]], "to": uprights})).is_err());
}

#[test]
fn a_rotated_square_member_is_not_rebuilt_even_when_its_bounds_match() {
    let mut s = Session::default();
    let m = members_3d(&mut s, "Bar", &[([0.0, 0.0, 0.0], [100.0, 0.0, 0.0])]);
    run(&mut s, "solid.move", json!({"bodies": m, "axis": [1, 0, 0], "angle": 90}));
    let saved = s.model.saved(&s.doc).unwrap();
    let doc = s.doc.to_json();
    assert!(solidcraft_doc::Model::adopt(&s.doc, &saved).is_ok(), "the new cache is adopted");
    let mut legacy = solidcraft_doc::SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
    for state in legacy.records["states"].as_array_mut().unwrap() {
        for member in state["frame_members"].as_array_mut().unwrap() {
            member.as_object_mut().unwrap().remove("unmodified");
        }
    }
    assert!(solidcraft_doc::Model::adopt(&s.doc, &legacy).is_err(), "old identity checks require reevaluation");
    for mut session in [
        s,
        Session::new(solidcraft_doc::Document::from_json(&doc).unwrap()),
        Session::opened(solidcraft_doc::Document::from_json(&doc).unwrap(), Some(&saved)),
        Session::opened(solidcraft_doc::Document::from_json(&doc).unwrap(), Some(&legacy)),
    ] {
        let body = session.model.state().body("Bar").unwrap().body.clone();
        let features = session.doc.features.len();
        let err = session
            .execute(
                "frame.trim",
                &json!({"members": m,
            "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 0]}}}),
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("changed after"), "{err}");
        assert_eq!(session.doc.features.len(), features);
        assert!(body.same(&session.model.state().body("Bar").unwrap().body));
    }
}

#[test]
fn a_transferred_member_cannot_be_rebuilt_in_its_original_component_frame() {
    let mut s = Session::default();
    let m = members_3d(&mut s, "Bar", &[([0.0, 0.0, 0.0], [100.0, 0.0, 0.0])]);
    let c = run(&mut s, "component.create", json!({"name": "Child", "grounded": false}));
    let component = c["component"].as_u64().unwrap();
    run(&mut s, "component.move_bodies", json!({"component": component, "bodies": m}));
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "translate": [100, 0, 0], "capture": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let saved = s.model.saved(&s.doc).unwrap();
    let json = s.doc.to_json();
    assert!(solidcraft_doc::Model::adopt(&s.doc, &saved).is_ok());
    for mut session in [s, Session::opened(solidcraft_doc::Document::from_json(&json).unwrap(), Some(&saved))] {
        let body = session.model.state().body("Bar").unwrap().clone();
        assert!(body.transferred && body.component == component);
        let before = session.doc.to_json();
        let err = session
            .execute(
                "frame.trim",
                &json!({"members": m,
            "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 0]}}}),
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("changed after"), "{err}");
        assert_eq!(session.doc.to_json(), before);
        let state = session.model.state();
        let after = state.body("Bar").unwrap();
        assert!(after.body.same(&body.body) && after.component == component && after.transferred);
    }
}

#[test]
fn trims_undo_reopen_and_keep_their_members_through_the_saved_model() {
    let mut s = Session::default();
    let (uprights, rails, cross) = tower(&mut s, 600.0);
    let full = s.doc.to_json();
    butt_tower(&mut s, &uprights, &rails, &cross);
    let before = s.doc.to_json();
    // Reopened from its JSON (evaluated again) and from its saved model (adopted as saved).
    let json = s.doc.to_json();
    let saved = s.model.saved(&s.doc).expect("a saved model");
    assert!(solidcraft_doc::Model::adopt(&s.doc, &saved).is_ok(), "the cache must actually be adopted");
    for adopted in [None, Some(&saved)] {
        let mut r = Session::opened(solidcraft_doc::Document::from_json(&json).unwrap(), adopted);
        assert_eq!(r.doc.to_json(), before);
        // The members are still known to a trim after reopening: the upright's top end moves
        // down to z = 1499.
        run(&mut r, "frame.trim", json!({"members": [uprights[0]], "to": [{"plane": {"origin": [0, 0, 1499], "normal": [0, 0, 1]}}]}));
    }
    // A model saved before members were recorded knows none: it is not adopted, the design is
    // evaluated again, and a trim still finds its members.
    let mut old = solidcraft_doc::SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
    for st in old.records["states"].as_array_mut().unwrap() {
        st.as_object_mut().unwrap().remove("frame_members");
    }
    let mut r = Session::opened(solidcraft_doc::Document::from_json(&json).unwrap(), Some(&old));
    run(&mut r, "frame.trim", json!({"members": [uprights[0]], "to": [{"plane": {"origin": [0, 0, 1499], "normal": [0, 0, 1]}}]}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), full, "both trims undone");
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_renamed_trimmed_member_stays_trimmed() {
    let mut s = Session::default();
    let (uprights, rails, cross) = tower(&mut s, 600.0);
    butt_tower(&mut s, &uprights, &rails, &cross);
    run(&mut s, "body.rename", json!({"body": rails[0], "name": "Front rail"}));
    assert!(s.model.state().frame_member("Front rail").is_some());
    assert!(s.model.state().frame_member(&cross[0]).is_some());
}

#[test]
fn a_member_name_given_again_means_the_new_member() {
    // A member removed, and a new member along another line given its name.
    let mut s = Session::default();
    let old = members_3d(&mut s, "Rail", &[([0.0, 0.0, 0.0], [100.0, 0.0, 0.0])]);
    run(&mut s, "solid.remove", json!({"bodies": old}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Second"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 200, 0], [100, 200, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let new = made(&run(&mut s, "frame.member", json!({"sketch": "Second", "profile": bar45(), "body_name": "Rail"})));
    assert_eq!(old, new);
    // The name is the new member's: it extends to x = 150, where it runs.
    run(&mut s, "frame.trim", json!({"members": new, "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 0]}}}));
    assert_eq!(s.model.state().frame_member(&new[0]).unwrap().body, new[0]);
}

#[test]
fn a_trimmed_member_keeps_its_face_names() {
    // What later features picked on a member stays picked when a trim goes in before them.
    let mut s = Session::default();
    let m = members_3d(&mut s, "Bar", &[([0.0, 0.0, 0.0], [100.0, 0.0, 0.0])]);
    let names = |s: &Session| solidcraft_doc::naming::face_names(s.model.state().body(&m[0]).unwrap()).to_vec();
    let before = names(&s);
    run(&mut s, "frame.trim", json!({"members": m, "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 0]}}}));
    assert_eq!(names(&s), before);
}

#[test]
fn a_slanted_trim_keeps_each_side_face_attached_to_the_same_side() {
    let mut s = Session::default();
    let m = members_3d(&mut s, "Bar", &[([0.0, 0.0, 0.0], [100.0, 0.0, 0.0])]);
    let side_names = |s: &Session| {
        let st = s.model.state();
        let b = st.body("Bar").unwrap();
        solidcraft_doc::naming::face_names(b)
            .iter()
            .enumerate()
            .filter_map(|(k, n)| {
                let normal = b.body.planar_face(k)?.normal();
                (normal.x.abs() < 1e-9).then_some((n.clone(), normal))
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let before = side_names(&s);
    assert_eq!(before.len(), 4);
    run(
        &mut s,
        "frame.trim",
        json!({"members": m,
        "to": {"plane": {"origin": [80, 0, 0], "normal": [1, 0, 1]}}}),
    );
    let after = side_names(&s);
    assert_eq!(after.keys().collect::<Vec<_>>(), before.keys().collect::<Vec<_>>());
    for (name, normal) in before {
        assert!(after[&name].dot(normal) > 1.0 - 1e-9, "{name}: {:?} vs {normal:?}", after[&name]);
    }
}

/// A 45 × 45 bar along X from the origin, 100 long, and its box: (volume per mm of length, its
/// low and high y).
fn bar_along_x(s: &mut Session) -> (Vec<String>, f64, f64) {
    let m = members_3d(s, "Bar", &[([0.0, 0.0, 0.0], [100.0, 0.0, 0.0])]);
    let b = s.model.state().body(&m[0]).unwrap().body.exact_bounds().unwrap();
    (m, b.min.y, b.max.y)
}

/// The body's volume and its box's (low, high) corners, as `inspect.measure` gives them.
fn bar_volume_and_box(s: &mut Session, name: &str) -> (f64, [f64; 3], [f64; 3]) {
    let b = bodies(s).into_iter().find(|b| b.0 == name).unwrap();
    (b.1, b.2, b.3)
}

#[test]
fn a_member_extends_square_to_a_point() {
    // The bar ends at x = 100; a construction point at x = 150, off its line: its end runs on to
    // the plane square to it through the point, x = 150, and follows the point when it moves.
    let mut s = Session::default();
    let (m, _, _) = bar_along_x(&mut s);
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [150, 30, 10]}, "name": "Stop"}));
    let f = run(&mut s, "frame.trim", json!({"members": m, "to": {"point": {"construct_point": "Stop"}}}))["feature"].clone();
    let (volume, lo, hi) = bar_volume_and_box(&mut s, &m[0]);
    assert!((hi[0] - 150.0).abs() < 1e-6 && lo[0].abs() < 1e-6, "{lo:?} {hi:?}");
    assert!((volume - 2025.0 * 150.0).abs() < 1e-3 * 2025.0 * 150.0, "{volume}");
    // Saved and opened again, the target is the same point.
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let solidcraft_doc::FeatureKind::FrameTrim { to, .. } = &reopened.feature(f.as_u64().unwrap()).unwrap().kind else { panic!("not a trim") };
    assert!(matches!(to.as_slice(), [solidcraft_doc::frame::TrimTarget::Point { .. }]), "{to:?}");
    // A gap stops it that much short.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": f, "command": "frame.trim",
        "params": {"members": m, "to": {"point": {"construct_point": "Stop"}}, "gap": 5}}),
    );
    assert!((bar_volume_and_box(&mut s, &m[0]).2[0] - 145.0).abs() < 1e-6);
}

#[test]
fn a_member_extends_to_the_plane_through_a_line_nearest_square_to_it() {
    // Two sketch lines past the bar's end: l1 across it at x = 150, l2 at 45° through (150, -50)
    // and (250, 50).
    let mut s = Session::default();
    let (m, y0, y1) = bar_along_x(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Stops"}));
    run(&mut s, "sketch.line", json!({"points": [[150, -50], [150, 50]]}));
    run(&mut s, "sketch.line", json!({"points": [[150, -50], [250, 50]]}));
    run(&mut s, "sketch.finish", json!({}));
    let ids: Vec<String> = {
        let st = s.model.state();
        st.sketches
            .iter()
            .find(|ss| s.doc.feature(ss.feature).is_some_and(|f| f.name == "Stops"))
            .unwrap()
            .sketch
            .curves
            .iter()
            .map(|c| c.id.clone())
            .collect()
    };
    // Across the bar: a square end at x = 150.
    let f = run(&mut s, "frame.trim", json!({"members": m, "to": {"line": {"sketch": "Stops", "curve": ids[0]}}}))["feature"].clone();
    let (volume, _, hi) = bar_volume_and_box(&mut s, &m[0]);
    assert!((hi[0] - 150.0).abs() < 1e-6, "{hi:?}");
    assert!((volume - 2025.0 * 150.0).abs() < 1e-3 * 2025.0 * 150.0, "{volume}");
    // At 45°: the plane through it nearest square to the bar has normal X less its part along
    // the line, (1, −1, 0) / √2: x − y = 200. The end runs from x = 200 + y0 to 200 + y1, so the
    // bar is 200 + (y0 + y1) / 2 long on average.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": f, "command": "frame.trim",
        "params": {"members": m, "to": {"line": {"sketch": "Stops", "curve": ids[1]}}}}),
    );
    let (volume, _, hi) = bar_volume_and_box(&mut s, &m[0]);
    assert!((hi[0] - (200.0 + y1)).abs() < 1e-6, "{hi:?} for y {y0}…{y1}");
    let want = 2025.0 * (200.0 + (y0 + y1) / 2.0);
    assert!((volume - want).abs() < 1e-3 * want, "{volume} against {want}");
}

#[test]
fn a_member_extends_to_a_model_edge_across_it() {
    // A plate x 200…210, y −100…100, z −50…50, past the bar's end; its top near edge, along Y at
    // x = 200, z = 50, runs across the bar: the end goes to the plane through it square to the
    // bar, x = 200.
    let mut s = Session::default();
    let (m, _, _) = bar_along_x(&mut s);
    run(&mut s, "solid.box", json!({"length": 10, "width": 200, "height": 100, "corner": [200, -100, -50], "body_name": "Plate"}));
    run(&mut s, "frame.trim", json!({"members": m, "to": {"line": {"edge": [200, 0, 50]}}}));
    let (_, _, hi) = bar_volume_and_box(&mut s, &m[0]);
    assert!((hi[0] - 200.0).abs() < 1e-6, "{hi:?}");
}

#[test]
fn a_member_extends_to_an_edge_of_another_member_across_it() {
    // A bar along X and a wall along Y past its end, both members of one feature, so their edges
    // share names. The wall's top near edge runs across the bar; found again by its name, it must
    // be the wall's edge where it was picked, not the same-named edge of the bar, which runs along
    // it ("the line runs along" in a frame of channels).
    let mut s = Session::default();
    let m = members_3d(&mut s, "Frame", &[([0.0, 0.0, 0.0], [100.0, 0.0, 0.0]), ([222.5, -200.0, 0.0], [222.5, 200.0, 0.0])]);
    let w = s.model.state().body(&m[1]).unwrap().body.exact_bounds().unwrap();
    run(&mut s, "frame.trim", json!({"members": [m[0]], "to": {"line": {"edge": [w.min.x, 0.0, w.max.z]}}}));
    let (_, _, hi) = bar_volume_and_box(&mut s, &m[0]);
    assert!((hi[0] - w.min.x).abs() < 1e-6, "{hi:?}, the wall's near side at {}", w.min.x);
}

#[test]
fn a_line_along_the_member_gives_no_end() {
    let mut s = Session::default();
    let (m, _, _) = bar_along_x(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Along"}));
    run(&mut s, "sketch.line", json!({"points": [[150, 60], [250, 60]]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.features.len();
    let err = s.execute("frame.trim", &json!({"members": m, "to": {"line": {"sketch": "Along", "curve": "l1"}}})).unwrap_err().to_string();
    assert!(err.contains("runs along"), "{err}");
    assert_eq!(s.doc.features.len(), before);
    // A point is not a line, and a line not a point.
    let err = s.execute("frame.trim", &json!({"members": m, "to": {"line": {"type": "origin"}}})).unwrap_err().to_string();
    assert!(err.contains("straight line"), "{err}");
    let err = s.execute("frame.trim", &json!({"members": m, "to": {"point": {"sketch": "Along", "curve": "l1"}}})).unwrap_err().to_string();
    assert!(err.contains("must be a point"), "{err}");
    // A round edge is not a line, though it has an axis.
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [300, 0, 0], "body_name": "Pin"}));
    let err = s.execute("frame.trim", &json!({"members": m, "to": {"line": {"edge": [310, 0, 0]}}})).unwrap_err().to_string();
    assert!(err.contains("not a straight line"), "{err}");
    assert_eq!(s.doc.features.len(), before + 1);
}

#[test]
fn a_member_is_coped_to_a_curved_face() {
    // A cylinder of radius 50 standing on Z at x = 300, past the bar's end. Coped to its side, the
    // bar runs on and is cut by the cylinder's surface: at each y of its section it ends at
    // x = 300 − √(2500 − y²), so its far corners reach 300 − √(2500 − y_max²) and its volume is
    // its height times ∫ (300 − √(2500 − y²)) dy over its y range.
    let mut s = Session::default();
    let (m, y0, y1) = bar_along_x(&mut s);
    let b = s.model.state().body(&m[0]).unwrap().body.exact_bounds().unwrap();
    run(&mut s, "solid.cylinder", json!({"radius": 50, "height": 200, "base": [300, 0, -100], "body_name": "Post"}));
    let f = run(&mut s, "frame.trim", json!({"members": m, "to": {"surface": {"face": [250, 0, 0]}}}))["feature"].clone();
    // With a weld gap the cut is the cylinder's surface moved out by the gap: radius 50 + gap.
    for gap in [0.0, 2.0] {
        if gap > 0.0 {
            run(
                &mut s,
                "timeline.redefine",
                json!({"feature": f, "command": "frame.trim", "params": {"members": m, "to": {"surface": {"face": [250, 0, 0]}}, "gap": gap}}),
            );
        }
        let (volume, lo, hi) = bar_volume_and_box(&mut s, &m[0]);
        let r: f64 = 50.0 + gap;
        let far = y0.abs().max(y1.abs());
        assert!(lo[0].abs() < 1e-6 && (hi[0] - (300.0 - (r * r - far * far).sqrt())).abs() < 1e-4, "gap {gap}: {lo:?} {hi:?}");
        let arc = |y: f64| (y * (r * r - y * y).sqrt() + r * r * (y / r).det_asin()) / 2.0;
        let want = (b.max.z - b.min.z) * (300.0 * (y1 - y0) - (arc(y1) - arc(y0)));
        assert!(rel(volume, want) < MEASURED, "gap {gap}: {volume} against {want}");
    }
    // The other members of the model are as they were: the post stands whole.
    assert!(bodies(&mut s).iter().any(|b| b.0 == "Post" && rel(b.1, PI * 2500.0 * 200.0) < MEASURED));
}

#[test]
fn a_member_is_coped_to_a_body_and_reads_as_changed() {
    // A plate x 200…210 across the bar's way: coped to it, the bar runs on and keeps what lies
    // before the plate, ending flat on its near face, x = 200.
    let mut s = Session::default();
    let (m, _, _) = bar_along_x(&mut s);
    run(&mut s, "solid.box", json!({"length": 10, "width": 200, "height": 100, "corner": [200, -100, -50], "body_name": "Plate"}));
    let f = run(&mut s, "frame.trim", json!({"members": m, "to": {"body": "Plate"}}))["feature"].clone();
    let (volume, _, hi) = bar_volume_and_box(&mut s, &m[0]);
    assert!((hi[0] - 200.0).abs() < 1e-6, "{hi:?}");
    assert!(rel(volume, 2025.0 * 200.0) < MEASURED, "{volume}");
    // With a weld gap of 2 the plate is grown by 2 all round: the bar ends at x = 198.
    run(&mut s, "timeline.redefine", json!({"feature": f, "command": "frame.trim", "params": {"members": m, "to": {"body": "Plate"}, "gap": 2}}));
    let (volume, _, hi) = bar_volume_and_box(&mut s, &m[0]);
    assert!((hi[0] - 198.0).abs() < 1e-6, "{hi:?}");
    assert!(rel(volume, 2025.0 * 198.0) < MEASURED, "{volume}");
    // A coped end is no plane a later trim could rebuild it from: that trim is refused.
    let err = s.execute("frame.trim", &json!({"members": m, "to": {"plane": {"origin": [-50, 0, 0], "normal": [1, 0, 0]}}})).unwrap_err().to_string();
    assert!(err.contains("changed after it was made"), "{err}");
}

/// Coped with a gap to a surface body, the member is cut by the body's faces offset by the gap
/// (`kernel::offset_surface`), so its result names the offset family (#33587): a change to what
/// the offset makes reaches it. The body is two flat faces in x = 200 across the bar's way,
/// y −100…0 and 0…100, sharing the edge at y = 0: the stitch check of #33587 reads that seam,
/// and moved 2 towards the bar the two stay one sheet in x = 198. The bar (45 × 45, area 2025,
/// from x = 0) ends at x = 198. A save from before, whose tag leaves offset out, is coped again
/// once on opening.
#[test]
fn a_member_coped_to_a_surface_body_names_the_offset_family() {
    use solidcraft_kernel::result_versions::{Family, version};
    let mut s = Session::default();
    let (m, _, _) = bar_along_x(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    let l = run(&mut s, "sketch.line", json!({"points": [[200, -100], [200, 0], [200, 100]]}));
    let curves = l["created"]["curves"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "L", "curves": curves, "distance": 100, "direction": "symmetric", "body_name": "Sheet"}));
    run(&mut s, "frame.trim", json!({"members": m, "to": {"body": "Sheet"}, "gap": 2}));
    // The sheet has no volume, so the bar is read on its own (`bodies` reads every body's).
    let measured = run(&mut s, "inspect.measure", json!({}));
    let bar = measured["bodies"].as_array().expect("bodies").iter().find(|b| b["name"] == m[0].as_str()).expect("the bar");
    let (volume, hi) = (f(&bar["volume_mm3"]), f(&bar["bbox"]["max"][0]));
    assert!((hi - 198.0).abs() < 1e-6, "{hi}");
    assert!(rel(volume, 2025.0 * 198.0) < MEASURED, "{volume}");

    let saved = s.model.saved(&s.doc).expect("the model saves");
    let mut older = solidcraft_doc::SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
    let at = older.records["features"].as_array().expect("records").len() - 1;
    let tag = older.records["features"][at]["results"].as_object_mut().expect("the trim's tag");
    assert_eq!(tag.get("offset").and_then(Value::as_u64), Some(u64::from(version(Family::Offset))));
    tag.remove("offset");
    let doc = (*s.doc).clone();
    let kept = older.up_to_first_changed(&doc).expect("kept up to the trim");
    assert!(kept.records["features"][at].get("state").is_none() && kept.records["features"][at - 1].get("state").is_some());
    assert!(solidcraft_doc::Model::adopt(&doc, &older).is_err(), "not this build's own model");
    assert_eq!(solidcraft_doc::Model::adopt(&doc, &kept).expect("taken").last_recomputed, 1, "only the trim is made again");
}

/// A Frame Trim offsets its target only with a gap above 0 (`frame::trim_offsets`), so only then
/// does its saved result need the offset family. Coped with no gap, or a gap given as 0, to a
/// solid plate (x 200…210 across the bar's way), the bar ends on the plate's near face, x = 200
/// (45 × 45, area 2025, from x = 0): its tag names no offset, and the save is taken whole by this
/// build, nothing made again. Coped with a 2 mm gap to the same solid (grown, no offset sheet),
/// the bar ends at x = 198 and its tag names offset, so that save is taken whole too.
#[test]
fn a_member_coped_to_a_solid_is_taken_from_its_save_with_or_without_a_gap() {
    use solidcraft_kernel::result_versions::{Family, version};
    let mut s = Session::default();
    let (m, _, _) = bar_along_x(&mut s);
    run(&mut s, "solid.box", json!({"length": 10, "width": 200, "height": 100, "corner": [200, -100, -50], "body_name": "Plate"}));
    let f = run(&mut s, "frame.trim", json!({"members": m, "to": {"body": "Plate"}}))["feature"].clone();
    for (gap, end) in [(None, 200.0), (Some(0.0), 200.0), (Some(2.0), 198.0)] {
        if let Some(gap) = gap {
            run(
                &mut s,
                "timeline.redefine",
                json!({"feature": f, "command": "frame.trim", "params": {"members": m, "to": {"body": "Plate"}, "gap": gap}}),
            );
        }
        let (volume, _, hi) = bar_volume_and_box(&mut s, &m[0]);
        assert!((hi[0] - end).abs() < 1e-6, "gap {gap:?}: {hi:?}");
        assert!(rel(volume, 2025.0 * end) < MEASURED, "gap {gap:?}: {volume}");
        let saved = s.model.saved(&s.doc).expect("the model saves");
        let records = saved.records["features"].as_array().expect("records");
        let offset = records[records.len() - 1]["results"].get("offset").and_then(Value::as_u64);
        assert_eq!(offset, gap.filter(|g| *g > 0.0).map(|_| u64::from(version(Family::Offset))), "gap {gap:?}");
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).expect("the design reads back");
        assert_eq!(solidcraft_doc::Model::adopt(&doc, &saved).expect("taken").last_recomputed, 0, "gap {gap:?}: nothing made again");
    }
}

/// A trim to another member offsets nothing, gap or no gap: the end is cut by the plane of the
/// member's side moved back by the gap. The bar (45 × 45, area 2025, from x = 0) is trimmed with a
/// 2 mm gap to a post along y through x = 200, whose 45 wide section puts its side facing the bar
/// at x = 200 − 22.5 = 177.5: the bar ends at x = 175.5. Its tag names no offset, and saved, the
/// model is taken whole by this build (adopted, and kept whole by `up_to_first_changed`), nothing
/// made again on opening.
#[test]
fn a_member_trimmed_to_a_member_with_a_gap_is_taken_from_its_save() {
    let mut s = Session::default();
    let (m, _, _) = bar_along_x(&mut s);
    let post = members_3d(&mut s, "Post", &[([200.0, -100.0, 0.0], [200.0, 100.0, 0.0])]);
    run(&mut s, "frame.trim", json!({"members": m, "to": post, "gap": 2}));
    let (volume, _, hi) = bar_volume_and_box(&mut s, &m[0]);
    assert!((hi[0] - 175.5).abs() < 1e-6, "{hi:?}");
    assert!(rel(volume, 2025.0 * 175.5) < MEASURED, "{volume}");
    let saved = s.model.saved(&s.doc).expect("the model saves");
    let records = saved.records["features"].as_array().expect("records");
    let at = records.len() - 1;
    assert!(records[at]["results"].get("offset").is_none(), "{}", records[at]["results"]);
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).expect("the design reads back");
    let kept = saved.up_to_first_changed(&doc).expect("kept");
    assert!(kept.records["features"][at].get("state").is_some(), "the trim's state is kept");
    assert_eq!(solidcraft_doc::Model::adopt(&doc, &saved).expect("taken").last_recomputed, 0, "nothing made again");
}

#[test]
fn a_member_coped_to_a_channel_with_a_weld_gap_stands_off_every_face_it_meets() {
    // A channel rail with root rounds across the bar's way (given as a body: coped to, not butted against;
    // Auto corners). Coped to it with a 2 mm gap, the bar stands 2 clear of every face of the channel it meets, its
    // flanges' faces and their corners included: grown by 1.9 it misses the channel, by 2.1 it meets it.
    let mut s = Session::default();
    let (m, _, _) = bar_along_x(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[130, -200, 0], [130, 200, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let channel = json!({"kind": "channel", "height": 60, "width": 45, "web": 5, "flange": 6, "root_radius": 4});
    let c = made(&run(&mut s, "frame.member", json!({"sketch": "Rail", "profile": channel, "corner": "auto", "body_name": "Rail"})));
    run(&mut s, "frame.trim", json!({"members": m, "to": {"body": c[0]}, "gap": 2}));
    let st = s.model.state();
    let (bar, rail) = (&st.body(&m[0]).unwrap().body, &st.body(&c[0]).unwrap().body);
    let meets = |by: f64| {
        let grown = solidcraft_kernel::offset_tool(bar, None, by, None).unwrap();
        solidcraft_kernel::boolean(&grown, rail, solidcraft_kernel::BoolOp::Intersect).unwrap().is_some()
    };
    assert!(!meets(1.9) && meets(2.1));
}

#[test]
fn a_cope_that_cannot_be_made_is_refused() {
    let mut s = Session::default();
    let (m, _, _) = bar_along_x(&mut s);
    run(&mut s, "solid.cylinder", json!({"radius": 50, "height": 200, "base": [300, 0, -100], "body_name": "Post"}));
    let before = s.doc.features.len();
    // A thin pin off to the side: its surface, extended, never crosses the bar.
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 200, "base": [300, 200, -100], "body_name": "Pin"}));
    let err = s.execute("frame.trim", &json!({"members": m, "to": {"surface": {"face": [295, 200, 0]}}})).unwrap_err().to_string();
    assert!(err.contains("doesn't cut across"), "{err}");
    let err = s.execute("frame.trim", &json!({"members": m, "to": {"body": "Pin"}})).unwrap_err().to_string();
    assert!(err.contains("doesn't cut across"), "{err}");
    // A face reference must be a face, a body a body there is.
    let err = s.execute("frame.trim", &json!({"members": m, "to": {"surface": {"edge": [250, 0, 0]}}})).unwrap_err().to_string();
    assert!(err.contains("must be a face"), "{err}");
    let err = s.execute("frame.trim", &json!({"members": m, "to": {"body": "Nope"}})).unwrap_err().to_string();
    assert!(err.contains("no body"), "{err}");
    let err = s.execute("frame.trim", &json!({"members": m, "to": {"body": m[0]}})).unwrap_err().to_string();
    assert!(err.contains("can't be trimmed to itself"), "{err}");
    assert_eq!(s.doc.features.len(), before + 1);
}

/// Hostile values in every parameter of `frame.trim`, on a real tower so they get past the member
/// lookups: refused, never a panic or an internal error.
#[test]
fn hostile_trims_are_refused_not_crashed() {
    let mut s = Session::default();
    let (uprights, rails, _) = tower(&mut s, 600.0);
    let hostile = [
        json!(null),
        json!(1e308),
        json!(-1e308),
        json!(f64::MAX),
        json!("1e400 mm"),
        json!("-1e300 mm"),
        json!(""),
        json!([]),
        json!({}),
        json!([[]]),
        json!([{"feature": 1e300, "line": []}]),
        json!([{"member": {"feature": "Member1", "line": "l1"}, "side": 7}]),
        json!([{"plane": {"origin": [1e308, 0, 0], "normal": [0, 0, 0]}}]),
        json!([{"plane": {"origin": [0, 0, 0], "normal": [1e-300, 0, 0]}}]),
        json!([{"plane": {"face": [1e308, 1e308, 1e308]}}]),
        json!([{"plane": {"face": [0, 0, 0], "body": "Upright", "index": 1e300}}]),
        json!([{"plane_ref": {"type": "custom", "plane": {"origin": [0, 0, 0], "x_dir": [0, 0, 0], "y_dir": [0, 0, 0]}}}]),
        json!([{"plane_ref": {"type": "custom", "plane": {"origin": [1e308, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1e-300, 0]}}}]),
        json!([{"plane_ref": {"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "1e400 mm"}}]),
        json!([{"plane_ref": 7}]),
        json!([{"member": "nope", "side": "left"}]),
        json!([{"member": {"feature": "Member1"}, "side": "left"}]),
        json!([{"point": 7}]),
        json!([{"point": {"vertex": [1e308, 1e308, 1e308]}}]),
        json!([{"point": {"type": "point", "p": [1e308, 0, 0]}}]),
        json!([{"point": {"type": "origin"}}]),
        json!([{"line": {"edge": [1e308, 0, 0]}}]),
        json!([{"line": {"sketch": "nope", "curve": "l9"}}]),
        json!([{"line": {"type": "world", "axis": "X"}}]),
        json!([{"line": {"type": "edge", "at": [0, 0, 0]}}]),
        json!([{"surface": 7}]),
        json!([{"surface": {"face": [1e308, 0, 0]}}]),
        json!([{"body": 7}]),
        json!([{"body": "nope"}]),
        json!("x".repeat(100_000)),
    ];
    let good = json!({"members": [rails[0]], "to": uprights});
    for key in ["members", "to", "end", "gap"] {
        for v in &hostile {
            let mut p = good.clone();
            p[key] = v.clone();
            if let Err(crate::EngineError::Internal(id, msg)) = s.execute("frame.trim", &p) {
                panic!("{id} {p}: {msg}");
            }
        }
    }
    // Planes the members run along, through or far from: refused or built, never a panic.
    for plane in [
        json!({"origin": [0, 0, 0], "normal": [0, 1, 0]}),
        json!({"origin": [0, 0, 1e6], "normal": [1, 0, 1e-7]}),
        json!({"origin": [300, 0, 0], "normal": [1, 0, 0]}),
    ] {
        let p = json!({"members": [rails[0]], "to": {"plane": plane}, "gap": 1000});
        match s.execute("frame.trim", &p) {
            Err(crate::EngineError::Internal(id, msg)) => panic!("{id} {p}: {msg}"),
            // Built: take it back, so the next plane trims the rail as the tower made it.
            Ok(_) => run(&mut s, "edit.undo", json!({})),
            Err(_) => json!(null),
        };
    }
}

/// What a trim recipe must give: its bodies, their total volume and box, or a refusal.
enum Trimmed {
    Built { bodies: usize, volume: f64, bbox: Option<([f64; 3], [f64; 3])> },
    Refused(&'static str),
}

/// Trims land each member's ends where a hand-derived answer puts them: the members' total
/// volume and box after each recipe, worked out from where the ends must be, or the refusal the
/// last step must give. Member targets follow their lines through parameter edits, face and plane
/// targets follow the face or plane through moves, transfers and renames, and a world plane means
/// the same place for a member drawn in a moved component.
#[test]
fn trims_put_member_ends_where_the_hand_derived_answer_says() {
    use Trimmed::{Built, Refused};
    let cases = [
        (
            // x+y=0 and x-y=30 cross inside y in [-22.5,22.5].
            "crossing ends refused",
            json!([
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, 0, 0], [30, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Bar"}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"origin": [0, 0, 0], "normal": [1, 1, 0]}}, "end": "start"}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"origin": [30, 0, 0], "normal": [1, 1, 0]}}, "end": "end"}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"origin": [30, 0, 0], "normal": [1, -1, 0]}}, "end": "end"}]
            ]),
            Refused("ends cross"),
        ),
        (
            // Mean length 150-(-20)=170 over 10x10 section.
            "extend start and slanted end",
            json!([
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, 0, 0], [100, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 10, "height": 10}, "body_name": "Bar"}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 1]}}}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"origin": [-20, 0, 0], "normal": [1, 0, 0]}}, "end": "start"}]
            ]),
            Built { bodies: 1, volume: 17000.0, bbox: Some(([-20.0, -5.0, -5.0], [155.0, 5.0, 5.0])) },
        ),
        (
            // 10 squared section extends to x=150-2; V=100*148.
            "extend with gap",
            json!([
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, 0, 0], [100, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 10, "height": 10}, "body_name": "Bar"}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 0]}}, "gap": 2}]
            ]),
            Built { bodies: 1, volume: 14800.0, bbox: Some(([0.0, -5.0, -5.0], [148.0, 5.0, 5.0])) },
        ),
        (
            // Plate V=200*200*30; post V=2025*(300-30).
            "face target follows edit",
            json!([
                ["parameters.add", {"name": "T", "expression": "10 mm"}],
                ["solid.box", {"length": 200, "width": 200, "height": "T", "corner": [0, 0, 0], "body_name": "Plate"}],
                ["sketch.create", {"plane": "XY", "name": "PostLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[100, 100, 100], [100, 100, 300]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "PostLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Post"}],
                ["frame.trim", {"members": ["Post"], "to": {"plane": {"face": [50, 50, 10]}}}],
                ["parameters.change", {"name": "T", "expression": "30 mm"}]
            ]),
            Built { bodies: 2, volume: 1746750.0, bbox: Some(([0.0, 0.0, 0.0], [200.0, 200.0, 300.0])) },
        ),
        (
            // 2 posts of 400 mm plus a rail of 800-90=710 mm, all section 2025 mm2.
            "footprint parameter",
            json!([
                ["parameters.add", {"name": "W", "expression": "600 mm"}],
                ["sketch.create", {"plane": "XY", "name": "Posts"}],
                ["sketch.line", {"points": [[22.5, 0], [22.5, 400]]}],
                ["sketch.line", {"points": [["W - 22.5 mm", 0], ["W - 22.5 mm", 400]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "Posts", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Post"}],
                ["sketch.create", {"plane": "XY", "name": "Rail"}],
                ["sketch.line", {"points": [[22.5, 200], ["W - 22.5 mm", 200]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "Rail", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Rail"}],
                ["frame.trim", {"members": ["Rail"], "to": ["Post", "Post (2)"]}],
                ["parameters.change", {"name": "W", "expression": "800 mm"}]
            ]),
            Built { bodies: 3, volume: 3057750.0, bbox: Some(([0.0, 0.0, -22.5], [800.0, 400.0, 22.5])) },
        ),
        (
            // Post V=2025*200; rail V=2025*(300-32.5).
            "moved member face",
            json!([
                ["sketch.create", {"plane": "XY", "name": "PostLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, -100, 0], [0, 100, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "PostLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Post"}],
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[100, 0, 0], [300, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Bar"}],
                ["solid.move", {"bodies": ["Post"], "translate": [10, 0, 0]}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"face": [32.5, 0, 0]}}}]
            ]),
            Built { bodies: 2, volume: 946687.5, bbox: None },
        ),
        (
            // 45 squared section, every section ray retains 30 mm; V=2025*30.
            "parallel slanted ends",
            json!([
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, 0, 0], [30, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Bar"}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"origin": [0, 0, 0], "normal": [1, 1, 0]}}, "end": "start"}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"origin": [30, 0, 0], "normal": [1, 1, 0]}}, "end": "end"}]
            ]),
            Built { bodies: 1, volume: 60750.0, bbox: Some(([-22.5, -22.5, -22.5], [52.5, 22.5, 22.5])) },
        ),
        (
            // Rail runs x=150..300; V=2025*(200+150).
            "renamed construction plane",
            json!([
                ["sketch.create", {"plane": "XY", "name": "PostLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, -100, 0], [0, 100, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "PostLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Post"}],
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[100, 0, 0], [300, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Bar"}],
                ["construct.plane.offset", {"base": "YZ", "offset": 150, "name": "Cut"}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": "Cut"}}],
                ["timeline.rename", {"feature": "Cut", "name": "Renamed cut"}]
            ]),
            Built { bodies: 2, volume: 708750.0, bbox: None },
        ),
        (
            // Replacement is 150 mm long at y=200, with section 2025 mm2.
            "reused member name",
            json!([
                ["sketch.create", {"plane": "XY", "name": "RailLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, 0, 0], [100, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "RailLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Rail"}],
                ["solid.remove", {"bodies": ["Rail"]}],
                ["sketch.create", {"plane": "XY", "name": "ReplacementLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, 200, 0], [100, 200, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "ReplacementLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Rail"}],
                ["frame.trim", {"members": ["Rail"], "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 0]}}}]
            ]),
            Built { bodies: 1, volume: 303750.0, bbox: Some(([0.0, 177.5, -22.5], [150.0, 222.5, 22.5])) },
        ),
        (
            // Root sketch maps into component frame; world member stays on X, from 160 to 300 after trimming.
            "rotated component world plane",
            json!([
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[100, 0, 0], [300, 0, 0]]}],
                ["sketch.finish", {}],
                ["component.create", {"name": "Frame", "grounded": false}],
                ["occurrence.move", {"occurrence": "Frame:1", "axis": [0, 0, 1], "angle": "90 deg", "translate": [40, 70, 0], "capture": true}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Bar"}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"origin": [160, 0, 0], "normal": [1, 0, 0]}}}]
            ]),
            Built { bodies: 1, volume: 283500.0, bbox: Some(([160.0, -22.5, -22.5], [300.0, 22.5, 22.5])) },
        ),
        (
            // A rotation changes body identity despite equal bounds of a square section.
            "rotated member refused",
            json!([
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, 0, 0], [100, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Bar"}],
                ["solid.move", {"bodies": ["Bar"], "axis": [1, 0, 0], "angle": 90}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 0]}}}]
            ]),
            Refused("changed after"),
        ),
        (
            // x+z=150 over centred 10x10 section; mean length 150.
            "slanted end",
            json!([
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, 0, 0], [100, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 10, "height": 10}, "body_name": "Bar"}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 1]}}}]
            ]),
            Built { bodies: 1, volume: 15000.0, bbox: Some(([0.0, -5.0, -5.0], [155.0, 5.0, 5.0])) },
        ),
        (
            // Transferred member cannot be rebuilt in its original component frame.
            "transferred member refused",
            json!([
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, 0, 0], [100, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Bar"}],
                ["component.create", {"name": "Child", "grounded": false}],
                ["component.move_bodies", {"component": "Child", "bodies": ["Bar"]}],
                ["occurrence.move", {"occurrence": "Child:1", "translate": [100, 0, 0], "capture": true}],
                ["component.activate", {"component": "root"}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 0]}}}]
            ]),
            Refused("changed after"),
        ),
        (
            // Transfer retains post at x=0, rail ends at x=22.5; V=2025*(200+277.5).
            "transferred target face",
            json!([
                ["sketch.create", {"plane": "XY", "name": "PostLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, -100, 0], [0, 100, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "PostLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Post"}],
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[100, 0, 0], [300, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Bar"}],
                ["component.create", {"name": "Child"}],
                ["component.move_bodies", {"component": "Child", "bodies": ["Post"]}],
                ["component.activate", {"component": "root"}],
                ["frame.trim", {"members": ["Bar"], "to": {"plane": {"face": [22.5, 0, 0]}}}]
            ]),
            Built { bodies: 2, volume: 966937.5, bbox: None },
        ),
        (
            // The root sketch line stays at world (100,100), z=100..300. A world plane at z=60 extends the post to length 240; V=2025*240. Component translation changes only the local representation.
            "translated component world plane",
            json!([
                ["sketch.create", {"plane": "XY", "name": "PostLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[100, 100, 100], [100, 100, 300]]}],
                ["sketch.finish", {}],
                ["component.create", {"name": "Frame", "grounded": false}],
                ["occurrence.move", {"occurrence": "Frame:1", "translate": [0, 0, 100], "capture": true}],
                ["frame.member", {"sketch": "PostLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Post"}],
                ["frame.trim", {"members": ["Post"], "to": {"plane": {"origin": [0, 0, 60], "normal": [0, 0, 1]}}}]
            ]),
            Built { bodies: 1, volume: 486000.0, bbox: Some(([77.5, 77.5, 60.0], [122.5, 122.5, 300.0])) },
        ),
        (
            // Post length 200, rail 300-22.5; V=2025*(200+277.5).
            "trim to member side",
            json!([
                ["sketch.create", {"plane": "XY", "name": "PostLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, -100, 0], [0, 100, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "PostLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Post"}],
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[100, 0, 0], [300, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Bar"}],
                ["frame.trim", {"members": ["Bar"], "to": ["Post"]}]
            ]),
            Built { bodies: 2, volume: 966937.5, bbox: Some(([-22.5, -100.0, -22.5], [300.0, 100.0, 22.5])) },
        ),
        (
            // The far side normal points away from the rail.
            "wrong side refused",
            json!([
                ["sketch.create", {"plane": "XY", "name": "PostLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[0, -100, 0], [0, 100, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "PostLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Post"}],
                ["sketch.create", {"plane": "XY", "name": "BarLine"}],
                ["sketch.options", {"sketch_3d": true}],
                ["sketch.line3d", {"points": [[100, 0, 0], [300, 0, 0]]}],
                ["sketch.finish", {}],
                ["frame.member", {"sketch": "BarLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Bar"}],
                ["frame.trim", {"members": ["Bar"], "to": {"member": "Post", "side": "right"}}]
            ]),
            Refused("faces away"),
        ),
    ];
    for (what, steps, want) in cases {
        let mut s = Session::default();
        let steps = steps.as_array().unwrap();
        let (last, before) = steps.split_last().unwrap();
        for step in before {
            run(&mut s, step[0].as_str().unwrap(), step[1].clone());
        }
        match want {
            Refused(why) => {
                let err = s.execute(last[0].as_str().unwrap(), &last[1]).unwrap_err().to_string();
                assert!(err.contains(why), "{what}: {err}");
            }
            Built { bodies: count, volume, bbox } => {
                run(&mut s, last[0].as_str().unwrap(), last[1].clone());
                let got = bodies(&mut s);
                assert_eq!(got.len(), count, "{what}: {got:?}");
                let v: f64 = got.iter().map(|b| b.1).sum();
                assert!(rel(v, volume) < 1e-6, "{what}: volume {v}, want {volume}");
                if let Some((lo, hi)) = bbox {
                    let min = got.iter().fold([f64::INFINITY; 3], |m, b| std::array::from_fn(|i| m[i].min(b.2[i])));
                    let max = got.iter().fold([f64::NEG_INFINITY; 3], |m, b| std::array::from_fn(|i| m[i].max(b.3[i])));
                    assert!(near3(min, lo) && near3(max, hi), "{what}: box {min:?} {max:?}, want {lo:?} {hi:?}");
                }
            }
        }
    }
}

/// A trimmed member's end takes an end cap as any end does, and the cap reads the member's
/// trimmed length: an inward cap longer than the trimmed member is refused, though the member
/// as first made was long enough for it.
#[test]
fn an_end_cap_closes_a_trimmed_members_end() {
    let mut s = capped_post(square_tube());
    run(&mut s, "frame.trim", json!({"members": ["Post"], "to": {"plane": {"origin": [0, 0, 250], "normal": [0, 0, 1]}}, "end": "end"}));
    let top = face_pick(&s, "Post", [18.5, 0.0, 250.0], [0.0, 0.0, 1.0]);
    let before = s.doc.to_json();
    let e = s.execute("frame.end_cap", &json!({"faces": [top.clone()], "thickness": 260, "direction": "inward"})).unwrap_err().to_string();
    assert!(e.contains("needs a longer member"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6}));
    let cap = measured(&mut s, "Post End Cap");
    assert!(rel(cap.1, 40.0 * 40.0 * 6.0) < 1e-9, "{cap:?}");
    assert!(near3(cap.2, [-20.0, -20.0, 250.0]) && near3(cap.3, [20.0, 20.0, 256.0]), "{cap:?}");
}

/// The 40 x 20 section starts at (0, 0), so its centre is (20, 10), off the path.
/// A 90-degree turn keeps that centre: bounds (10, -10)..(30, 30). Trimming at z=180
/// leaves 40*20*180 material; the cap starts there, while the Rotate pivot stays at z=150.
#[test]
fn an_off_centre_rectangular_member_rotates_then_trims_and_caps_after_reopen() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Post path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Post path", "name": "Post member", "body_name": "Post", "anchor": "bottom_left",
            "profile": {"kind": "bar", "width": 40, "height": 20}}),
    );
    let side = face_pick(&s, "Post", [40.0, 10.0, 150.0], [1.0, 0.0, 0.0]);
    run(&mut s, "frame.rotate_member", json!({"face": side, "angle": "90 deg"}));
    run(&mut s, "frame.trim", json!({"members": ["Post"], "to": {"plane": {"origin": [0, 0, 180], "normal": [0, 0, 1]}}, "end": "end"}));
    let top = face_pick(&s, "Post", [20.0, 10.0, 180.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for mut session in [s, reopened] {
        let post = measured(&mut session, "Post");
        assert!(rel(post.1, 40.0 * 20.0 * 180.0) < 1e-9, "{post:?}");
        assert!(near3(post.2, [10.0, -10.0, 0.0]) && near3(post.3, [30.0, 30.0, 180.0]), "{post:?}");
        assert!(near3(post.4, [20.0, 10.0, 90.0]), "{post:?}");
        let cap = measured(&mut session, "Post End Cap");
        assert!(rel(cap.1, 40.0 * 20.0 * 6.0) < 1e-9, "{cap:?}");
        assert!(near3(cap.2, [10.0, -10.0, 180.0]) && near3(cap.3, [30.0, 30.0, 186.0]), "{cap:?}");
        let state = session.model.state();
        let record = state.frame_members.iter().find(|r| r.body == "Post").unwrap();
        assert!(record.ends[0].is_none());
        let end = record.ends[1].as_ref().unwrap();
        assert!((end.origin.z - 180.0).abs() < 1e-6 && end.normal().z > 1.0 - 1e-9, "{end:?}");
        let solidcraft_doc::FeatureKind::FrameMemberTurn { member, .. } = &turn_step(&session).kind else { panic!("not a turn") };
        let pivot = solidcraft_doc::end_cap::member_pivot(&session.doc, &state, member).unwrap();
        assert!(near3([pivot.x, pivot.y, pivot.z], [20.0, 10.0, 150.0]), "{pivot:?}");
    }
}

/// The member of an L frame (0,0)-(300,0)-(300,300) that runs along x, and the one along y.
fn l_frame_members(s: &mut Session) -> (Measured, Measured) {
    let bs = bodies(s);
    assert_eq!(bs.len(), 2, "{bs:?}");
    let along_x = bs.iter().find(|b| (b.3[1] - b.2[1] - 40.0).abs() < 1e-6).cloned().unwrap_or_else(|| panic!("{bs:?}"));
    let along_y = bs.iter().find(|b| b.0 != along_x.0).cloned().unwrap_or_else(|| panic!("{bs:?}"));
    (along_x, along_y)
}

/// Trimming the free end of a jointed member keeps the cut at its corner: the member loses only
/// what lies before the trim plane, and the other member is untouched.
#[test]
fn trimming_a_jointed_members_free_end_keeps_its_corner_cut() {
    for corner in ["auto", "mitre", "butt"] {
        let (mut s, made) = polyline_frame(json!([[0, 0], [300, 0], [300, 300]]), corner);
        made.unwrap();
        let (a, b) = l_frame_members(&mut s);
        run(&mut s, "frame.trim", json!({"members": [a.0], "to": {"plane": {"origin": [100, 0, 0], "normal": [1, 0, 0]}}, "end": "start"}));
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for mut session in [s, reopened] {
            let trimmed = measured(&mut session, &a.0);
            // Only the 100 mm before the plane goes: the corner end, its cut and its reach stay.
            assert!(rel(trimmed.1, a.1 - tube_area() * 100.0) < MEASURED, "{corner}: {trimmed:?} from {a:?}");
            assert!(near3(trimmed.2, [100.0, a.2[1], a.2[2]]) && near3(trimmed.3, a.3), "{corner}: {trimmed:?} from {a:?}");
            assert_eq!(measured(&mut session, &b.0), b, "{corner}: the other member changed");
        }
    }
}

/// Trimming a jointed member at its corner replaces that corner's cut with the trim's.
#[test]
fn trimming_a_jointed_member_at_its_corner_replaces_the_corner_cut() {
    for corner in ["auto", "mitre", "butt"] {
        let (mut s, made) = polyline_frame(json!([[0, 0], [300, 0], [300, 300]]), corner);
        made.unwrap();
        let (a, _) = l_frame_members(&mut s);
        run(&mut s, "frame.trim", json!({"members": [a.0], "to": {"plane": {"origin": [200, 0, 0], "normal": [1, 0, 0]}}, "end": "end"}));
        let trimmed = measured(&mut s, &a.0);
        // Square at its start (x = 0), square at the plane.
        assert!(rel(trimmed.1, tube_area() * 200.0) < MEASURED, "{corner}: {trimmed:?}");
        assert!(near3(trimmed.2, [0.0, -20.0, -20.0]) && near3(trimmed.3, [200.0, 20.0, 20.0]), "{corner}: {trimmed:?}");
    }
}

/// A coped end is no plane: trimming the other end of a coped member cuts it there and keeps the
/// cope, as it does the plain butt of the member it is coped to.
#[test]
fn trimming_the_free_end_of_a_coped_member_keeps_its_cope() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "V"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [300, 0], [300, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "V", "profile": tube(), "corner": "butt", "coped": true}));
    let (a, b) = l_frame_members(&mut s);
    run(&mut s, "frame.trim", json!({"members": [a.0], "to": {"plane": {"origin": [100, 0, 0], "normal": [1, 0, 0]}}, "end": "start"}));
    run(&mut s, "frame.trim", json!({"members": [b.0], "to": {"plane": {"origin": [0, 200, 0], "normal": [0, 1, 0]}}, "end": "end"}));
    let (ta, tb) = (measured(&mut s, &a.0), measured(&mut s, &b.0));
    // Each loses only the square-ended 100 mm past its plane; its corner end is as it was.
    assert!(rel(ta.1, a.1 - tube_area() * 100.0) < MEASURED, "{ta:?} from {a:?}");
    assert!(near3(ta.2, [100.0, a.2[1], a.2[2]]) && near3(ta.3, a.3), "{ta:?} from {a:?}");
    assert!(rel(tb.1, b.1 - tube_area() * 100.0) < MEASURED, "{tb:?} from {b:?}");
    assert!(near3(tb.2, b.2) && near3(tb.3, [b.3[0], 200.0, b.3[2]]), "{tb:?} from {b:?}");
}

/// In a channel frame (600 x 400, Auto, Fit Ends), I-beams (Butt, Fit Ends) up x = 300 and along the
/// diagonal (0, 0)-(600, 400): the post is split where the diagonal crosses it, its first piece from
/// the top channel down to the diagonal. Trimmed to the diagonal it is cut there, its fitted top
/// end kept, whichever end it is told to move or Nearer End: read as the piece it is, not its line.
#[test]
fn a_piece_split_where_a_beam_crosses_trims_to_that_beam() {
    for end in [None, Some("end")] {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        let channel = json!({"kind": "channel", "height": 100, "width": 50, "web": 6, "flange": 8});
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": channel, "corner": "auto", "fit_ends": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Beams"}));
        run(&mut s, "sketch.line", json!({"points": [[300, 400], [300, 0]]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [600, 400]]}));
        run(&mut s, "sketch.finish", json!({}));
        let beam = json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7});
        run(&mut s, "frame.member", json!({"sketch": "Beams", "profile": beam, "corner": "butt", "fit_ends": true, "body_name": "Beam"}));
        let bs = bodies(&mut s);
        // The post's top piece: up x = 300, from the top channel down to the diagonal.
        let post = bs
            .iter()
            .find(|b| (b.2[0] - 275.0).abs() < 1e-6 && (b.3[0] - 325.0).abs() < 1e-6 && b.3[1] > 350.0)
            .cloned()
            .unwrap_or_else(|| panic!("{bs:?}"));
        let diagonal = bs.iter().find(|b| b.3[0] - b.2[0] > 400.0 && b.3[1] - b.2[1] > 300.0).cloned().unwrap_or_else(|| panic!("{bs:?}"));
        let mut p = json!({"members": [post.0], "to": diagonal.0});
        if let Some(end) = end {
            p["end"] = json!(end);
        }
        run(&mut s, "frame.trim", p);
        let cut = measured(&mut s, &post.0);
        assert!(near3(cut.3, post.3) && cut.1 > 0.0 && cut.2[1] > 150.0 && cut.2[1] < 250.0, "{end:?}: {cut:?} from {post:?}");
    }
}

/// The same frame: the post's lower piece, split off below the diagonal, is a member as any other.
/// The bottom channel, which crosses it, is trimmed back to it at its end, against the side it
/// meets; then the piece, trimmed at its end (the bottom) to a plane at y = 100, is cut there, its
/// top kept where the diagonal split it.
/// An L of box tube with a mitred corner at the origin: members on x = 0…`along_x` and y = 0…500.
fn mitred_l(s: &mut Session, along_x: f64, size: f64, wall: f64) -> Vec<String> {
    run(s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(s, "sketch.line", json!({"points": [[along_x, 0], [0, 0], [0, 500]]}));
    run(s, "sketch.finish", json!({}));
    let tube = json!({"kind": "rect_tube", "width": size, "height": size, "wall": wall});
    made(&run(s, "frame.member", json!({"sketch": "L", "profile": tube, "corner": "mitre", "body_name": "M"})))
}

/// The free end of a mitred member (square at x = 1000) trimmed to the slanted plane x + y = 1010: it lies past part
/// of the end (y > 10) and short of the rest, so the end is both cut and extended to it. The section is symmetric
/// about y = 0, so the member gains 10 mm of its section: 1% of its 1000 mm.
#[test]
fn a_jointed_members_end_trimmed_to_a_slanted_plane_is_cut_and_extended_to_it() {
    let mut s = Session::default();
    let m = mitred_l(&mut s, 1000.0, 40.0, 3.0);
    let volume = |s: &mut Session| bodies(s).into_iter().find(|b| b.0 == m[0]).unwrap();
    let before = volume(&mut s);
    run(&mut s, "frame.trim", json!({"members": [m[0]], "to": {"plane": {"origin": [1010, 0, 0], "normal": [1, 1, 0]}}}));
    let after = volume(&mut s);
    assert!((after.3[0] - 1030.0).abs() < 1e-6, "the end reaches x = 1030 at y = -20: {after:?}");
    assert!((after.1 - before.1 * 1.01).abs() < 1e-6 * before.1, "{before:?} -> {after:?}");
}

/// A 60 mm member of 80 mm box tube, mitred at x = 0 (the mitre reaches x = 40, past its middle at x = 30), extended
/// to x = 200: the stock run out to the new end keeps the mitre, so the member is its section times 200 mm.
#[test]
fn a_short_mitred_member_extended_keeps_its_mitre() {
    let mut s = Session::default();
    let m = mitred_l(&mut s, 60.0, 80.0, 5.0);
    let volume = |s: &mut Session| bodies(s).into_iter().find(|b| b.0 == m[0]).unwrap().1;
    let before = volume(&mut s);
    run(&mut s, "frame.trim", json!({"members": [m[0]], "to": {"plane": {"origin": [200, 0, 0], "normal": [1, 0, 0]}}}));
    let after = volume(&mut s);
    assert!((after - before * 200.0 / 60.0).abs() < 1e-6 * after, "{before} -> {after}");
}

#[test]
fn a_piece_split_off_a_line_trims_and_is_trimmed_to() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let channel = json!({"kind": "channel", "height": 100, "width": 50, "web": 6, "flange": 8});
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": channel, "corner": "auto", "fit_ends": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Beams"}));
    run(&mut s, "sketch.line", json!({"points": [[300, 400], [300, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [600, 400]]}));
    run(&mut s, "sketch.finish", json!({}));
    let beam = json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7});
    run(&mut s, "frame.member", json!({"sketch": "Beams", "profile": beam, "corner": "butt", "fit_ends": true, "body_name": "Beam"}));
    let bs = bodies(&mut s);
    let lower = bs
        .iter()
        .find(|b| (b.2[0] - 275.0).abs() < 1e-6 && (b.3[0] - 325.0).abs() < 1e-6 && b.2[1] < 50.0)
        .cloned()
        .unwrap_or_else(|| panic!("{bs:?}"));
    let bottom = bs.iter().find(|b| b.3[1] < 30.0 && b.3[0] - b.2[0] > 500.0).cloned().unwrap_or_else(|| panic!("{bs:?}"));
    run(&mut s, "frame.trim", json!({"members": [bottom.0], "to": lower.0, "end": "end"}));
    let back = measured(&mut s, &bottom.0);
    // Its end moved back to the post's near side (x = 275 or 325), whichever way its line runs.
    let kept = if back.2[0] < 0.0 { back.3[0] - 275.0 } else { back.2[0] - 325.0 };
    assert!(kept.abs() < 1e-6, "{back:?} from {bottom:?}");
    run(&mut s, "frame.trim", json!({"members": [lower.0], "to": {"plane": {"origin": [0, 100, 0], "normal": [0, 1, 0]}}, "end": "end"}));
    let cut = measured(&mut s, &lower.0);
    assert!((cut.2[1] - 100.0).abs() < 1e-6 && (cut.3[1] - lower.3[1]).abs() < 1e-6, "{cut:?} from {lower:?}");
}

/// A channel frame (Auto, Fit Ends) with an I-beam butted across it (Butt, Fit Ends): both of the
/// I-beam's ends are fitted to the channels. It is trimmed back at one end, then extended there
/// past the frame; its other end keeps its fit throughout.
#[test]
fn an_i_beam_fitted_into_a_channel_frame_trims_and_extends_keeping_its_other_fit() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let channel = json!({"kind": "channel", "height": 100, "width": 50, "web": 6, "flange": 8});
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": channel, "corner": "auto", "fit_ends": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cross"}));
    run(&mut s, "sketch.line", json!({"points": [[300, 0], [300, 400]]}));
    run(&mut s, "sketch.finish", json!({}));
    let beam = json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7});
    run(&mut s, "frame.member", json!({"sketch": "Cross", "profile": beam, "corner": "butt", "fit_ends": true, "body_name": "Beam"}));
    let before = measured(&mut s, "Beam");
    let ends = s.model.state().member_ends(s.doc.features.last().unwrap().id).to_vec();
    assert!(ends.iter().any(|e| e.body == "Beam" && e.ends.iter().all(|c| matches!(c, solidcraft_doc::frame_corners::EndCut::Fitted))), "{ends:?}");
    // Back to y = 300: cut there, its start (fitted at y = 0) untouched.
    run(&mut s, "frame.trim", json!({"members": ["Beam"], "to": {"plane": {"origin": [0, 300, 0], "normal": [0, 1, 0]}}, "end": "end"}));
    let cut = measured(&mut s, "Beam");
    assert!((cut.3[1] - 300.0).abs() < 1e-6 && near3(cut.2, before.2) && cut.1 < before.1, "{cut:?} from {before:?}");
    // Out past the frame to y = 500: one solid from its fitted start to the plane.
    run(&mut s, "frame.trim", json!({"members": ["Beam"], "to": {"plane": {"origin": [0, 500, 0], "normal": [0, 1, 0]}}, "end": "end"}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for mut session in [s, reopened] {
        let out = measured(&mut session, "Beam");
        assert!((out.3[1] - 500.0).abs() < 1e-6 && near3(out.2, before.2) && out.1 > before.1, "{out:?} from {before:?}");
    }
}

/// The pair runs vertically at x=600. Its centred 40 x 20 bar ends at z=250 after Trim.
#[test]
fn general_trim_keeps_a_pair_only_members_section_after_reopen() {
    let mut s = Session::default();
    box_frame(&mut s);
    let made = run(
        &mut s,
        "frame.member",
        json!({"profile": {"kind": "bar", "width": 40, "height": 20},
        "pairs": [upright()], "anchor": "center", "body_name": "Pair"}),
    );
    let solidcraft_doc::FeatureKind::FrameMember { path_sketch, .. } = member_kind(&s, &made["feature"]) else { panic!("not a frame member") };
    assert!(path_sketch.is_none());
    run(&mut s, "frame.trim", json!({"members": ["Pair"], "to": {"plane": {"origin": [0, 0, 250], "normal": [0, 0, 1]}}, "end": "end"}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for mut session in [s, reopened] {
        let bar = measured(&mut session, "Pair");
        assert!(rel(bar.1, 40.0 * 20.0 * 250.0) < 1e-9, "{bar:?}");
        assert!(near3(bar.2, [580.0, -10.0, 0.0]) && near3(bar.3, [620.0, 10.0, 250.0]), "{bar:?}");
    }
}

/// Moving the occurrence that places a trim's target face trims the member again: the incremental
/// model gives what a model built from scratch does.
#[test]
fn moving_a_trim_targets_occurrence_trims_as_from_scratch() {
    let mut s = Session::default();
    let bar = members_3d(&mut s, "Bar", &[([100.0, 0.0, 0.0], [300.0, 0.0, 0.0])]);
    run(&mut s, "solid.box", json!({"length": 10, "width": 100, "height": 100, "corner": [0, -50, -50], "body_name": "Plate"}));
    let holder = run(&mut s, "component.create", json!({"name": "Holder", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": "Holder:1", "translate": [20, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    std::sync::Arc::make_mut(&mut s.doc).body_components.insert("Plate".into(), holder);
    s.refresh();
    // The plate's face at x = 10 in its component, x = 30 where its occurrence places it.
    let face = face_pick(&s, "Plate", [10.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    let face = json!({"body": "Plate", "index": face["index"], "face": [30.0, 0.0, 0.0]});
    run(&mut s, "frame.trim", json!({"members": bar, "to": {"plane": face}}));
    let trimmed = measured(&mut s, "Bar");
    assert!((trimmed.2[0] - 30.0).abs() < 1e-6, "{trimmed:?}");
    run(&mut s, "occurrence.move", json!({"occurrence": "Holder:1", "translate": [50, 0, 0]}));
    let warm = bodies(&mut s);
    let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let cold = bodies(&mut cold);
    assert_eq!(warm.len(), cold.len(), "{warm:?} vs {cold:?}");
    for (w, c) in warm.iter().zip(&cold) {
        assert!(w.0 == c.0 && rel(w.1, c.1) < 1e-9 && near3(w.2, c.2) && near3(w.3, c.3), "{w:?} vs {c:?}");
    }
    assert!((measured(&mut s, "Bar").2[0] - trimmed.2[0]).abs() > 1.0, "the trim followed the move");
}

/// A trim pasted with the members and the face it trims to targets their copies: the pasted bar
/// ends on the pasted plate's face, not on the face of the plate it was copied from.
#[test]
fn a_pasted_trim_trims_to_the_pasted_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 100, "height": 100, "corner": [0, -50, -50], "body_name": "Plate", "name": "Plate box"}));
    let bar = members_3d(&mut s, "Bar", &[([100.0, 0.0, 0.0], [300.0, 0.0, 0.0])]);
    let face = face_pick(&s, "Plate", [10.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    run(&mut s, "frame.trim", json!({"members": bar, "to": {"plane": face}, "name": "Butt"}));
    assert!((measured(&mut s, "Bar").2[0] - 10.0).abs() < 1e-6);
    // The member feature made by `members_3d` is Member1.
    run(&mut s, "timeline.copy", json!({"features": ["Plate box", "Bar", "Member1", "Butt"]}));
    let pasted = run(&mut s, "timeline.paste", json!({"translate": [200, 500, 0]}));
    assert!(pasted["errors"].as_array().unwrap().is_empty(), "{pasted}");
    let all = bodies(&mut s);
    let copy =
        all.iter().find(|b| b.0.starts_with("Bar") && b.2[1] > 400.0).cloned().unwrap_or_else(|| panic!("no pasted bar: {all:?} after {pasted}"));
    // The pasted plate's face is at x = 210: the pasted bar, 300 to 500, is extended back to it.
    assert!(near3(copy.2, [210.0, 477.5, -22.5]) && near3(copy.3, [500.0, 522.5, 22.5]), "{copy:?}");
    assert!((measured(&mut s, "Bar").2[0] - 10.0).abs() < 1e-6, "the original keeps its trim");
    // A moved trim to a face the paste leaves behind is refused, as a moved sketch on one is.
    run(&mut s, "timeline.copy", json!({"features": ["Bar", "Member1", "Butt"]}));
    let refused = s.execute("timeline.paste", &json!({"translate": [0, 900, 0]})).unwrap_err().to_string();
    assert!(refused.contains("external exact face attachment"), "{refused}");
}

#[test]
fn trimming_a_turned_group_keeps_its_own_section_and_the_other_group_after_reopen() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Posts"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]}));
    run(&mut s, "sketch.line3d", json!({"points": [[100, 0, 0], [100, 0, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Posts", "profile": {"kind": "bar", "width": 40, "height": 20},
        "groups": [{"lines": ["w1"], "anchor": "center", "body_name": "A"},
                   {"lines": ["w2"], "anchor": "bottom_left", "angle": "90 deg", "body_name": "B"}]}),
    );
    let other = measured(&mut s, "A");
    run(&mut s, "frame.trim", json!({"members": ["B"], "to": {"plane": {"origin": [0, 0, 180], "normal": [0, 0, 1]}}, "end": "end"}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for mut session in [s, reopened] {
        let b = measured(&mut session, "B");
        // A 90-degree turn of a bottom-left anchored 40x20 section at x=100
        // occupies x=80..100 and y=0..40. Its trimmed length is 180.
        assert!(rel(b.1, 40.0 * 20.0 * 180.0) < 1e-9, "{b:?}");
        assert!(near3(b.2, [80.0, 0.0, 0.0]) && near3(b.3, [100.0, 40.0, 180.0]), "{b:?}");
        let a = measured(&mut session, "A");
        assert!(rel(a.1, other.1) < 1e-9 && near3(a.2, other.2) && near3(a.3, other.3), "{a:?} vs {other:?}");
    }
}

#[test]
fn a_trimmed_member_keeps_its_gusset_identity_after_cached_reopen() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Post path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let drawn = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[0,0,300]]}));
    let line = drawn["created"]["wires"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let feature =
        run(&mut s, "frame.member", json!({"sketch":"Post path","profile":{"kind":"bar","width":40,"height":40},"body_name":"Post"}))["feature"]
            .as_u64()
            .unwrap();
    run(&mut s, "solid.box", json!({"corner":[20,-20,0],"length":300,"width":40,"height":40,"body_name":"Rail"}));
    run(&mut s, "frame.trim", json!({"members":["Post"],"to":{"plane":{"origin":[0,0,200],"normal":[0,0,1]}},"end":"end"}));
    let saved = s.model.saved(&s.doc).unwrap();
    let mut cached = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    cached.model = solidcraft_doc::Model::adopt(&cached.doc, &saved).unwrap();
    for mut session in [s, cached] {
        let before = measured(&mut session, "Post");
        assert!(rel(before.1, 40.0 * 40.0 * 200.0) < 1e-9, "{before:?}");
        let params = gusset_args(&session);
        let id = run(&mut session, "frame.gusset", params)["feature"].as_u64().unwrap();
        let solidcraft_doc::FeatureKind::FrameGusset { supports, .. } = &session.doc.feature(id).unwrap().kind else { panic!("not a gusset") };
        let member = supports[0].member.as_ref().unwrap();
        assert_eq!(member.feature.0, feature);
        assert_eq!(member.line, line);
        assert!(rel(gusset_volume(&session), 80.0 * 100.0 / 2.0 * 6.0) < 1e-7);
        let after = measured(&mut session, "Post");
        assert!(rel(after.1, before.1) < 1e-9 && near3(after.2, before.2) && near3(after.3, before.3), "{after:?} vs {before:?}");
    }
}

/// One 100 mm radius quarter bend between a 200 mm and a 300 mm straight.
fn chassis_path(s: &mut Session) -> Vec<String> {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Chassis"}));
    let mut ids = Vec::new();
    for (cmd, p) in [
        ("sketch.line", json!({"points": [[100, -200], [100, 0]]})),
        ("sketch.arc.three_point", json!({"start": [100, 0], "through": [100.0 / 2f64.sqrt(), 100.0 / 2f64.sqrt()], "end": [0, 100]})),
        // Deliberately drawn backwards: selection order, rather than drawing direction,
        // decides how the segments connect.
        ("sketch.line", json!({"points": [[-300, 100], [0, 100]]})),
    ] {
        ids.extend(run(s, cmd, p)["created"]["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()));
    }
    run(s, "sketch.finish", json!({}));
    ids
}

#[test]
fn a_continuous_straight_member_rotates_about_its_profile_centre_and_keeps_its_cap() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Post path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Post path", "lines": ["w1"], "continuous": true, "name": "Post member", "body_name": "Post",
            "profile": square_tube(), "anchor": "bottom_left"}),
    );
    let flat = measured(&mut s, "Post");
    let c = flat.4;
    let face = face_pick(&s, "Post", [c[0] + 20.0, c[1], c[2]], [1.0, 0.0, 0.0]);
    run(&mut s, "frame.rotate_member", json!({"face": face, "angle": "45 deg"}));
    let solidcraft_doc::FeatureKind::FrameMemberTurn { member, .. } = &turn_step(&s).kind else { panic!("missing turn") };
    assert_eq!(member.line, "$path");
    let turned = measured(&mut s, "Post");
    assert!(near3(turned.4, c), "the off-axis profile centre must stay put: {turned:?} vs {flat:?}");
    assert!(rel(turned.3[0] - turned.2[0], 40.0 * 2f64.sqrt()) < 1e-9, "{turned:?}");
    assert!(rel(turned.1, flat.1) < 1e-9, "{turned:?} vs {flat:?}");
    let top = face_pick(&s, "Post", [c[0] + 18.5 / 2f64.sqrt(), c[1] + 18.5 / 2f64.sqrt(), 300.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_cap", json!({"faces": [top], "thickness": 6}));
    let cap = measured(&mut s, "Post End Cap");
    assert!(rel(cap.1, 40.0 * 40.0 * 6.0) < 1e-9, "{cap:?}");
    assert!(rel(cap.3[0] - cap.2[0], 40.0 * 2f64.sqrt()) < 1e-9, "the cap must use the turned section: {cap:?}");
    assert!(near3(cap.4, [c[0], c[1], 303.0]), "{cap:?}");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let again = measured(&mut reopened, "Post End Cap");
    assert!(same_box((again.2, again.3), (cap.2, cap.3)) && near3(again.4, cap.4), "{again:?} vs {cap:?}");
}

#[test]
fn rotate_member_refuses_a_curved_path_without_changing_it() {
    let mut s = Session::default();
    let ids = chassis_path(&mut s);
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Chassis", "lines": ids, "continuous": true,
            "profile": {"kind": "bar", "width": 20, "height": 10}, "body_name": "Hoop"}),
    );
    let side = face_pick(&s, "Hoop", [110.0, -100.0, 0.0], [1.0, 0.0, 0.0]);
    let before = s.doc.to_json();
    let e = s.execute("frame.rotate_member", &json!({"face": side, "angle": "45 deg"})).unwrap_err().to_string();
    assert!(e.contains("rotation on curved frame members"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_continuous_member_refuses_an_up_axis_other_than_z_without_changing_the_design() {
    let mut s = Session::default();
    let ids = chassis_path(&mut s);
    let before = s.doc.to_json();
    let e = s
        .execute(
            "frame.member",
            &json!({"sketch": "Chassis", "lines": ids, "continuous": true, "up": "Y", "profile": {"kind": "bar", "width": 20, "height": 10}}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("take world Z as up"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn explicit_arcs_make_round_and_rectangular_members_without_changing_all_lines() {
    for profile in [
        json!({"kind": "round_tube", "diameter": 20, "wall": 2}),
        json!({"kind": "rect_tube", "width": 20, "height": 10, "wall": 2, "outer_radius": 0}),
    ] {
        let mut s = Session::default();
        let ids = chassis_path(&mut s);
        run(&mut s, "frame.member", json!({"sketch": "Chassis", "lines": [ids[1]], "profile": profile}));
        assert_eq!(bodies(&mut s).len(), 1);
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "frame.member", json!({"sketch": "Chassis", "profile": profile}));
        assert_eq!(bodies(&mut s).len(), 2, "all lines still selects only straight lines");
    }
}

#[test]
fn continuous_member_keeps_one_identity_through_reversal_edit_reopen_and_undo() {
    let mut s = Session::default();
    let ids = chassis_path(&mut s);
    let profile = json!({"kind": "round_tube", "diameter": 20, "wall": 2});
    let params = json!({"sketch": "Chassis", "lines": ids, "continuous": true, "profile": profile, "body_name": "Hoop"});
    let fid = run(&mut s, "frame.member", params)["feature"].clone();
    let bs = bodies(&mut s);
    assert_eq!(bs.len(), 1);
    assert_eq!(bs[0].0, "Hoop");
    run(&mut s, "edit.undo", json!({}));
    assert!(bodies(&mut s).is_empty());
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "body.rename", json!({"body": "Hoop", "name": "Main hoop"}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": fid, "command": "frame.member", "params": {
            "sketch": "Chassis", "lines": ids, "continuous": true,
            "profile": {"kind": "round_tube", "diameter": 20, "wall": 3}, "body_name": "Hoop"
        }}),
    );
    let bs = bodies(&mut s);
    assert_eq!(bs[0].0, "Main hoop");
    let saved = s.model.saved(&s.doc).unwrap();
    let member = saved.records["model_bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Main hoop").unwrap();
    assert_eq!(member["frame_member_line"].as_str(), Some("$path"));
    let kind = &s.doc.feature(fid.as_u64().unwrap()).unwrap().kind;
    assert_eq!(solidcraft_doc::frame::member_line_ids(&s.model.state(), kind).unwrap(), ["$path"]);
    let solidcraft_doc::FeatureKind::FrameMember { names, .. } = kind else { panic!("not a member") };
    assert_eq!(names.get("$path").map(String::as_str), Some("Main hoop"));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(bodies(&mut reopened).into_iter().map(|b| b.0).collect::<Vec<_>>(), ["Main hoop"]);
    run(&mut s, "edit.undo", json!({}));
    // Reverse the traversal, including the bend, without changing the member identity.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": fid, "command": "frame.member", "params": {
            "sketch": "Chassis", "lines": ids.iter().rev().collect::<Vec<_>>(), "continuous": true, "profile": profile, "body_name": "Hoop"
        }}),
    );
    assert_eq!(bodies(&mut s)[0].0, "Main hoop");
    // An explicit change of the base name still renames the physical path member.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": fid, "command": "frame.member", "params": {
            "sketch": "Chassis", "lines": ids, "continuous": true, "profile": profile, "body_name": "Rear hoop"
        }}),
    );
    assert_eq!(bodies(&mut s)[0].0, "Rear hoop");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(bodies(&mut s)[0].0, "Main hoop");
}

#[test]
fn invalid_continuous_path_selection_is_atomic() {
    let mut s = Session::default();
    let ids = chassis_path(&mut s);
    let original = s.doc.to_json();
    for (extra, why) in [
        (json!({"continuous": true}), "explicit"),
        (json!({"continuous": 1, "lines": ids}), "continuous"),
        (json!({"continuous": true, "lines": [ids[0], ids[2]]}), "pick the curves in order along the path"),
        (json!({"continuous": true, "lines": [ids[0], ids[2], ids[1]]}), "pick the curves in order along the path"),
        (json!({"continuous": true, "lines": [ids[0], ids[1], ids[1]]}), "twice"),
    ] {
        let mut p = json!({"sketch": "Chassis", "profile": {"kind": "round_tube", "diameter": 20, "wall": 2}});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let err = s.execute("frame.member", &p).unwrap_err().to_string();
        assert!(err.contains(why), "{p}: {err}");
        assert_eq!(s.doc.to_json(), original);
        assert!(bodies(&mut s).is_empty());
    }
    rectangle_frame(&mut s);
    let err = s.execute("frame.member", &json!({"sketch": "Frame", "lines": ["l1", "l2"], "continuous": true, "profile": tube()})).unwrap_err();
    assert!(err.to_string().contains("tangent"), "{err}");
}

#[test]
fn curved_member_follows_radius_parameters_and_a_different_component_frame() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "R", "expression": "100 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bend"}));
    let arc = run(
        &mut s,
        "sketch.arc.three_point",
        json!({
            "start": ["R", 0], "through": ["R * 0.7071067811865476", "R * 0.7071067811865476"], "end": [0, "R"]
        }),
    )["created"]["curves"][0]
        .clone();
    run(&mut s, "sketch.finish", json!({}));
    let c = run(&mut s, "component.create", json!({"name": "Bent tube", "grounded": false}))["component"].as_u64().unwrap();
    let o = s.doc.occurrence_of(c).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": o, "translate": [0, 0, 100], "capture": true}));
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Bend", "lines": [arc], "continuous": true,
        "profile": {"kind": "round_tube", "diameter": 20, "wall": 2}}),
    );
    let b = bodies(&mut s).remove(0);
    run(&mut s, "parameters.change", json!({"name": "R", "expression": "150 mm"}));
    let after = bodies(&mut s).remove(0);
    assert_eq!(after.0, b.0);
    // A quarter bend of radius R is R*pi/2 long; the 20 x 2 tube's section is pi*(10^2 - 8^2) = 36*pi.
    assert!(rel(b.1, 36.0 * PI * 50.0 * PI) < 1e-6, "{b:?}");
    assert!(rel(after.1, 36.0 * PI * 75.0 * PI) < 1e-6, "{after:?}");
}

fn measured_frames(s: &mut Session) -> serde_json::Map<String, Value> {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().to_string(), b.clone())).collect()
}

fn v3(v: &Value) -> [f64; 3] {
    [f(&v[0]), f(&v[1]), f(&v[2])]
}

#[test]
fn a_continuous_round_member_traversed_backwards_has_its_closed_form_mass_properties() {
    let mut s = Session::default();
    let ids = chassis_path(&mut s);
    let lines: Vec<&String> = ids.iter().rev().collect();
    let profile = json!({"kind": "round_tube", "diameter": 20, "wall": 2});
    run(&mut s, "frame.member", json!({"sketch": "Chassis", "lines": lines, "continuous": true, "profile": profile, "body_name": "Main hoop"}));
    // r_o = 10, r_i = 8, R = 100: A = pi*(r_o^2 - r_i^2) = 36*pi along L = 200 + R*pi/2 + 300.
    let (area, length) = (36.0 * PI, 500.0 + 50.0 * PI);
    let m = measured_frames(&mut s);
    assert_eq!(m.len(), 1, "the bend stays one physical member: {m:?}");
    let b = &m["Main hoop"];
    assert!(rel(f(&b["volume_mm3"]), area * length) < 1e-6, "{b}");
    assert!(rel(f(&b["area_mm2"]), 2.0 * PI * 18.0 * length + 2.0 * area) < 1e-6, "{b}");
    // First moments of each straight and of the quarter torus, whose section has I/A = (r_o^2 + r_i^2)/4 = 41.
    assert!(near3(v3(&b["center_of_mass"]), [(-15000.0 + 41.0) / length, (20000.0 + 41.0) / length, 0.0]), "{b}");
    assert!(near3(v3(&b["bbox"]["min"]), [-300.0, -200.0, -10.0]) && near3(v3(&b["bbox"]["max"]), [110.0, 110.0, 10.0]), "{b}");
}

#[test]
fn a_continuous_rectangular_member_is_its_section_area_times_the_developed_centreline() {
    let mut s = Session::default();
    let ids = chassis_path(&mut s);
    let profile = json!({"kind": "rect_tube", "width": 20, "height": 10, "wall": 2, "outer_radius": 0});
    run(&mut s, "frame.member", json!({"sketch": "Chassis", "lines": ids, "continuous": true, "profile": profile, "body_name": "Hoop"}));
    // A centred 20 x 10 x 2 section, 200 - 16*6 = 104 mm^2, carried round the bend.
    let m = measured_frames(&mut s);
    assert_eq!(m.len(), 1, "{m:?}");
    assert!(rel(f(&m["Hoop"]["volume_mm3"]), 104.0 * (500.0 + 50.0 * PI)) < 1e-6, "{m:?}");
}

#[test]
fn two_compound_spatial_bends_carry_a_rectangular_section_without_restarting_its_up_direction() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Chassis"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let h = 100.0 / 2f64.sqrt();
    run(&mut s, "sketch.line3d", json!({"points": [[100, -200, 0], [100, 0, 0]]}));
    run(&mut s, "sketch.arc3d", json!({"start": [100, 0, 0], "through": [h, h, 0], "end": [0, 100, 0]}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 100, 0], [-200, 100, 0]]}));
    run(&mut s, "sketch.arc3d", json!({"start": [-200, 100, 0], "through": [-200.0 - h, 100, 100.0 - h], "end": [-300, 100, 100]}));
    run(&mut s, "sketch.line3d", json!({"points": [[-300, 100, 100], [-300, 100, 400]]}));
    run(&mut s, "sketch.finish", json!({}));
    let profile = json!({"kind": "bar", "width": 20, "height": 10});
    let lines = ["w1", "w2", "w3", "w4", "w5"];
    run(&mut s, "frame.member", json!({"sketch": "Chassis", "lines": lines, "continuous": true, "profile": profile, "body_name": "Hoop"}));
    // Two R100 quarter bends, in XY and then XZ, with 700 mm of straight stock: V = 20*10*(700 + 100*pi).
    let m = measured_frames(&mut s);
    let b = &m["Hoop"];
    assert!(rel(f(&b["volume_mm3"]), 200.0 * (700.0 + 100.0 * PI)) < 1e-6, "{b}");
    // The 10 mm height is carried to X at the vertical end; restarting world up would swap it with the width.
    assert!(near3(v3(&b["bbox"]["min"]), [-305.0, -200.0, -5.0]) && near3(v3(&b["bbox"]["max"]), [110.0, 110.0, 400.0]), "{b}");
}

#[test]
fn a_tube_wider_than_its_bend_radius_is_refused() {
    let mut s = Session::default();
    let ids = chassis_path(&mut s);
    let before = s.doc.to_json();
    // The tube radius 125 exceeds the centreline bend radius 100: the swept section would cross the bend axis.
    let profile = json!({"kind": "round_tube", "diameter": 250, "wall": 2});
    let p = json!({"sketch": "Chassis", "lines": ids, "continuous": true, "profile": profile, "body_name": "Hoop"});
    let err = s.execute("frame.member", &p).unwrap_err().to_string();
    assert!(err.contains("bend radius is too small"), "{err}");
    assert_eq!(s.doc.to_json(), before);
    assert!(bodies(&mut s).is_empty());
}

#[test]
fn a_nearly_straight_spline_is_not_accepted_as_straight_tube_stock() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Nearly straight"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    // The middle defining point lies 0.00001 mm off the endpoints' line: every display sample is
    // within 0.001 mm of a line, but the curve is not one.
    run(&mut s, "sketch.spline3d", json!({"points": [[0, 0, 0], [100, 1e-5, 0], [200, 0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.to_json();
    let p = json!({"sketch": "Nearly straight", "lines": ["w1"], "profile": {"kind": "round_tube", "diameter": 40, "wall": 2}});
    let err = s.execute("frame.member", &p).unwrap_err().to_string();
    assert!(err.contains("straight line or an exact circular arc"), "{err}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn continuous_stock_refuses_unsupported_corner_and_fitting_options_atomically() {
    let mut s = Session::default();
    box_frame(&mut s);
    let ids = chassis_path(&mut s);
    let before = s.doc.to_json();
    let before_bodies = bodies(&mut s);
    for extra in [
        json!({"corner": "auto"}),
        json!({"corner": "mitre"}),
        json!({"corner": "butt"}),
        json!({"corners": [{"members": [ids[0], ids[1]], "kind": "none"}]}),
        json!({"fit_ends": true}),
        json!({"coped": true}),
        json!({"flip": true}),
        json!({"gap": "0 mm"}),
        json!({"pairs": [upright()]}),
    ] {
        let mut params = json!({"sketch": "Chassis", "lines": ids, "continuous": true,
            "profile": {"kind": "round_tube", "diameter": 20, "wall": 2}});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let error = s.execute("frame.member", &params).unwrap_err().to_string();
        assert!(error.contains("not supported yet"), "{params}: {error}");
        assert_eq!(s.doc.to_json(), before, "{params}");
        assert_eq!(bodies(&mut s), before_bodies, "{params}");
    }
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Chassis", "lines": ids, "continuous": true,
        "profile": {"kind": "round_tube", "diameter": 20, "wall": 2}}),
    );
    assert_eq!(member_boxes(&mut s).len(), 1, "plain continuous None stock still builds");
}

#[test]
fn separate_curves_and_point_pairs_keep_none_member_identity_and_analytic_volumes() {
    let mut s = Session::default();
    box_frame(&mut s);
    let curves = chassis_path(&mut s);
    let reply = run(
        &mut s,
        "frame.member",
        json!({"sketch": "Chassis", "lines": [curves[1]], "pairs": [upright()],
        "profile": {"kind": "round_tube", "diameter": 20, "wall": 2}, "body_name": "Stock"}),
    );
    let feature = s.doc.feature(reply["feature"].as_u64().unwrap()).unwrap();
    let state = s.model.state();
    let (ids, later) = solidcraft_doc::frame::member_parts(&state, &feature.kind).unwrap();
    assert_eq!(ids, [curves[1].clone(), "pair1".to_string()]);
    assert_eq!(later, [None, None]);
    for (name, id) in [("Stock", &ids[0]), ("Stock (2)", &ids[1])] {
        assert_eq!(solidcraft_doc::frame::member_of_body(&s.doc, &state, feature, name).unwrap().as_ref(), Some(id));
    }
    let measured = measured_frames(&mut s);
    // A = pi*(10^2 - 8^2) = 36*pi; the R100 quarter arc is 50*pi long, the pair 400.
    assert!(rel(f(&measured["Stock"]["volume_mm3"]), 36.0 * PI * 50.0 * PI) < 1e-6);
    assert!(rel(f(&measured["Stock (2)"]["volume_mm3"]), 36.0 * PI * 400.0) < 1e-6);
}

#[test]
fn frame_member_refusals_keep_their_geometry_data_and_session_failure_code() {
    use solidcraft_feature_frames::frames_api::{PathFailure, PathRefusal};
    use solidcraft_feature_frames::frames_route::{orient_stock, stock_line};
    use solidcraft_kernel::runtime::{ErrorClass, FailureCode, take_failure_code};

    let expected_code = FailureCode { call: "frame_member", kind: FailureCode::OPS, operation: "FrameMember", class: ErrorClass::Unclassed };
    let origin = cad_values::Vec3::ZERO;
    let error = stock_line(origin, origin).unwrap_err();
    assert!(matches!(&error, PathFailure::Refused { why: PathRefusal::Line, .. }), "{error:?}");
    assert_eq!(error.to_string(), "the line has no length or has invalid coordinates");
    assert_eq!(take_failure_code(), Some(expected_code));

    let first = stock_line(origin, [10.0, 0.0, 0.0].into()).unwrap();
    let second = stock_line([20.0, 0.0, 0.0].into(), [30.0, 0.0, 0.0].into()).unwrap();
    assert_eq!(take_failure_code(), None, "a successful query clears the previous refusal");
    let mut path = [first, second];
    let before = path;
    let error = orient_stock(&mut path).unwrap_err();
    let PathFailure::Refused { why, .. } = &error else { panic!("geometry refusal was reclassified: {error:?}") };
    assert_eq!(*why, PathRefusal::Connection(1));
    assert_eq!(path, before, "a refused traversal leaves its input unchanged");
    assert_eq!(error.to_string(), "curve 1 is not connected end to end in path order; pick the curves in order along the path");
    assert_eq!(take_failure_code(), Some(expected_code), "the code contains no curve index or model data");

    stock_line(origin, [10.0, 0.0, 0.0].into()).unwrap();
    assert_eq!(take_failure_code(), None);
}

#[test]
fn removing_a_continuous_tube_uses_its_physical_member_identity_and_undo_restores_it() {
    let mut s = Session::default();
    let ids = chassis_path(&mut s);
    let feature = run(
        &mut s,
        "frame.member",
        json!({"sketch": "Chassis", "lines": ids, "continuous": true,
        "profile": {"kind": "round_tube", "diameter": 20, "wall": 2}, "body_name": "Hoop"}),
    )["feature"]
        .as_u64()
        .unwrap();
    let before = s.doc.to_json();
    remove(&mut s, json!([{"feature": feature, "line": "$path"}]));
    assert!(s.doc.feature(feature).is_none());
    assert!(bodies(&mut s).is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    let frame = s.doc.feature(feature).unwrap();
    let state = s.model.state();
    assert_eq!(solidcraft_doc::frame::member_of_body(&s.doc, &state, frame, "Hoop").unwrap().as_deref(), Some("$path"));
}

#[test]
fn continuous_members_refuse_placement_groups_without_losing_group_settings() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let (rails, posts) = rails_and_posts(&s);
    let params = grouped(&rails, &posts);
    let feature = run(&mut s, "frame.member", params.clone())["feature"].as_u64().unwrap();
    let before = s.doc.to_json();
    let mut unsupported = params;
    unsupported["continuous"] = json!(true);
    let error = s.execute("frame.member", &unsupported).unwrap_err().to_string();
    assert!(error.contains("continuous") && error.contains("groups"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    // Saved documents must be refused too, even without command parameter validation.
    let solidcraft_doc::FeatureKind::FrameMember { continuous, .. } = &mut s.doc_mut().feature_mut(feature).unwrap().kind else {
        panic!("not a member")
    };
    *continuous = true;
    s.refresh();
    let error = s.model.result(feature).unwrap().error.as_ref().unwrap().to_string();
    assert!(error.contains("continuous") && error.contains("groups"), "{error}");
}

/// Make perpendicular finite support faces with room for an 80 × 100 mm plate.
fn gusset_joint() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[-20,-20,0],"length":40,"width":40,"height":300,"name":"Post feature","body_name":"Post"}));
    run(&mut s, "solid.box", json!({"corner":[20,-20,0],"length":300,"width":40,"height":40,"name":"Rail feature","body_name":"Rail"}));
    s
}
/// Find a known definition face by its plane and outward normal for an exact command pick.
fn gusset_pick(s: &Session, body: &str, point: [f64; 3], normal: [f64; 3]) -> Value {
    let st = s.model.state();
    let b = st.body(body).unwrap();
    let at = cad_values::Vec3::new(point[0], point[1], point[2]);
    let n = cad_values::Vec3::new(normal[0], normal[1], normal[2]);
    let i = (0..b.body.face_count())
        .find(|i| b.body.planar_face(*i).is_some_and(|pl| pl.normal().dot(n) > 0.999 && (pl.origin - at).dot(n).abs() < 1e-6))
        .unwrap();
    json!({"body":body,"index":i,"face":point})
}
/// Pick the post side first and rail top second so the joint direction is predictable.
fn gusset_args(s: &Session) -> Value {
    json!({"supports":[gusset_pick(s,"Post",[20.,0.,100.],[1.,0.,0.]),gusset_pick(s,"Rail",[100.,0.,40.],[0.,0.,1.])],"leg1":80,"leg2":100,"thickness":6,"body_name":"Gusset"})
}
fn gusset_volume(s: &Session) -> f64 {
    s.model.state().body("Gusset").unwrap().mesh().measure().volume
}

#[test]
/// Compare each outline with the area of a triangle less its clipped tips and weld relief.
fn gusset_triangle_and_clipped_relief_have_analytic_volumes() {
    for (r, c) in [(0., 0.), (10., 0.), (0., 10.), (10., 10.)] {
        let mut s = gusset_joint();
        let mut p = gusset_args(&s);
        p["relief"] = json!(r);
        p["clip"] = json!(c);
        run(&mut s, "frame.gusset", p);
        let expected = (80. * 100. / 2. - r * r / 2. - c * c / 2. * 180. / 16400f64.sqrt()) * 6.;
        assert!(rel(gusset_volume(&s), expected) < 1e-7, "{r} {c}: {} vs {expected}", gusset_volume(&s));
        assert_eq!(s.model.state().bodies.len(), 3);
    }
}
#[test]
/// Name an unnamed plate `Gusset`, then `Gusset (2)`, so a cut list of a frame's gussets reads.
fn gusset_without_a_body_name_is_named_gusset() {
    let mut s = gusset_joint();
    for expected in ["Gusset", "Gusset (2)"] {
        let mut p = gusset_args(&s);
        p.as_object_mut().unwrap().remove("body_name");
        let r = run(&mut s, "frame.gusset", p);
        assert_eq!(r["created_bodies"], json!([expected]), "{r}");
    }
}
#[test]
/// Check all three placements along the ordered cross product, with a nonzero joint offset.
fn gusset_thickness_placement_and_offset_have_predictable_bounds() {
    for (placement, lo, hi) in [("center", -8., -2.), ("positive", -11., -5.), ("negative", -5., 1.)] {
        let mut s = gusset_joint();
        let mut p = gusset_args(&s);
        p["placement"] = json!(placement);
        p["offset"] = json!(5);
        run(&mut s, "frame.gusset", p);
        let b = bodies(&mut s).into_iter().find(|b| b.0 == "Gusset").unwrap();
        assert!(near3(b.2, [20., lo, 40.]), "{placement}: {b:?}");
        assert!(near3(b.3, [120., hi, 120.]), "{placement}: {b:?}");
    }
}
#[test]
/// Keep exact face identity through a support edit, rename, undo and save/reopen.
fn gusset_follows_support_edits_and_rename_then_undo_reopen() {
    let mut s = gusset_joint();
    let p = gusset_args(&s);
    run(&mut s, "frame.gusset", p);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().body("Gusset").is_none());
    run(&mut s, "edit.redo", json!({}));
    assert!((gusset_volume(&s) - 24000.).abs() < 1e-5);
    run(&mut s, "body.rename", json!({"body":"Post","name":"Column"}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Post feature","command":"solid.box","params":{"corner":[-20,-20,0],"length":60,"width":40,"height":300,"body_name":"Column"}}),
    );
    let b = bodies(&mut s).into_iter().find(|b| b.0 == "Gusset").unwrap();
    assert!(near3(b.2, [40., -3., 40.]));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(rel(gusset_volume(&reopened), 24000.) < 1e-7);
}
#[test]
/// A rejected support or dimension leaves no feature or changed member names behind.
fn gusset_refuses_bad_geometry_atomically() {
    let mut s = gusset_joint();
    let good = gusset_args(&s);
    for (key, value) in [
        ("leg1", json!(-1)),
        ("leg2", json!(400)),
        ("thickness", json!(41)),
        ("offset", json!(100)),
        ("relief", json!(80)),
        ("clip", json!(80)),
        ("placement", json!("elsewhere")),
        ("leg1", json!("1e99 mm")),
        ("unsupported", json!(true)),
    ] {
        let mut p = good.clone();
        p[key] = value;
        let before = s.doc.to_json();
        assert!(s.execute("frame.gusset", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), before, "{key}");
    }
    let mut p = good;
    p["supports"] = json!([p["supports"][0], p["supports"][0]]);
    assert!(s.execute("frame.gusset", &p).is_err());
}
#[test]
/// #36486: the refusal names each size that is too large and the largest that fits, and those build.
fn gusset_that_does_not_fit_says_the_largest_sizes_that_do() {
    let mut s = gusset_joint();
    run(&mut s, "solid.hole", json!({"position":[200,0,40],"direction":[0,0,-1],"diameter":10,"depth":40,"body":"Rail"}));
    let good = gusset_args(&s);
    // The post is 260 mm high above the rail, the hole starts 175 mm along it, and both are 40 mm wide.
    for (set, says) in [
        (json!({"leg1": 300}), "First Leg 260 mm"),
        (json!({"leg2": 250}), "Second Leg 175 mm"),
        (json!({"thickness": 41}), "Thickness 40 mm"),
        (json!({"thickness": 41, "offset": 5}), "Thickness 30 mm"),
        (json!({"leg1": 1000, "leg2": 1000, "relief": 10}), "First Leg 260 mm, Second Leg 175 mm"),
        (json!({"leg1": 300, "thickness": 50}), "First Leg 260 mm, Thickness 40 mm"),
        // The clipping would use up the outline of the shortest legs, but not of these.
        (json!({"leg1": 400, "leg2": 150, "clip": 100}), "First Leg 360 mm"),
    ] {
        let mut p = good.clone();
        for (key, value) in set.as_object().unwrap() {
            p[key] = value.clone();
        }
        let before = s.doc.to_json();
        let error = s.execute("frame.gusset", &p).unwrap_err().to_string();
        assert!(error.contains(&format!("the largest that fits here: {says}")), "{set}: {error}");
        assert_eq!(s.doc.to_json(), before);
        for (name, key) in [("First Leg", "leg1"), ("Second Leg", "leg2"), ("Thickness", "thickness")] {
            if let Some((_, rest)) = says.split_once(&format!("{name} ")) {
                p[key] = json!(rest.split_once(" mm").unwrap().0.parse::<f64>().unwrap());
            }
        }
        run(&mut s, "frame.gusset", p);
        run(&mut s, "edit.undo", json!({}));
    }
    // Past the end of the faces no size helps, so none is named.
    let mut p = good;
    p["offset"] = json!(100);
    let error = s.execute("frame.gusset", &p).unwrap_err().to_string();
    assert!(error.contains("change the joint offset") && !error.contains("the largest"), "{error}");
}

#[test]
/// Contact must cover the whole strip: a cut between valid endpoints still breaks support.
fn gusset_contact_detects_a_hole_between_its_endpoints() {
    let mut s = gusset_joint();
    run(&mut s, "solid.hole", json!({"position":[70,0,40],"direction":[0,0,-1],"diameter":10,"depth":40,"body":"Rail"}));
    let p = gusset_args(&s);
    let before = s.doc.to_json();
    let e = s.execute("frame.gusset", &p).unwrap_err().to_string();
    assert!(e.contains("contact"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
/// Follow a resized tube while refusing a support whose path-line identity was replaced.
fn gusset_tracks_frame_member_profile_edits() {
    let mut s = Session::default();
    for (name, points) in [("Post", json!([[0, 0, 0], [0, 0, 300]])), ("Rail", json!([[20, 0, 20], [320, 0, 20]]))] {
        run(&mut s, "sketch.create", json!({"plane":"XY","name":format!("{name} path")}));
        run(&mut s, "sketch.options", json!({"sketch_3d":true}));
        run(&mut s, "sketch.line3d", json!({"points":points}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "frame.member",
            json!({"sketch":format!("{name} path"),"name":format!("{name} member"),"body_name":name,"profile":{"kind":"rect_tube","width":40,"height":40,"wall":3,"outer_radius":0}}),
        );
    }
    let p = gusset_args(&s);
    run(&mut s, "frame.gusset", p);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Post member","command":"frame.member","params":{"sketch":"Post path","body_name":"Post","profile":{"kind":"rect_tube","width":60,"height":40,"wall":3,"outer_radius":0}}}),
    );
    let b = bodies(&mut s).into_iter().find(|b| b.0 == "Gusset").unwrap();
    assert!(near3(b.2, [30., -3., 40.]), "{b:?}");
    assert!(rel(gusset_volume(&s), 24000.) < 1e-7);
    // A saved support identity must not be silently replaced by another sketch line.
    let mut broken = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let gusset = broken.features.iter_mut().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameGusset { .. })).unwrap();
    if let solidcraft_doc::FeatureKind::FrameGusset { supports, .. } = &mut gusset.kind {
        supports[0].member.as_mut().unwrap().line = "a different line".into();
    }
    let broken = Session::new(broken);
    assert!(broken.model.state().body("Gusset").is_none(), "a lost line must not be adopted by proximity");
}
#[test]
/// The triangular area scales by the sine of the angle between the two support legs.
fn gusset_nonorthogonal_faces_use_the_actual_included_angle() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[-40,-20,-100],"length":40,"width":40,"height":400,"body_name":"Post"}));
    run(&mut s, "solid.box", json!({"corner":[-20,-20,-40],"length":320,"width":40,"height":40,"body_name":"Rail"}));
    run(&mut s, "solid.move", json!({"bodies":["Rail"],"axis":[0,1,0],"angle":"30 deg"}));
    let c = 30f64.to_radians().det_cos();
    let p = json!({"supports":[gusset_pick(&s,"Post",[0.,0.,100.],[1.,0.,0.]),gusset_pick(&s,"Rail",[100.*c,0.,-50.],[0.5,0.,c])],"leg1":80,"leg2":100,"thickness":6,"body_name":"Gusset"});
    run(&mut s, "frame.gusset", p);
    assert!(rel(gusset_volume(&s), 24000. * c) < 1e-7);
}
#[test]
/// Internal anchors move rigidly and remap to the copied part, whose thickness can vary independently.
fn gusset_component_motion_and_independent_copy_keep_attachments() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part","grounded":false}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner":[-20,-20,0],"length":40,"width":40,"height":300,"body_name":"Post"}));
    run(&mut s, "solid.box", json!({"corner":[20,-20,0],"length":300,"width":40,"height":40,"body_name":"Rail"}));
    let p = gusset_args(&s);
    let fid = run(&mut s, "frame.gusset", p)["feature"].as_u64().unwrap();
    let occurrence = s.doc.occurrence_of(part).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[50,20,0],"axis":[0,0,1],"angle":"90 deg","capture":true}));
    let world = s.world_state().unwrap();
    let b = world.bodies.iter().find(|b| b.feature == fid).unwrap().mesh().bounds();
    assert!(near3([b.min.x, b.min.y, b.min.z], [47., 40., 40.]), "{b:?}");
    let copied = run(&mut s, "component.paste_new", json!({"component":part,"translate":[500,0,0]}))["component"].as_u64().unwrap();
    let f = s.doc.features.iter().find(|f| f.component == copied && matches!(f.kind, solidcraft_doc::FeatureKind::FrameGusset { .. })).unwrap();
    let parameter = f.param_names[2].clone();
    run(&mut s, "parameters.change", json!({"name":parameter,"expression":"8 mm"}));
    let original = run(&mut s, "component.properties", json!({"component":part}))["total"]["volume_mm3"].as_f64().unwrap();
    let copy = run(&mut s, "component.properties", json!({"component":copied}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((original - 984000.).abs() < 1e-4, "{original}");
    assert!((copy - 992000.).abs() < 1e-4, "{copy}");
}

/// Recorded feature names from timeline.inspect replay with the same support identities.
#[test]
fn gusset_recorded_type_name_replays() {
    let mut source = gusset_joint();
    let p = gusset_args(&source);
    let id = run(&mut source, "frame.gusset", p)["feature"].as_u64().unwrap();
    let inspected = run(&mut source, "timeline.inspect", json!({"feature": id}));
    assert_eq!(inspected["type_name"], "GussetFeature");
    let mut script = run(&mut source, "timeline.export_script", json!({}))["script"].clone();
    let recorded = script["commands"].as_array_mut().unwrap().iter_mut().find(|step| step["params"]["feature"]["id"] == id).unwrap();
    recorded["params"]["feature"]["type"] = inspected["type_name"].clone();

    let mut replay = Session::default();
    replay.run_script(&script).unwrap();
    assert_eq!(replay.doc.feature(id).unwrap().kind, source.doc.feature(id).unwrap().kind);
    assert!(replay.model.result(id).unwrap().error.is_none());
    assert!(rel(gusset_volume(&replay), 24000.) < 1e-7);
}

/// A root gusset follows both independent live occurrences, and cannot survive a lost joint.
#[test]
fn gusset_rebuilds_when_either_live_support_moves() {
    let mut s = Session::default();
    let post = run(&mut s, "component.create", json!({"name":"Upright","grounded":false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner":[-20,-20,0],"length":40,"width":40,"height":300,"body_name":"Post"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let rail = run(&mut s, "component.create", json!({"name":"Cross member","grounded":false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner":[20,-20,0],"length":300,"width":40,"height":40,"body_name":"Rail"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let p = gusset_args(&s);
    let fid = run(&mut s, "frame.gusset", p)["feature"].as_u64().unwrap();
    let origin = |s: &Session| {
        let min = s.model.state().body("Gusset").unwrap().mesh().bounds().min;
        [min.x, min.y, min.z]
    };
    assert!(near3(origin(&s), [20., -3., 40.]));
    run(&mut s, "occurrence.move", json!({"occurrence":rail,"translate":[0,0,5],"capture":true}));
    assert!(near3(origin(&s), [20., -3., 45.]));
    run(&mut s, "occurrence.move", json!({"occurrence":post,"translate":[10,0,0],"capture":true}));
    assert!(near3(origin(&s), [30., -3., 45.]));
    run(&mut s, "occurrence.move", json!({"occurrence":rail,"translate":[0,100,0],"capture":true}));
    assert!(s.model.result(fid).unwrap().error.as_deref().is_some_and(|e| e.contains("no common joint span")));
    assert!(s.model.state().body("Gusset").is_none());
    run(&mut s, "edit.undo", json!({}));
    assert!(near3(origin(&s), [30., -3., 45.]));
}

/// A part's captured gusset stays rigid; copying it must disclose its external rail support.
#[test]
fn gusset_external_support_is_reported_and_refused_across_designs() {
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"corner":[20,-20,0],"length":300,"width":40,"height":40,"body_name":"Rail"}));
    let part = run(&mut source, "component.create", json!({"name":"Upright","grounded":false}));
    let occurrence = part["occurrence"].as_u64().unwrap();
    run(&mut source, "solid.box", json!({"corner":[-20,-20,0],"length":40,"width":40,"height":300,"body_name":"Post"}));
    let p = gusset_args(&source);
    run(&mut source, "frame.gusset", p);
    run(&mut source, "occurrence.move", json!({"occurrence":occurrence,"translate":[0,100,0],"capture":true}));
    assert!(rel(gusset_volume(&source), 24000.) < 1e-7);

    let mut target = Session {
        foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occurrence]]).unwrap())),
        ..Session::default()
    };
    let before = target.doc.to_json();
    let error = target.execute("component.paste_from_design", &json!({})).unwrap_err().to_string();
    assert!(error.contains("exact face attachment to Rail"), "{error}");
    assert_eq!(target.doc.to_json(), before);

    let copied = run(&mut source, "component.paste_new", json!({"component":part["component"]}));
    assert!(
        copied["notices"].as_array().unwrap().iter().any(|n| n.as_str().is_some_and(|n| n.contains("external exact face attachment to Rail"))),
        "{copied}"
    );
}

/// An attachment reads the copied member's line without converting its positional names.
#[test]
fn gusset_preserves_copied_member_names_and_refuses_a_reused_name() {
    use solidcraft_doc::{FeatureKind, Model};
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Joint"}))["component"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane":"XZ","name":"Posts"}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[0,-300]]}));
    run(&mut s, "sketch.line", json!({"points":[[-80,0],[-80,-300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "frame.member",
        json!({"sketch":"Posts","body_name":"Post","profile":{"kind":"rect_tube","width":40,"height":40,"wall":3,"outer_radius":0}}),
    );
    run(&mut s, "solid.box", json!({"corner":[20,-20,0],"length":300,"width":40,"height":40,"body_name":"Rail"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let copy = run(&mut s, "component.paste_new", json!({"component":part}))["component"].as_u64().unwrap();
    let member = s.doc.features.iter().find(|f| f.component == copy && matches!(f.kind, FeatureKind::FrameMember { .. })).unwrap().clone();
    let FeatureKind::FrameMember { path_sketch, .. } = &member.kind else { panic!("not a member") };
    let sketch = s.doc.feature(path_sketch.as_ref().unwrap().0).unwrap().name.clone();
    let first_line = line_at_x(&s, &sketch, 0.);
    let [first, second] = member.body_names.as_slice() else { panic!("copy must have two positional names") };
    let rail = s.model.state().bodies.iter().find(|b| b.component == copy && b.feature != member.id).unwrap().name.clone();

    // Opening an already evaluated design must retain the same support provenance.
    let saved = s.model.saved(&s.doc).unwrap();
    s.model = Model::adopt(&s.doc, &saved).unwrap();
    run(&mut s, "component.activate", json!({"component":copy}));
    let p = json!({"supports":[gusset_pick(&s,first,[20.,0.,100.],[1.,0.,0.]),gusset_pick(&s,&rail,[100.,0.,40.],[0.,0.,1.])],"leg1":80,"leg2":100,"thickness":6,"body_name":"Gusset"});
    let gusset = run(&mut s, "frame.gusset", p)["feature"].as_u64().unwrap();
    assert_eq!(s.doc.feature(member.id), Some(&member), "attaching a gusset must not edit its support feature");
    assert!(rel(gusset_volume(&s), 24000.) < 1e-7);

    delete_line(&mut s, &sketch, &first_line);
    let state = s.model.state();
    assert!(state.body(second).is_none(), "the copy still assigns names by position");
    let surviving = state.body(first).unwrap().mesh().bounds();
    assert!(near3([surviving.min.x, surviving.min.y, surviving.min.z], [-100., -20., 0.]), "{surviving:?}");
    assert!(state.body("Gusset").is_none());
    assert!(s.model.result(gusset).unwrap().error.as_deref().is_some_and(|e| e.contains("member identity changed")));
}

fn round_stock(s: &mut Session, name: &str, a: [f64; 3], b: [f64; 3], diameter: Value) -> Value {
    run(s, "sketch.create", json!({"plane": "XY", "name": format!("{name} path")}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    run(s, "sketch.line3d", json!({"points": [a, b]}));
    run(s, "sketch.finish", json!({}));
    run(
        s,
        "frame.member",
        json!({"sketch": format!("{name} path"), "profile": {"kind": "round_tube", "diameter": diameter, "wall": 2}, "body_name": name}),
    )
}

fn coped_joint(mate_diameter: f64, mate_direction: [f64; 3]) -> Session {
    let mut s = Session::default();
    round_stock(&mut s, "Tube", [0., 0., 0.], [200., 0., 0.], json!(40));
    let a = mate_direction.map(|x| -150.0 * x);
    let b = mate_direction.map(|x| 150.0 * x);
    round_stock(&mut s, "Mate", a, b, json!(mate_diameter));
    run(&mut s, "frame.cope", json!({"member":"Tube", "tools":["Mate"], "end":"start", "name":"Joint"}));
    s
}

fn cope_export(s: &mut Session, seam: Value) -> Value {
    run(s, "frame.export_cope_dxf", json!({"member":"Tube", "end":"start", "seam": seam, "tolerance":0.05}))
}

#[test]
fn cope_export_keeps_design_unchanged_and_labels_units_and_layers() {
    let mut s = coped_joint(40., [0., 1., 0.]);
    let before = s.doc.to_json();
    let out = cope_export(&mut s, json!(0));
    assert_eq!(s.doc.to_json(), before, "export must not alter the design");
    assert_eq!(out["units"], "mm");
    assert_eq!(out["scale"], 1.0);
    let dxf = out["dxf"].as_str().unwrap();
    for marker in ["$INSUNITS", "CUT_PROFILE", "SCALE_CHECK", "100 mm", "keep +Y", "Tube", "start end"] {
        assert!(dxf.contains(marker), "missing {marker}");
    }
    let geometry = solidcraft_io::read_dxf(dxf).unwrap();
    assert!(!geometry.is_empty());
}

#[test]
fn cope_seam_expressions_and_document_units_keep_the_same_export() {
    let c = 0.5_f64;
    let h = (1.0 - c * c).sqrt();
    let mut s = coped_joint(60., [c, h, 0.]);
    let metric = cope_export(&mut s, json!(0));
    std::sync::Arc::make_mut(&mut s.doc).units = "in".into();
    let inch = cope_export(&mut s, json!(0));
    assert_eq!(inch["profile"], metric["profile"]);
    assert_eq!(inch["units"], "mm");
    let numeric = cope_export(&mut s, json!(0.5));
    let expression = cope_export(&mut s, json!("0.5 rad"));
    assert_eq!(numeric["profile"], expression["profile"]);
}

#[test]
fn cope_retains_rename_edit_undo_and_design_cache_reopen() {
    let mut s = Session::default();
    round_stock(&mut s, "Tube", [0., 0., 0.], [200., 0., 0.], json!(40));
    round_stock(&mut s, "Mate", [0., -150., 0.], [0., 150., 0.], json!(60));
    round_stock(&mut s, "Wide post", [0., -150., 0.], [0., 150., 0.], json!(80));
    run(&mut s, "frame.cope", json!({"member":"Tube", "tools":["Mate"], "end":"start", "name":"Joint"}));
    let original = cope_export(&mut s, json!(0));
    run(&mut s, "body.rename", json!({"body":"Mate", "name":"Post"}));
    run(&mut s, "body.rename", json!({"body":"Tube", "name":"Main rail"}));
    let out = run(&mut s, "frame.export_cope_dxf", json!({"member":"Main rail", "end":"start", "tolerance":0.05}));
    assert_eq!(out["profile"], original["profile"]);
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let saved = s.model.saved(&s.doc).unwrap();
    let model = solidcraft_doc::Model::adopt(&doc, &saved).unwrap();
    let mut opened = Session::new(doc);
    opened.model = model;
    let out2 = run(&mut opened, "frame.export_cope_dxf", json!({"member":"Main rail", "end":"start", "tolerance":0.05}));
    assert_eq!(out2, out);
    let mut without_cache = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let reopened = run(&mut without_cache, "frame.export_cope_dxf", json!({"member":"Main rail", "end":"start", "tolerance":0.05}));
    assert_eq!(reopened["profile"], out["profile"]);
    let mut old_cache = s.model.saved(&s.doc).unwrap();
    old_cache.records.as_object_mut().unwrap().remove("round_member_records");
    assert!(solidcraft_doc::Model::adopt(&s.doc, &old_cache).is_err());
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Joint", "command":"frame.cope", "params":{"member":"Main rail", "tools":["Wide post"], "end":"start"}}),
    );
    let changed = run(&mut s, "frame.export_cope_dxf", json!({"member":"Main rail", "end":"start", "tolerance":0.05}));
    assert_ne!(changed["profile"], out["profile"]);
    run(&mut s, "edit.undo", json!({}));
    let undone = run(&mut s, "frame.export_cope_dxf", json!({"member":"Main rail", "end":"start", "tolerance":0.05}));
    assert_eq!(undone["profile"], out["profile"]);
    run(&mut s, "edit.redo", json!({}));
    let redone = run(&mut s, "frame.export_cope_dxf", json!({"member":"Main rail", "end":"start", "tolerance":0.05}));
    assert_eq!(redone["profile"], changed["profile"]);
}

#[test]
fn cope_cache_keeps_round_records_and_disabled_healing_through_thinning() {
    let _preference = solidcraft_doc::kernel::heal_preference_for_tests(false);
    let mut s = coped_joint(60., [0., 1., 0.]);
    let expected = cope_export(&mut s, json!(0));
    let saved = s.model.saved(&s.doc).unwrap();
    let pieces: Vec<_> = saved.bodies.iter().enumerate().map(|(i, _)| vec![(i, 1)]).collect();
    let (thinned, _, _) = saved.thinned(&pieces, 0).unwrap();
    assert_eq!(thinned.records["states"].as_array().unwrap().len(), 1);
    // Both independent cache contracts survive saving and selecting fewer states.
    for cache in [&saved, &thinned] {
        assert_eq!(cache.records["round_member_records"], json!(1));
        assert_eq!(cache.records["tolerance_heal"], json!(false));
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let model = solidcraft_doc::Model::adopt(&doc, cache).unwrap();
        assert!(!model.heals());
        let mut opened = Session::new(doc);
        opened.model = model;
        let actual = cope_export(&mut opened, json!(0));
        assert_eq!(actual, expected);
    }
}

#[test]
fn cope_refuses_unsupported_or_modified_stock_without_writing() {
    let mut s = coped_joint(60., [0., 1., 0.]);
    let before = s.doc.to_json();
    for p in [
        json!({}),
        json!({"member":"Tube","end":"nearest"}),
        json!({"member":"Tube","end":"end"}),
        json!({"member":"Tube","end":"start","tolerance":0}),
        json!({"member":"Tube","end":"start","seam":1e300}),
        json!({"member":"Tube","end":"start","tolerance":0.001}),
        json!({"member":"Tube","end":"start","path":false}),
    ] {
        assert!(s.execute("frame.export_cope_dxf", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), before);
    }
    for p in [
        json!({"member":"Tube","tools":[],"end":"end"}),
        json!({"member":"Tube","tools":["Tube"],"end":"end"}),
        json!({"member":"Tube","tools":["Mate","Mate"],"end":"end"}),
        json!({"member":"Tube","tools":["Mate"],"end":"start"}),
    ] {
        assert!(s.execute("frame.cope", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), before);
    }
    // A symmetric rotation keeps a tube's bounds and face counts; it still invalidates its certificate.
    run(&mut s, "solid.move", json!({"bodies":["Tube"],"axis":[1,0,0],"angle":"180 deg"}));
    assert!(s.execute("frame.export_cope_dxf", &json!({"member":"Tube","end":"start"})).is_err());
    run(&mut s, "edit.undo", json!({}));
    assert!(s.execute("frame.export_cope_dxf", &json!({"member":"Tube","end":"start"})).is_ok());
}

#[test]
fn cope_follows_stock_parameters_and_checks_real_container_roundtrip() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"OD","expression":"40 mm"}));
    run(&mut s, "parameters.add", json!({"name":"mate_OD","expression":"60 mm"}));
    round_stock(&mut s, "Tube", [0., 0., 0.], [200., 0., 0.], json!("OD"));
    round_stock(&mut s, "Mate", [0., -200., 0.], [0., 200., 0.], json!("mate_OD"));
    run(&mut s, "frame.cope", json!({"member":"Tube","tools":["Mate"],"end":"start"}));
    run(&mut s, "parameters.change", json!({"name":"OD","expression":"50 mm"}));
    run(&mut s, "parameters.change", json!({"name":"mate_OD","expression":"80 mm"}));
    let out = cope_export(&mut s, json!(0.5));
    // A path edit changes the joint angle while preserving the physical member and end.
    let path = s.doc.find_feature("Tube path").unwrap().id;
    let wire = s.doc.sketch(path).unwrap().wires[0].id.clone();
    run(&mut s, "sketch.edit", json!({"sketch":"Tube path"}));
    run(&mut s, "sketch.move3d", json!({"wire":wire,"index":1,"to":[200,80,0]}));
    run(&mut s, "sketch.finish", json!({}));
    let edited = cope_export(&mut s, json!(0.5));
    assert_ne!(edited["profile"], out["profile"]);
    let saved = s.model.saved(&s.doc).unwrap();
    let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::default(), None, Some(&saved)).unwrap();
    let mut reader = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(bytes)).unwrap();
    let saved = reader.geometry().unwrap();
    let doc = reader.read_document().unwrap();
    let model = solidcraft_doc::Model::adopt(&doc, &saved).unwrap();
    let mut opened = Session::new(doc);
    opened.model = model;
    let back = cope_export(&mut opened, json!(0.5));
    assert_eq!(back["profile"], edited["profile"]);
}

#[test]
fn cope_dxf_scoped_output_is_atomic_and_errors_leave_old_file() {
    use solidcraft_io::vfs::{PathScope, scoped};
    let mut s = coped_joint(60., [0., 1., 0.]);
    // Removed when the test ends, a failure included, and never shared with another run.
    let dir = tempfile::tempdir().unwrap();
    let folder = std::fs::canonicalize(dir.path()).unwrap();
    let path = folder.join("template.dxf");
    let text = path.to_string_lossy().to_string();
    std::fs::write(&path, "previous drawing").unwrap();
    scoped(Some(PathScope::new([])), || {
        assert!(s.execute("frame.export_cope_dxf", &json!({"member":"Tube","end":"start","path":text})).is_err());
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "previous drawing");
    scoped(Some(PathScope::new([folder.clone()])), || {
        assert!(s.execute("frame.export_cope_dxf", &json!({"member":"Tube","end":"start","tolerance":0.001,"path":text})).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "previous drawing");
        let result = run(&mut s, "frame.export_cope_dxf", json!({"member":"Tube","end":"start","path":text,"tolerance":0.05}));
        assert!(result.get("dxf").is_none());
        assert_eq!(result["path"], text);
    });
    assert!(std::fs::read_to_string(&path).unwrap().contains("CUT_PROFILE"));
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1, "no temporary file remains");
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn combine(terms: &[(f64, [f64; 3])]) -> [f64; 3] {
    terms.iter().fold([0.0; 3], |acc, (k, v)| [acc[0] + k * v[0], acc[1] + k * v[1], acc[2] + k * v[2]])
}

/// Where the outside cylinders of `mates` (unit axis and radius, each axis through the coped
/// end's datum) leave the stock at `radial`, a point square to the stock's inward `axis`: the
/// larger root of |q|^2 - (q.m)^2 = R^2 for q = radial + t*axis. With c = axis.m, w = radial.m
/// and a = 1 - c^2 that is t = (c*w + sqrt(w^2 + a*(R^2 - |radial|^2)))/a. The stock beyond the
/// largest root survives.
fn cope_station(axis: [f64; 3], radial: [f64; 3], mates: &[([f64; 3], f64)]) -> f64 {
    mates
        .iter()
        .map(|&(m, r)| {
            let (c, w) = (dot(axis, m), dot(radial, m));
            let a = 1.0 - c * c;
            (c * w + (w * w + a * (r * r - dot(radial, radial))).sqrt()) / a
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

/// Each entity of a DXF's ENTITIES section: its type, its layer and the points of its 10/20
/// and 11/21 group codes, in order.
/// Each entity of a DXF's ENTITIES section: its type, layer, points and first group-70 flags.
fn dxf_entities(text: &str) -> Vec<(String, String, Vec<[f64; 2]>, Option<i32>)> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let pairs: Vec<(i32, &str)> = lines.chunks(2).filter_map(|c| Some((c.first()?.parse().ok()?, *c.get(1)?))).collect();
    let start = pairs.iter().position(|&(c, v)| c == 2 && v == "ENTITIES").unwrap();
    let mut out: Vec<(String, String, Vec<[f64; 2]>, Option<i32>)> = Vec::new();
    let mut x = None;
    for &(code, value) in &pairs[start + 1..] {
        match code {
            0 if value == "ENDSEC" => break,
            0 => out.push((value.to_string(), String::new(), Vec::new(), None)),
            8 => out.last_mut().unwrap().1 = value.to_string(),
            70 => {
                let flags = &mut out.last_mut().unwrap().3;
                flags.get_or_insert(value.parse().unwrap());
            }
            10 | 11 => x = Some(value.parse::<f64>().unwrap()),
            20 | 21 => out.last_mut().unwrap().2.push([x.take().unwrap(), value.parse().unwrap()]),
            _ => {}
        }
    }
    out
}

fn polyline_length(points: &[[f64; 2]]) -> f64 {
    points.windows(2).map(|w| (w[1][0] - w[0][0]).det_hypot(w[1][1] - w[0][1])).sum()
}

/// A cope template, exported without a path, against its closed form: the datum, the segment
/// count of the sampling bound, every profile point, the DXF's layers, and the material either
/// side of the cut at mid-wall, classified on the exact body `member`. `stock` is the outside
/// radius, the wall and the export tolerance.
fn check_cope(s: &Session, member: &str, out: &Value, stock: (f64, f64, f64), mates: &[([f64; 3], f64)], datum: ([f64; 3], [f64; 3])) {
    use std::f64::consts::TAU;
    let (r, wall, tolerance) = stock;
    let (origin, axis) = (v3(&out["origin"]), v3(&out["axis"]));
    assert!(near3(origin, datum.0) && near3(axis, datum.1), "datum: {out}");
    assert_eq!((out["units"].as_str(), f(&out["scale"])), (Some("mm"), 1.0));
    assert!((f(&out["outer_diameter"]) - 2.0 * r).abs() < 1e-12 && (f(&out["circumference"]) - TAU * r).abs() < 1e-9);
    // The radial frame: seam_direction = x*cos(seam) + y*sin(seam), with y = axis x x.
    let (seam, d) = (f(&out["seam"]), v3(&out["seam_direction"]));
    let x = combine(&[(seam.det_cos(), d), (-seam.det_sin(), cross(axis, d))]);
    let y = cross(axis, x);
    let radial = |rho: f64, theta: f64| combine(&[(rho * theta.det_cos(), x), (rho * theta.det_sin(), y)]);
    // |dt/dtheta| <= r*(1 + |cos|)/sin for each mate, so n = ceil(2*pi*max(that)/tolerance) keeps
    // the axial error within half the tolerance (the radial sag bound does not bind here).
    let lipschitz = mates.iter().map(|&(m, _)| r * (1.0 + dot(axis, m).abs()) / (1.0 - dot(axis, m).det_powi(2)).sqrt()).fold(0.0, f64::max);
    let n = (TAU * lipschitz / tolerance).ceil() as usize;
    assert_eq!(out["segments"].as_u64(), Some(n as u64));
    let profile: Vec<[f64; 2]> = out["profile"].as_array().unwrap().iter().map(|p| [f(&p[0]), f(&p[1])]).collect();
    assert_eq!(profile.len(), n + 1);
    for (i, p) in profile.iter().enumerate() {
        let theta = seam + TAU * (i % n) as f64 / n as f64;
        let want = [r * TAU * i as f64 / n as f64, cope_station(axis, radial(r, theta), mates)];
        assert!((p[0] - want[0]).abs() < 1e-8 && (p[1] - want[1]).abs() < 1e-8, "profile {i}: {p:?}, want {want:?}");
    }
    // The DXF: one profile polyline, the datum line, two seam lines, the 100 mm scale check with
    // its two 4 mm ticks, and five notes.
    let entities = dxf_entities(out["dxf"].as_str().unwrap());
    let on = |layer: &str| entities.iter().filter(|e| e.1 == layer).collect::<Vec<_>>();
    let kinds = |layer: &str| on(layer).iter().map(|e| e.0.clone()).collect::<Vec<_>>();
    let length = |layer: &str| on(layer).iter().map(|e| polyline_length(&e.2)).sum::<f64>();
    assert_eq!(kinds("CUT_PROFILE"), ["LWPOLYLINE"]);
    assert_eq!(kinds("DATUM"), ["LINE"]);
    assert_eq!(kinds("SEAM"), ["LINE", "LINE"]);
    assert_eq!(kinds("SCALE_CHECK"), ["LINE", "LINE", "LINE"]);
    assert_eq!(kinds("NOTES"), ["TEXT"; 5]);
    assert!((length("DATUM") - TAU * r).abs() < 1e-6 && (length("SCALE_CHECK") - 108.0).abs() < 1e-6);
    // The two seam copies end the profile: it is open (LWPOLYLINE flag bit 1 clear), so no reader
    // joins them across the sheet.
    let flags = on("CUT_PROFILE")[0].3.unwrap();
    assert_eq!(flags & 1, 0, "CUT_PROFILE is closed: flags {flags}");
    let drawn = &on("CUT_PROFILE")[0].2;
    assert_eq!(drawn.len(), profile.len());
    assert!(drawn.iter().zip(&profile).all(|(a, b)| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6));
    // The cut profile's length is the integral of sqrt(r^2 + (dt/dtheta)^2) over one turn, taken
    // here on a much finer sampling; a false closing segment would add 2*pi*r. The chords cut the
    // corners of an equal-radius cusp, so the drawn length is a few hundredths of a mm short there.
    let fine = 1 << 18;
    let exact: Vec<[f64; 2]> = (0..=fine)
        .map(|i| {
            let u = i as f64 / fine as f64;
            [r * TAU * u, cope_station(axis, radial(r, seam + TAU * u), mates)]
        })
        .collect();
    let (got, want) = (length("CUT_PROFILE"), polyline_length(&exact));
    assert!(rel(got, want) < 1e-3, "cut profile length {got}, want {want}");
    // At mid-wall the cut surface is on the body's boundary, 0.1 mm towards the end is removed
    // and 0.1 mm into the stock is kept.
    let state = s.model.state();
    let body = &state.body(member).unwrap().body;
    let rho = r - wall / 2.0;
    for k in 0..16 {
        let at = radial(rho, TAU * f64::from(k) / 16.0);
        let t = cope_station(axis, at, mates);
        for (dt, want) in [
            (-0.1, solidcraft_kernel::PointClass::Outside),
            (0.0, solidcraft_kernel::PointClass::OnBoundary),
            (0.1, solidcraft_kernel::PointClass::Inside),
        ] {
            let p = combine(&[(1.0, origin), (t + dt, axis), (1.0, at)]);
            let got = body.classify_point(cad_values::Vec3::new(p[0], p[1], p[2])).unwrap();
            assert_eq!(got, want, "{member} at {p:?}, {dt:+} mm from the cut");
        }
    }
}

#[test]
fn an_equal_perpendicular_cope_matches_its_closed_form_template_and_cut() {
    let mut s = coped_joint(40., [0., 1., 0.]);
    let out = cope_export(&mut s, json!(0));
    check_cope(&s, "Tube", &out, (20.0, 2.0, 0.05), &[([0., 1., 0.], 20.0)], ([0.; 3], [1., 0., 0.]));
}

#[test]
fn an_unequal_oblique_cope_keeps_its_closed_form_template_at_every_seam() {
    let c = 0.5_f64;
    let h = (1.0 - c * c).sqrt();
    let mut s = coped_joint(60., [c, h, 0.]);
    for seam in [0.0, 0.7, PI, -0.4] {
        let out = cope_export(&mut s, json!(seam));
        check_cope(&s, "Tube", &out, (20.0, 2.0, 0.05), &[([c, h, 0.], 30.0)], ([0.; 3], [1., 0., 0.]));
    }
}

#[test]
fn a_cope_against_two_perpendicular_mates_keeps_the_surviving_envelope() {
    let mut s = Session::default();
    round_stock(&mut s, "Tube", [0., 0., 0.], [200., 0., 0.], json!(40));
    round_stock(&mut s, "Mate0", [0., -150., 0.], [0., 150., 0.], json!(40));
    round_stock(&mut s, "Mate1", [0., 0., -150.], [0., 0., 150.], json!(40));
    run(&mut s, "frame.cope", json!({"member": "Tube", "tools": ["Mate0", "Mate1"], "end": "start"}));
    let out = cope_export(&mut s, json!(0.41));
    check_cope(&s, "Tube", &out, (20.0, 2.0, 0.05), &[([0., 1., 0.], 20.0), ([0., 0., 1.], 20.0)], ([0.; 3], [1., 0., 0.]));
}

#[test]
fn a_bent_tube_exports_its_far_end_cope_with_an_inward_datum() {
    let mut s = Session::default();
    let ids = chassis_path(&mut s);
    let profile = json!({"kind": "round_tube", "diameter": 40, "wall": 2});
    run(&mut s, "frame.member", json!({"sketch": "Chassis", "lines": ids, "continuous": true, "profile": profile, "body_name": "Tube"}));
    round_stock(&mut s, "Mate", [-300., -50., 0.], [-300., 250., 0.], json!(60));
    run(&mut s, "frame.cope", json!({"member": "Tube", "tools": ["Mate"], "end": "end"}));
    let out = run(&mut s, "frame.export_cope_dxf", json!({"member": "Tube", "end": "end", "seam": 0.6457718232379019, "tolerance": 0.05}));
    // The path ends at (-300, 100, 0), and the stock runs back into +X from there.
    check_cope(&s, "Tube", &out, (20.0, 2.0, 0.05), &[([0., 1., 0.], 30.0)], ([-300., 100., 0.], [1., 0., 0.]));
}

#[test]
fn a_cope_template_follows_edits_to_both_stock_diameters() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "OD", "expression": "40 mm"}));
    run(&mut s, "parameters.add", json!({"name": "mate_OD", "expression": "60 mm"}));
    round_stock(&mut s, "Tube", [0., 0., 0.], [200., 0., 0.], json!("OD"));
    round_stock(&mut s, "Mate", [0., -200., 0.], [0., 200., 0.], json!("mate_OD"));
    run(&mut s, "frame.cope", json!({"member": "Tube", "tools": ["Mate"], "end": "start"}));
    run(&mut s, "parameters.change", json!({"name": "OD", "expression": "50 mm"}));
    run(&mut s, "parameters.change", json!({"name": "mate_OD", "expression": "80 mm"}));
    let out = cope_export(&mut s, json!(0.5));
    // A stale target stock or a stale mate cut would move the template and the mid-wall cut points.
    check_cope(&s, "Tube", &out, (25.0, 2.0, 0.05), &[([0., 1., 0.], 40.0)], ([0.; 3], [1., 0., 0.]));
}

#[test]
fn a_bend_whose_tangent_join_is_a_hair_off_still_copes_at_its_far_end() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Chassis"}));
    let h = 100.0 / 2f64.sqrt();
    // The first line leans 5e-7 rad off the arc's tangent: within the 1e-6 rad a tangent join
    // may be off, so the transported section ends 5e-7 rad off the last line's axis.
    for (cmd, p) in [
        ("sketch.line", json!({"points": [[100.0 - 1e-4, -200], [100, 0]], "ids": ["l1"], "infer": false})),
        ("sketch.arc.three_point", json!({"start": [100, 0], "through": [h, h], "end": [0, 100], "id": "a1", "infer": false})),
        ("sketch.line", json!({"points": [[0, 100], [-300, 100]], "ids": ["l2"], "infer": false})),
    ] {
        run(&mut s, cmd, p);
    }
    run(&mut s, "sketch.finish", json!({}));
    let profile = json!({"kind": "round_tube", "diameter": 40, "wall": 2});
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Chassis", "lines": ["l1", "a1", "l2"], "continuous": true, "profile": profile, "body_name": "Tube"}),
    );
    round_stock(&mut s, "Mate", [-300., -50., 0.], [-300., 250., 0.], json!(60));
    run(&mut s, "frame.cope", json!({"member": "Tube", "tools": ["Mate"], "end": "end"}));
    let out = run(&mut s, "frame.export_cope_dxf", json!({"member": "Tube", "end": "end", "seam": 0.3, "tolerance": 0.05}));
    let (x, axis) = (v3(&out["seam_direction"]), v3(&out["axis"]));
    assert!(dot(x, axis).abs() < 1e-12, "the seam direction is square to the end's axis: {out}");
    check_cope(&s, "Tube", &out, (20.0, 2.0, 0.05), &[([0., 1., 0.], 30.0)], ([-300., 100., 0.], [1., 0., 0.]));
}

#[test]
fn a_brace_copes_onto_a_rail_whose_ends_are_already_coped() {
    let mut s = Session::default();
    round_stock(&mut s, "Post", [0., -150., 0.], [0., 150., 0.], json!(60));
    round_stock(&mut s, "Rail", [0., 0., 0.], [400., 0., 0.], json!(40));
    round_stock(&mut s, "Brace", [200., 0., 0.], [200., -200., 0.], json!(30));
    // The rail's start cope removes at most (30 + 0*20)/1 = 30 mm of it; the brace's joint
    // spans 200 +/- 15 mm along the rail, clear of it, where the rail is still its nominal cylinder.
    run(&mut s, "frame.cope", json!({"member": "Rail", "tools": ["Post"], "end": "start"}));
    run(&mut s, "frame.cope", json!({"member": "Brace", "tools": ["Rail"], "end": "start"}));
    let out = run(&mut s, "frame.export_cope_dxf", json!({"member": "Brace", "end": "start", "seam": 0.2, "tolerance": 0.05}));
    check_cope(&s, "Brace", &out, (15.0, 2.0, 0.05), &[([1., 0., 0.], 20.0)], ([200., 0., 0.], [0., -1., 0.]));
    // Coping in the other order gives the same brace.
    let mut t = Session::default();
    round_stock(&mut t, "Post", [0., -150., 0.], [0., 150., 0.], json!(60));
    round_stock(&mut t, "Rail", [0., 0., 0.], [400., 0., 0.], json!(40));
    round_stock(&mut t, "Brace", [200., 0., 0.], [200., -200., 0.], json!(30));
    run(&mut t, "frame.cope", json!({"member": "Brace", "tools": ["Rail"], "end": "start"}));
    run(&mut t, "frame.cope", json!({"member": "Rail", "tools": ["Post"], "end": "start"}));
    let other = run(&mut t, "frame.export_cope_dxf", json!({"member": "Brace", "end": "start", "seam": 0.2, "tolerance": 0.05}));
    assert_eq!(other["profile"], out["profile"]);
}

#[test]
fn cope_refusals_name_the_condition_that_failed() {
    let refusal = |s: &mut Session, p: Value| s.execute("frame.cope", &p).unwrap_err().to_string();
    // A joint reaching the mate's own cope: the rail's start cope reaches 30 mm in.
    let mut s = Session::default();
    round_stock(&mut s, "Post", [0., -150., 0.], [0., 150., 0.], json!(60));
    round_stock(&mut s, "Rail", [0., 0., 0.], [400., 0., 0.], json!(40));
    round_stock(&mut s, "Brace", [40., 0., 0.], [40., -200., 0.], json!(30));
    run(&mut s, "frame.cope", json!({"member": "Rail", "tools": ["Post"], "end": "start"}));
    let before = s.doc.to_json();
    let err = refusal(&mut s, json!({"member": "Brace", "tools": ["Rail"], "end": "start"}));
    assert!(err.contains("reaches a coped end of `Rail`"), "{err}");
    assert_eq!(s.doc.to_json(), before);
    // A member drawn to the mate's wall, 20 mm off its axis.
    let mut s = Session::default();
    round_stock(&mut s, "Tube", [20., 0., 0.], [200., 0., 0.], json!(40));
    round_stock(&mut s, "Mate", [0., -150., 0.], [0., 150., 0.], json!(40));
    let err = refusal(&mut s, json!({"member": "Tube", "tools": ["Mate"], "end": "start"}));
    assert!(err.contains("20.000000 mm from the axis of `Mate`"), "{err}");
    // A mate smaller than the member.
    let mut s = Session::default();
    round_stock(&mut s, "Tube", [0., 0., 0.], [200., 0., 0.], json!(40));
    round_stock(&mut s, "Mate", [0., -150., 0.], [0., 150., 0.], json!(30));
    let err = refusal(&mut s, json!({"member": "Tube", "tools": ["Mate"], "end": "start"}));
    assert!(err.contains("`Mate` (OD 30.000 mm) is smaller than this member (OD 40.000 mm)"), "{err}");
}

#[test]
fn a_bent_tubes_far_end_wraps_right_handed_about_its_inward_axis() {
    // An oblique mate makes the cut asymmetric about the seam, so the end's y = axis × x (the wrap
    // direction) and its inward axis both show in every profile point: a y turned over, or an axis
    // pointing out of the stock, would mirror or shift the template and the mid-wall material.
    let mut s = Session::default();
    let ids = chassis_path(&mut s);
    let profile = json!({"kind": "round_tube", "diameter": 40, "wall": 2});
    run(&mut s, "frame.member", json!({"sketch": "Chassis", "lines": ids, "continuous": true, "profile": profile, "body_name": "Tube"}));
    let (c, h) = (0.5_f64, 0.75_f64.sqrt());
    round_stock(&mut s, "Mate", [-300.0 - 150.0 * c, 100.0 - 150.0 * h, 0.], [-300.0 + 150.0 * c, 100.0 + 150.0 * h, 0.], json!(60));
    run(&mut s, "frame.cope", json!({"member": "Tube", "tools": ["Mate"], "end": "end"}));
    let out = run(&mut s, "frame.export_cope_dxf", json!({"member": "Tube", "end": "end", "seam": 0.3, "tolerance": 0.05}));
    let (x, axis) = (v3(&out["seam_direction"]), v3(&out["axis"]));
    assert!(dot(x, axis).abs() < 1e-12, "{out}");
    check_cope(&s, "Tube", &out, (20.0, 2.0, 0.05), &[([c, h, 0.], 30.0)], ([-300., 100., 0.], [1., 0., 0.]));
}

#[test]
fn rotated_straight_member_copes_keep_their_pivot_seam_and_cached_terminals() {
    for continuous in [false, true] {
        for (anchor, offset) in [("origin", 0.0), ("bottom_left", 20.0)] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tube path"}));
            run(&mut s, "sketch.options", json!({"sketch_3d": true}));
            run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [200, 0, 0]]}));
            run(&mut s, "sketch.finish", json!({}));
            run(
                &mut s,
                "frame.member",
                json!({"sketch": "Tube path", "lines": ["w1"], "continuous": continuous, "body_name": "Tube",
                    "profile": {"kind": "round_tube", "diameter": 40, "wall": 2}, "anchor": anchor}),
            );
            // Along +X the baseline section axes are +Y,+Z. A bottom-left anchor puts the
            // round section's centre at (0,20,20). Its own 45-degree turn leaves that centre
            // fixed and makes section x = (0,1/sqrt(2),1/sqrt(2)), at either end of the stock.
            let before = measured(&mut s, "Tube");
            let end_face = face_pick(&s, "Tube", [0.0, offset + 19.0, offset], [-1.0, 0.0, 0.0]);
            run(&mut s, "frame.rotate_member", json!({"face": end_face, "angle": "45 deg"}));
            let solidcraft_doc::FeatureKind::FrameMemberTurn { member, .. } = &turn_step(&s).kind else { panic!("missing turn") };
            assert_eq!(member.line, if continuous { "$path" } else { "w1" });
            let after = measured(&mut s, "Tube");
            assert!(near3(after.4, [100.0, offset, offset]) && near3(after.4, before.4), "{after:?} vs {before:?}");
            assert!(rel(after.1, before.1) < 1e-9);
            round_stock(&mut s, "Start mate", [0.0, offset - 150.0, offset], [0.0, offset + 150.0, offset], json!(60));
            round_stock(&mut s, "End mate", [200.0, offset - 150.0, offset], [200.0, offset + 150.0, offset], json!(60));
            run(&mut s, "frame.cope", json!({"member": "Tube", "tools": ["Start mate"], "end": "start"}));
            run(&mut s, "frame.cope", json!({"member": "Tube", "tools": ["End mate"], "end": "end"}));
            let mut expected = Vec::new();
            for (end, x, axis) in [("start", 0.0, [1.0, 0.0, 0.0]), ("end", 200.0, [-1.0, 0.0, 0.0])] {
                let out = run(&mut s, "frame.export_cope_dxf", json!({"member": "Tube", "end": end, "seam": 0, "tolerance": 0.05}));
                let h = 1.0 / 2f64.sqrt();
                assert!(near3(v3(&out["seam_direction"]), [0.0, h, h]), "{anchor} continuous={continuous}: {out}");
                check_cope(&s, "Tube", &out, (20.0, 2.0, 0.05), &[([0.0, 1.0, 0.0], 30.0)], ([x, offset, offset], axis));
                expected.push((end, out));
            }
            let saved = s.model.saved(&s.doc).unwrap();
            for use_cache in [false, true] {
                let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
                let adopted = use_cache.then(|| solidcraft_doc::Model::adopt(&doc, &saved).unwrap());
                let mut opened = Session::new(doc);
                if let Some(model) = adopted {
                    opened.model = model;
                }
                for (end, want) in &expected {
                    let out = run(&mut opened, "frame.export_cope_dxf", json!({"member": "Tube", "end": end, "seam": 0, "tolerance": 0.05}));
                    assert_eq!(&out, want, "{anchor} continuous={continuous} cache={use_cache}");
                }
            }
        }
    }
}

#[test]
fn none_pair_and_mixed_members_keep_physical_cope_datums_and_default_behavior() {
    for mixed in [false, true] {
        let mut default_export = None;
        for explicit_none in [false, true] {
            let mut s = Session::default();
            box_frame(&mut s);
            let mut params = json!({"profile": {"kind": "round_tube", "diameter": 40, "wall": 2},
                "pairs": [top_rail()], "names": {"pair1": "Tube"}, "body_name": "Stock"});
            if mixed {
                let line = line_at_y(&s, "Base", 0.0);
                params["sketch"] = json!("Base");
                params["lines"] = json!([line]);
                params["names"][line] = json!("Other");
            }
            if explicit_none {
                params["corner"] = json!("none");
            }
            let feature = run(&mut s, "frame.member", params)["feature"].as_u64().unwrap();
            let f = s.doc.feature(feature).unwrap();
            let state = s.model.state();
            assert_eq!(solidcraft_doc::frame::member_of_body(&s.doc, &state, f, "Tube").unwrap().as_deref(), Some("pair1"));
            let solidcraft_doc::FeatureKind::FrameMember { path_sketch, pairs, .. } = &f.kind else { panic!("not a member") };
            assert_eq!(path_sketch.is_some(), mixed);
            assert_eq!(pairs[0].id, "pair1");
            round_stock(&mut s, "Mate", [0.0, -150.0, 400.0], [0.0, 150.0, 400.0], json!(60));
            run(&mut s, "frame.cope", json!({"member": "Tube", "tools": ["Mate"], "end": "start"}));
            let out = cope_export(&mut s, json!(0.3));
            check_cope(&s, "Tube", &out, (20.0, 2.0, 0.05), &[([0.0, 1.0, 0.0], 30.0)], ([0.0, 0.0, 400.0], [1.0, 0.0, 0.0]));
            if let Some(expected) = &default_export {
                assert_eq!(&out, expected);
            } else {
                default_export = Some(out);
            }
        }
    }
}

#[test]
fn finished_frames_build_but_refuse_nominal_cope_and_export_without_damage() {
    for corner in ["auto", "mitre", "butt"] {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        let r = run(
            &mut s,
            "frame.member",
            json!({"sketch": "Frame", "profile": {"kind": "round_tube", "diameter": 40, "wall": 3},
            "corner": corner, "coped": true, "body_name": "Finished"}),
        );
        let feature = r["feature"].as_u64().unwrap();
        let names: Vec<_> = s.model.state().bodies.iter().filter(|b| b.feature == feature).map(|b| b.name.clone()).collect();
        assert!(!names.is_empty(), "ordinary {corner} frame must still build");
        round_stock(&mut s, "Mate", [0.0, -150.0, 0.0], [0.0, 150.0, 0.0], json!(60));
        let doc = s.doc.to_json();
        let shapes = bodies(&mut s);
        for name in names {
            assert!(s.model.state().body(&name).unwrap().round_member().is_err());
            for (command, args) in [
                ("frame.cope", json!({"member": name, "tools": ["Mate"], "end": "start"})),
                ("frame.export_cope_dxf", json!({"member": name, "end": "start"})),
            ] {
                let error = s.execute(command, &args).unwrap_err().to_string();
                assert!(error.contains("corner None") && error.contains("unmodified"), "{error}");
                assert_eq!(s.doc.to_json(), doc);
                assert_eq!(bodies(&mut s), shapes);
            }
        }
    }
    // Main's actual split-piece route and naming remain available too, rather than
    // suppressing Auto merely to make the manufacturing certificate easier to issue.
    let mut split = rail_and_brace(0.0, "auto", json!({}));
    assert_eq!(bodies(&mut split).len(), 3);
    for body in &split.model.state().bodies {
        assert!(body.round_member().is_err());
    }
}

#[test]
fn saved_frame_caches_require_trim_records_only_for_members_along_lines() {
    for route in ["plain", "auto", "continuous", "arc"] {
        let mut s = Session::default();
        let created = if route == "arc" {
            let ids = chassis_path(&mut s);
            run(
                &mut s,
                "frame.member",
                json!({"sketch": "Chassis", "lines": [ids[1]], "body_name": "Tube",
                    "profile": {"kind": "round_tube", "diameter": 40, "wall": 2}}),
            )
        } else if route == "continuous" {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tube path"}));
            run(&mut s, "sketch.options", json!({"sketch_3d": true}));
            run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [200, 0, 0]]}));
            run(&mut s, "sketch.finish", json!({}));
            run(
                &mut s,
                "frame.member",
                json!({"sketch": "Tube path", "lines": ["w1"], "continuous": true, "body_name": "Tube",
                    "profile": {"kind": "round_tube", "diameter": 40, "wall": 2}}),
            )
        } else {
            round_stock(&mut s, "Tube", [0.0, 0.0, 0.0], [200.0, 0.0, 0.0], json!(40))
        };
        let feature = created["feature"].as_u64().unwrap();
        if let solidcraft_doc::FeatureKind::FrameMember { corner, .. } = &mut s.doc_mut().feature_mut(feature).unwrap().kind {
            if route == "auto" {
                *corner = solidcraft_doc::frame::CornerType::Auto;
            }
        } else {
            panic!("not a member");
        }
        s.refresh();
        assert!(s.model.result(feature).unwrap().error.is_none(), "{route}");
        let needs_records = matches!(route, "plain" | "auto");
        assert_eq!(s.model.state().frame_members.iter().any(|m| m.feature == feature), needs_records, "{route}");
        let mut saved = s.model.saved(&s.doc).unwrap();
        let adopted = solidcraft_doc::Model::adopt(&s.doc, &saved).unwrap();
        assert_eq!(adopted.state().bodies.len(), s.model.state().bodies.len(), "{route}");
        assert!(adopted.state().body("Tube").is_some(), "{route}");
        // Old cache states lack this field. Members along lines, jointed or not, must still be evaluated again,
        // while a route which never writes Trim records must remain directly adoptable.
        for state in saved.records["states"].as_array_mut().unwrap() {
            state.as_object_mut().unwrap().remove("frame_members");
        }
        let restored = solidcraft_doc::Model::adopt(&s.doc, &saved);
        if needs_records {
            let error = restored.err().unwrap().to_string();
            assert!(error.contains("saved model: frame members"), "{error}");
        } else {
            assert!(restored.is_ok(), "{route}: {:?}", restored.err());
        }
    }
}

#[test]
fn switching_none_to_auto_cannot_restore_stock_certificates_from_saved_or_thinned_cache() {
    let mut s = Session::default();
    let feature = round_stock(&mut s, "Tube", [0.0, 0.0, 0.0], [200.0, 0.0, 0.0], json!(40))["feature"].as_u64().unwrap();
    let plain = s.model.state().body("Tube").unwrap().round_member().unwrap().clone();
    if let solidcraft_doc::FeatureKind::FrameMember { corner, .. } = &mut s.doc_mut().feature_mut(feature).unwrap().kind {
        *corner = solidcraft_doc::frame::CornerType::Auto;
    } else {
        panic!("not a member")
    }
    s.refresh();
    assert!(s.model.result(feature).unwrap().error.is_none(), "ordinary Auto must still build");
    assert!(s.model.state().body("Tube").unwrap().round_member().is_err());
    let mut saved = s.model.saved(&s.doc).unwrap();
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let adopted = solidcraft_doc::Model::adopt(&doc, &saved).unwrap();
    assert!(adopted.state().body("Tube").unwrap().round_member().is_err());
    let reopened = Session::new(doc);
    assert!(reopened.model.state().body("Tube").unwrap().round_member().is_err());
    // Give an otherwise current, correctly fingerprinted Auto cache an old nominal
    // certificate: record validity and the retained marker must not bypass eligibility.
    let mut injected = 0;
    for body in saved.records["model_bodies"].as_array_mut().unwrap() {
        if body["feature"].as_u64() == Some(feature) {
            body["round_member"] = serde_json::to_value(&plain).unwrap();
            injected += 1;
        }
    }
    assert!(injected > 0);
    let pieces: Vec<_> = saved.bodies.iter().enumerate().map(|(i, _)| vec![(i, 1)]).collect();
    let (thinned, _, _) = saved.thinned(&pieces, 0).unwrap();
    for cache in [&saved, &thinned] {
        let error = solidcraft_doc::Model::adopt(&s.doc, cache).err().unwrap().to_string();
        assert!(error.contains("finished frame stock records need reevaluation"), "{error}");
    }
}

#[test]
fn cope_datums_follow_the_selected_groups_anchor_and_angle_after_cached_reopen() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Grouped tubes"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [200, 0, 0]]}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 300, 0], [200, 300, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "frame.member",
        json!({"sketch": "Grouped tubes", "profile": {"kind": "round_tube", "diameter": 40, "wall": 2},
        "groups": [{"lines": ["w1"], "body_name": "Other"},
                   {"lines": ["w2"], "anchor": "bottom_left", "angle": "90 deg", "body_name": "Tube"}]}),
    );
    // The second group's +X line has section axes +Z,-Y. Its bottom-left
    // anchor puts the physical centre at y=280,z=20, rather than y=300,z=0.
    round_stock(&mut s, "Mate", [0.0, 130.0, 20.0], [0.0, 430.0, 20.0], json!(60));
    run(&mut s, "frame.cope", json!({"member": "Tube", "tools": ["Mate"], "end": "start"}));
    let expected = run(&mut s, "frame.export_cope_dxf", json!({"member": "Tube", "end": "start", "seam": 0, "tolerance": 0.05}));
    assert!(near3(v3(&expected["seam_direction"]), [0.0, 0.0, 1.0]), "{expected}");
    check_cope(&s, "Tube", &expected, (20.0, 2.0, 0.05), &[([0.0, 1.0, 0.0], 30.0)], ([0.0, 280.0, 20.0], [1.0, 0.0, 0.0]));
    let saved = s.model.saved(&s.doc).unwrap();
    for use_cache in [false, true] {
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let model = use_cache.then(|| solidcraft_doc::Model::adopt(&doc, &saved).unwrap());
        let mut opened = Session::new(doc);
        if let Some(model) = model {
            opened.model = model;
        }
        let actual = run(&mut opened, "frame.export_cope_dxf", json!({"member": "Tube", "end": "start", "seam": 0, "tolerance": 0.05}));
        assert_eq!(actual, expected, "cache={use_cache}");
    }
}

// Joint plates (#21885).

/// The K joint: on XY a chord (−500,0)→(500,0) in SHS 100×100×5, then braces (0,0)→(300,300)
/// and (0,0)→(−300,300) as a second Frame Member in `brace`, both with Auto corners. The session
/// and the member bodies, chord first.
fn joint_plate_k(brace: &str) -> (Session, Vec<String>) {
    joint_plate_k_in(Session::default(), brace)
}

/// [`joint_plate_k`] in `s`'s active component.
fn joint_plate_k_in(s: Session, brace: &str) -> (Session, Vec<String>) {
    let braces: &[[[i32; 2]; 2]] = &[[[0, 0], [300, 300]], [[0, 0], [-300, 300]]];
    joint_plate_members(s, &[("Chord", "SHS 100x100x5", &[[[-500, 0], [500, 0]]]), ("Braces", brace, braces)])
}

/// A sketch on XY and a Frame Member with Auto corners for each (sketch name, SHS size, lines) in
/// `s`'s active component: the session and the member bodies, in order.
fn joint_plate_members(mut s: Session, groups: &[(&str, &str, &[[[i32; 2]; 2]])]) -> (Session, Vec<String>) {
    let mut members = Vec::new();
    for &(sketch, size, lines) in groups {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": sketch}));
        for points in lines {
            run(&mut s, "sketch.line", json!({ "points": points }));
        }
        run(&mut s, "sketch.finish", json!({}));
        let r = run(&mut s, "frame.member", json!({"sketch": sketch, "profile": {"size": size}, "corner": "auto"}));
        members.extend(r["created_bodies"].as_array().unwrap().iter().map(|b| b.as_str().unwrap().to_string()));
    }
    assert_eq!(members.len(), groups.iter().map(|g| g.2.len()).sum::<usize>(), "{members:?}");
    (s, members)
}

/// One joint on the chord's top face (z = 50) joining `members`: reach 260, t 10, the rest default.
fn joint_plate_args(s: &Session, members: &[String]) -> Value {
    let face = gusset_pick(s, &members[0], [-400., 0., 50.], [0., 0., 1.]);
    let members: Vec<Value> = members.iter().map(|b| json!({ "body": b })).collect();
    json!({"joints": [{"face": face, "members": members}], "reach": 260, "thickness": 10})
}

/// The bodies feature `id` made: name and volume, in order.
fn joint_plate_bodies(s: &Session, id: u64) -> Vec<(String, f64)> {
    s.model.state().bodies.iter().filter(|b| b.feature == id).map(|b| (b.name.clone(), b.mesh().measure().volume)).collect()
}

fn assert_same_bodies(got: &[(String, f64)], want: &[(String, f64)]) {
    assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(g.0 == w.0 && rel(g.1, w.1) < 1e-9, "{got:?} vs {want:?}");
    }
}

/// The plate the doc layer works out for the K joint (103792.8066 mm² × 10), and with smaller
/// braces a packer under each.
#[test]
fn joint_plate_creates_plate_and_packers() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let p = joint_plate_args(&s, &members);
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    let bodies = joint_plate_bodies(&s, id);
    let [(name, volume)] = bodies.as_slice() else { panic!("one plate: {bodies:?}") };
    assert_eq!(name, "Joint plate");
    assert!(rel(*volume, 103792.8066 * 10.0) < 1e-3, "{volume}");

    let (mut s, members) = joint_plate_k("SHS 80x80x5");
    let p = joint_plate_args(&s, &members);
    let r = run(&mut s, "frame.joint_plate", p);
    assert_eq!(r["created_bodies"], json!(["Joint plate", "Joint plate packer 1", "Joint plate packer 2"]), "{r}");
    for packer in ["Joint plate packer 1", "Joint plate packer 2"] {
        let b = measured(&mut s, packer);
        assert!((b.2[2] - 40.).abs() < 1e-6 && (b.3[2] - 50.).abs() < 1e-6, "{b:?}");
    }
}

#[test]
fn joint_plate_survives_reopen_undo_and_rename() {
    let (mut s, members) = joint_plate_k("SHS 80x80x5");
    let p = joint_plate_args(&s, &members);
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    let built = joint_plate_bodies(&s, id);
    assert_eq!(built.len(), 3, "{built:?}");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_same_bodies(&joint_plate_bodies(&reopened, id), &built);
    run(&mut s, "edit.undo", json!({}));
    assert!(joint_plate_bodies(&s, id).is_empty());
    run(&mut s, "edit.redo", json!({}));
    assert_same_bodies(&joint_plate_bodies(&s, id), &built);
    run(&mut s, "timeline.rename", json!({"feature": id, "name": "Node plate"}));
    assert_same_bodies(&joint_plate_bodies(&s, id), &built);
    // The picked face follows its body's new name.
    run(&mut s, "body.rename", json!({"body": members[0], "name": "Bottom chord"}));
    assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id));
    assert_same_bodies(&joint_plate_bodies(&s, id), &built);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_same_bodies(&joint_plate_bodies(&reopened, id), &built);
}

#[test]
fn joint_plate_check_reports_packers() {
    let (mut s, members) = joint_plate_k("SHS 80x80x5");
    let p = joint_plate_args(&s, &members);
    let made = run(&mut s, "frame.joint_plate", p);
    let id = made["feature"].as_u64().unwrap();
    let before = s.doc.to_json();
    let r = run(&mut s, "frame.joint_plate.check", json!({"feature": made["name"]}));
    // Beside the weld checks every steel plate has.
    let of_welds = |t: &str| t.starts_with("Weld runs: ") || t.starts_with("the fillet's toe reaches ");
    let checks: Vec<&Value> = r["checks"].as_array().unwrap().iter().filter(|c| !of_welds(c["text"].as_str().unwrap())).collect();
    assert_eq!(checks.len(), 2, "{r}");
    for c in checks {
        assert_eq!(c["level"], "info", "{r}");
        assert!(c["text"].as_str().unwrap().starts_with("Packer 10 mm under "), "{r}");
    }
    assert_eq!(s.doc.to_json(), before);
    // Read-only: the next undo takes the joint plate away.
    run(&mut s, "edit.undo", json!({}));
    assert!(joint_plate_bodies(&s, id).is_empty());
    assert!(s.execute("frame.joint_plate.check", &json!({"feature": "Chord"})).is_err());
}

/// The chord's top face of the K joint lists the K joint alone (the far ends meet nothing), by
/// the member bodies `frame.joint_plate` takes, and changes nothing.
#[test]
fn joint_plate_joints_round_trip_into_the_command() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let face = gusset_pick(&s, &members[0], [-400., 0., 50.], [0., 0., 1.]);
    let before = s.doc.to_json();
    let r = run(&mut s, "frame.joint_plate.joints", json!({ "face": face }));
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(r["joints"], json!([{ "members": members }]), "{r}");
    let names: Vec<String> = r["joints"][0]["members"].as_array().unwrap().iter().map(|b| b.as_str().unwrap().to_string()).collect();
    let p = joint_plate_args(&s, &names);
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    assert_eq!(joint_plate_bodies(&s, id).len(), 1);
}

#[test]
fn joints_need_a_frame_member_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let face = gusset_pick(&s, "Block", [5., 5., 10.], [0., 0., 1.]);
    let r = s.execute("frame.joint_plate.joints", &json!({ "face": face }));
    assert!(matches!(&r, Err(crate::EngineError::BadParams { .. })) && format!("{r:?}").contains("pick a face of a frame member"), "{r:?}");
}

#[test]
fn joint_plate_joints_refuses_unknown_keys() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let face = gusset_pick(&s, &members[0], [-400., 0., 50.], [0., 0., 1.]);
    let r = s.execute("frame.joint_plate.joints", &json!({"face": face, "extra": 1}));
    assert!(matches!(&r, Err(crate::EngineError::BadParams { .. })) && format!("{r:?}").contains("unknown parameter `extra`"), "{r:?}");
}

#[test]
fn joint_plate_refuses_hostile_params() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let good = joint_plate_args(&s, &members);
    run(&mut s, "solid.box", json!({"corner": [0, 0, 500], "length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let with = |change: &dyn Fn(&mut Value)| {
        let mut p = good.clone();
        change(&mut p);
        p
    };
    let joint = good["joints"][0].clone();
    // Distinct joints and members, so only the count refuses them, not a repeat.
    let many: Vec<Value> = (0..65)
        .map(|i| {
            let mut j = joint.clone();
            j["members"][0]["reach"] = json!(100 + i);
            j["members"][1] = json!({"body": format!("Brace {i}")});
            j
        })
        .collect();
    let seven: Vec<Value> = (0..7).map(|i| json!({"body": format!("Member {i}")})).collect();
    let counted = [("65 joints", "1 to 64 joints", json!(many)), ("7 members", "2 to 6 members", json!(seven))];
    for (what, why, value) in counted {
        let p = with(&|p| if what == "65 joints" { p["joints"] = value.clone() } else { p["joints"][0]["members"] = value.clone() });
        let e = s.execute("frame.joint_plate", &p).unwrap_err().to_string();
        assert!(e.contains(why), "{what}: {e}");
    }
    let cases = [
        ("a member twice", with(&|p| p["joints"][0]["members"][2] = joint["members"][1].clone())),
        ("a joint twice", {
            let mut again = joint.clone();
            again["members"].as_array_mut().unwrap().reverse();
            with(&|p| p["joints"] = json!([joint.clone(), again.clone()]))
        }),
        ("not a member", with(&|p| p["joints"][0]["members"][2] = json!({"body": "Block"}))),
        ("reach nan", with(&|p| p["reach"] = json!("nan"))),
        ("member reach nan", with(&|p| p["joints"][0]["members"][1]["reach"] = json!("nan"))),
        ("fit_holes 0", with(&|p| p["fit_holes"] = json!(0))),
        ("fit_holes 61", with(&|p| p["fit_holes"] = json!(61))),
        ("unknown key", with(&|p| p["unsupported"] = json!(true))),
        ("unknown joint key", with(&|p| p["joints"][0]["unsupported"] = json!(true))),
        ("unknown member key", with(&|p| p["joints"][0]["members"][0]["unsupported"] = json!(true))),
    ];
    for (what, p) in cases {
        let before = s.doc.to_json();
        let r = s.execute("frame.joint_plate", &p);
        assert!(matches!(r, Err(crate::EngineError::BadParams { .. })), "{what}: {r:?}");
        assert_eq!(s.doc.to_json(), before, "{what}");
    }
    let id = run(&mut s, "frame.joint_plate", good)["feature"].as_u64().unwrap();
    let r = s.execute("frame.joint_plate.check", &json!({"feature": id, "unsupported": true}));
    assert!(matches!(r, Err(crate::EngineError::BadParams { .. })), "{r:?}");
}

/// Members turned in place by a Move after they were made are refused as moved, by name, not
/// as turned off square to the plate.
#[test]
fn joint_plate_refuses_members_moved_after_they_were_made() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    run(&mut s, "solid.move", json!({"bodies": [members[1], members[2]], "axis": [0, 0, 1], "angle": 45}));
    let e = s.execute("frame.joint_plate", &joint_plate_args(&s, &members)).unwrap_err().to_string();
    assert!(e.contains("not supported yet: a frame member moved after it was made"), "{e}");
    assert!(!e.contains("turned off square"), "{e}");
}

/// A plate's face must be a member's: a box top level with the chord's is refused.
#[test]
fn joint_plate_refuses_a_face_off_the_members() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    run(&mut s, "solid.box", json!({"corner": [600, -50, -50], "length": 100, "width": 100, "height": 100, "body_name": "Block"}));
    let mut p = joint_plate_args(&s, &members);
    p["joints"][0]["face"] = gusset_pick(&s, "Block", [650., 0., 50.], [0., 0., 1.]);
    let before = s.doc.to_json();
    let e = s.execute("frame.joint_plate", &p).unwrap_err().to_string();
    assert!(e.contains("a joint plate needs a planar face picked on a frame member"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// A body's name stays on its plate or packer: when the far plate comes in, when the joints are
/// listed the other way round, and with them a joint's members.
#[test]
fn joint_plate_names_follow_their_bodies() {
    let (mut s, members) = joint_plate_k("SHS 80x80x5");
    let p = joint_plate_args(&s, &members);
    let id = run(&mut s, "frame.joint_plate", p.clone())["feature"].as_u64().unwrap();
    let volume = |s: &Session, name: &str| joint_plate_bodies(s, id).into_iter().find(|b| b.0 == name).map(|b| b.1);
    let shim = volume(&s, "Joint plate packer 1").unwrap();
    run(&mut s, "body.rename", json!({"body": "Joint plate packer 1", "name": "Brace shim"}));
    let mut both = p.clone();
    both["sides"] = json!("both");
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.joint_plate", "params": both}));
    let bodies = joint_plate_bodies(&s, id);
    assert_eq!(bodies.len(), 6, "{bodies:?}");
    let got = volume(&s, "Brace shim").unwrap_or_else(|| panic!("{bodies:?}"));
    assert!(rel(got, shim) < 1e-9, "{got} vs {shim}: {bodies:?}");
    // Both joints of a chord with a post at each end: the plate on the second is renamed, then
    // the joints and their members are listed the other way round.
    let posts: &[[[i32; 2]; 2]] = &[[[-300, 0], [-300, 300]], [[300, 0], [300, 300]]];
    let (mut s, members) =
        joint_plate_members(Session::default(), &[("Chord", "SHS 100x100x5", &[[[-500, 0], [500, 0]]]), ("Posts", "SHS 80x80x5", posts)]);
    let joint = |post: &str, x: f64| json!({"face": gusset_pick(&s, &members[0], [x, 0., 50.], [0., 0., 1.]), "members": [{"body": members[0]}, {"body": post}]});
    let (a, b) = (joint(&members[1], -400.0), joint(&members[2], 400.0));
    let p = json!({"joints": [a, b], "reach": 150, "thickness": 10});
    let id = run(&mut s, "frame.joint_plate", p.clone())["feature"].as_u64().unwrap();
    let at = |s: &Session, name: &str| {
        let st = s.model.state();
        let b = st.body(name).unwrap_or_else(|| panic!("no {name}: {:?}", joint_plate_bodies(s, id)));
        b.body.exact_bounds().unwrap().center().x
    };
    let names: Vec<String> = joint_plate_bodies(&s, id).into_iter().map(|b| b.0).collect();
    assert_eq!(names.len(), 4, "{names:?}");
    let second = names.iter().find(|n| n.starts_with("Joint plate (") && at(&s, n) > 0.0).cloned().unwrap();
    let post_packer = names.iter().find(|n| n.contains("packer") && at(&s, n) > 200.0).cloned().unwrap();
    run(&mut s, "body.rename", json!({"body": second, "name": "Right node"}));
    run(&mut s, "body.rename", json!({"body": post_packer, "name": "Right shim"}));
    let mut swapped = p.clone();
    let mut b = b.clone();
    b["members"].as_array_mut().unwrap().reverse();
    swapped["joints"] = json!([b, a]);
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.joint_plate", "params": swapped}));
    assert!(at(&s, "Right node") > 250.0, "{:?}", joint_plate_bodies(&s, id));
    assert!(at(&s, "Right shim") > 250.0, "{:?}", joint_plate_bodies(&s, id));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(at(&reopened, "Right node") > 250.0 && at(&reopened, "Right shim") > 250.0);
}

/// A member's own reach keeps its parameter name, and so what reads it, whatever order the
/// members and joints are listed in.
#[test]
fn joint_plate_member_reaches_keep_their_names() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let mut p = joint_plate_args(&s, &members);
    p["joints"][0]["members"][1]["reach"] = json!(200);
    p["joints"][0]["members"][2]["reach"] = json!(300);
    let id = run(&mut s, "frame.joint_plate", p.clone())["feature"].as_u64().unwrap();
    // The name on each input, by its expression.
    let names = |s: &Session| -> Vec<(String, String)> {
        let f = s.doc.feature(id).unwrap();
        f.kind.inputs().into_iter().zip(&f.param_names).map(|((_, e, _), n)| (e.to_string(), n.clone())).collect()
    };
    let before = names(&s);
    let named = |all: &[(String, String)], e: &str| all.iter().find(|(x, _)| x == e).map(|(_, n)| n.clone()).unwrap();
    let (two, three, plate) = (named(&before, "200"), named(&before, "300"), named(&before, "260"));
    assert!(!two.is_empty() && two != three && plate != two, "{before:?}");
    p["joints"][0]["members"].as_array_mut().unwrap().swap(1, 2);
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.joint_plate", "params": p.clone()}));
    let after = names(&s);
    assert_eq!((named(&after, "200"), named(&after, "300"), named(&after, "260")), (two.clone(), three, plate.clone()), "{after:?}");
    // The other brace's override dropped: the first keeps its name.
    p["joints"][0]["members"][1].as_object_mut().unwrap().remove("reach");
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.joint_plate", "params": p}));
    let after = names(&s);
    assert_eq!((named(&after, "200"), named(&after, "260")), (two, plate), "{after:?}");
}

/// A chord through two joints with its own reach at each: the two keep their names when the joints
/// are listed the other way round, and when one of the joints gains a member.
#[test]
fn joint_plate_reaches_of_a_shared_member_keep_their_names() {
    let webs: &[[[i32; 2]; 2]] = &[[[-300, 0], [-300, 300]], [[300, 0], [300, 300]], [[300, 0], [600, 300]]];
    let (mut s, members) =
        joint_plate_members(Session::default(), &[("Chord", "SHS 100x100x5", &[[[-700, 0], [700, 0]]]), ("Webs", "SHS 100x100x5", webs)]);
    let joint = |webs: &[&String], x: f64, reach: i32| {
        let mut on = vec![json!({"body": members[0], "reach": reach})];
        on.extend(webs.iter().map(|w| json!({ "body": w })));
        json!({"face": gusset_pick(&s, &members[0], [x, 0., 50.], [0., 0., 1.]), "members": on})
    };
    let (a, b) = (joint(&[&members[1]], -400.0, 200), joint(&[&members[2]], 400.0, 250));
    let wider = joint(&[&members[2], &members[3]], 400.0, 250);
    let params = |joints: Value| json!({"joints": joints, "reach": 260, "thickness": 10});
    let id = run(&mut s, "frame.joint_plate", params(json!([a, b])))["feature"].as_u64().unwrap();
    let names = |s: &Session| -> Vec<String> {
        let f = s.doc.feature(id).unwrap();
        let inputs: Vec<(String, String)> =
            f.kind.inputs().into_iter().zip(&f.param_names).map(|((_, e, _), n)| (e.to_string(), n.clone())).collect();
        ["200", "250", "260"].iter().map(|e| inputs.iter().find(|(x, _)| x == e).unwrap_or_else(|| panic!("{e}: {inputs:?}")).1.clone()).collect()
    };
    let before = names(&s);
    assert!(before.iter().all(|n| !n.is_empty()) && before[0] != before[1], "{before:?}");
    for (what, joints) in [("swapped", json!([b, a])), ("a member more", json!([wider, a]))] {
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.joint_plate", "params": params(joints)}));
        assert_eq!(names(&s), before, "{what}");
    }
}

/// A joint plate pasted with its members sits on the pasted members: its faces are theirs.
#[test]
fn a_pasted_joint_plate_lies_on_the_pasted_members() {
    let (mut s, members) = joint_plate_k("SHS 80x80x5");
    let p = joint_plate_args(&s, &members);
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    run(&mut s, "timeline.copy", json!({"features": features}));
    let pasted = run(&mut s, "timeline.paste", json!({"translate": [0, 2000, 0]}));
    assert!(pasted["errors"].as_array().unwrap().is_empty(), "{pasted}");
    let f = s.doc.features.iter().rfind(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameJointPlate { .. }) && f.id != id).unwrap();
    let solidcraft_doc::FeatureKind::FrameJointPlate { joints, .. } = &f.kind else { panic!("a joint plate") };
    let anchor = crate::cmd::sketch::face::anchor(&joints[0].plane).unwrap();
    let st = s.model.state();
    let on = st.body(&anchor.target.body).unwrap();
    assert!(
        !features.contains(&on.feature)
            && matches!(s.doc.feature(on.feature).map(|g| &g.kind), Some(solidcraft_doc::FeatureKind::FrameMember { .. })),
        "{anchor:?}"
    );
    assert!(!members.contains(&anchor.target.body), "{anchor:?}");
    assert!(s.model.result(f.id).unwrap().error.is_none(), "{:?}", s.model.result(f.id));
    let copies = joint_plate_bodies(&s, f.id);
    assert_eq!(copies.len(), 3, "{copies:?}");
    for (name, _) in &copies {
        assert!(st.body(name).unwrap().body.exact_bounds().unwrap().min.y > 1000.0, "{name}");
    }
}

/// A pasted joint plate's empty name slots stay empty, so a far plate it gets later is named as a
/// plate, not after the slot.
#[test]
fn a_pasted_joint_plate_keeps_its_empty_name_slots() {
    let (mut s, members) = joint_plate_k("SHS 80x80x5");
    let p = joint_plate_args(&s, &members);
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    let stored = s.doc.feature(id).unwrap().body_names.clone();
    assert!(stored.iter().any(String::is_empty), "the far plate's slot: {stored:?}");
    run(&mut s, "timeline.copy", json!({"features": [id]}));
    run(&mut s, "timeline.paste", json!({}));
    let copy = s.doc.features.last().unwrap();
    assert_eq!(copy.body_names.iter().map(String::is_empty).collect::<Vec<_>>(), stored.iter().map(String::is_empty).collect::<Vec<_>>());
    let (copy, name) = (copy.id, copy.name.clone());
    let mut both = joint_plate_args(&s, &members);
    both["sides"] = json!("both");
    run(&mut s, "timeline.redefine", json!({"feature": name, "command": "frame.joint_plate", "params": both}));
    let names: Vec<String> = joint_plate_bodies(&s, copy).into_iter().map(|b| b.0).collect();
    assert_eq!(names.len(), 6, "{names:?}");
    assert_eq!(names.iter().filter(|n| n.starts_with("Joint plate (")).count(), 2, "{names:?}");
    assert!(names.iter().all(|n| n.starts_with("Joint plate")), "{names:?}");
}

/// The K joint's plate with one hole line under Eurocode for M20 in `mode`, and `pitch` when
/// given (the rest from the Typical preset).
fn joint_plate_eurocode(s: &Session, members: &[String], mode: &str, pitch: Option<&str>) -> Value {
    let mut p = joint_plate_args(s, members);
    p["lines"] = json!("one");
    p["rules"] = json!({"set": "eurocode", "mode": mode, "bolt": "M20"});
    if let Some(pitch) = pitch {
        p["pitch"] = json!(pitch);
    }
    p
}

/// Eurocode, M20 and no lengths: the hole is M20's normal round hole (22) and the spacings are
/// Typical's (e 35, p 65, gauge 70, end 35); the rule set's defaults are stored with its
/// snapshot and read back the same from the saved design. `set: none` stores no rules.
#[test]
fn joint_plate_rules_round_trip_into_the_command() {
    use solidcraft_doc::joint_rules::{self, BoltGrade, EdgeGrade, Exc, HoleMaking, Mode, Preset, Set};
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let mut p = joint_plate_args(&s, &members);
    p["lines"] = json!("one");
    p["rules"] = json!({"set": "eurocode", "bolt": "M20"});
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    assert_eq!(joint_plate_bodies(&s, id).len(), 1);
    let kind = s.doc.feature(id).unwrap().kind.clone();
    let solidcraft_doc::FeatureKind::FrameJointPlate { hole_diameter, edge_distance, pitch, gauge, end_clearance, rules: Some(rules), .. } = &kind
    else {
        panic!("a joint plate with rules: {kind:?}")
    };
    let lengths = [hole_diameter, edge_distance, pitch, gauge, end_clearance].map(|e| e.as_ref());
    assert_eq!(lengths, ["22 mm", "35 mm", "65 mm", "70 mm", "35 mm"]);
    let want = joint_rules::Use {
        snapshot: joint_rules::snapshot(Set::Eurocode).unwrap(),
        mode: Mode::Enforce,
        preset: Preset::Typical,
        bolt: "M20".into(),
        bolt_grade: BoltGrade::G8_8,
        exc: Exc::Exc2,
        edge_grade: EdgeGrade::P1,
        holes: HoleMaking::Drilled,
        exposed: true,
        steel: joint_rules::SteelGrade::S355,
        edge_cut: joint_rules::EdgeCut::Sheared,
        plate: joint_rules::PlateMaterial::Steel,
    };
    assert_eq!(**rules, want);
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.feature(id).unwrap().kind, kind);

    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let mut p = joint_plate_args(&s, &members);
    p["rules"] = json!({"set": "none"});
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    let Some(solidcraft_doc::FeatureKind::FrameJointPlate { rules, hole_diameter, .. }) = s.doc.feature(id).map(|f| &f.kind) else {
        panic!("a joint plate")
    };
    assert!(rules.is_none() && hole_diameter == "22 mm", "{rules:?} {hole_diameter}");
}

/// Spec §8: under Enforce a script's pitch under 2.2 d₀ is refused with Table 3.3's text and the
/// fix, and the design is left as it was.
#[test]
fn enforce_refuses_a_script_value_that_breaks_the_rules() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let p = joint_plate_eurocode(&s, &members, "enforce", Some("40 mm"));
    let (before, steps) = (s.doc.to_json(), s.undo.len());
    let e = s.execute("frame.joint_plate", &p).unwrap_err().to_string();
    let want = "pitch 40 mm is under 2.2 d₀ = 48.4 mm (EN 1993-1-8 Table 3.3); make it at least 48.4 mm: edit the plate, or switch to Warn only";
    assert!(e.contains(want), "{e}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), steps);
}

/// Warn only keeps the pitch of 40 and builds the plate, saying so; its checks list the break as
/// a `warn` with its clause, edition and confidence, and the limits met as `ok`.
#[test]
fn warn_only_keeps_the_value_and_reports_it() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let p = joint_plate_eurocode(&s, &members, "warn", Some("40 mm"));
    let made = run(&mut s, "frame.joint_plate", p);
    let id = made["feature"].as_u64().unwrap();
    assert_eq!(joint_plate_bodies(&s, id).len(), 1);
    // The other break is the fillet's toe on the tube's corner radius (set-back 0).
    assert!(made["warning"].as_str().unwrap().contains("2 rule breaks (Eurocode, draft)"), "{made}");
    let r = run(&mut s, "frame.joint_plate.check", json!({"feature": id}));
    let checks = r["checks"].as_array().unwrap();
    let warns: Vec<&Value> = checks.iter().filter(|c| c["level"] == "warn" && c["clause"] != "EN 10219-2 Table 3").collect();
    let want = json!({
        "level": "warn",
        "text": "pitch 40 mm is under 2.2 d₀ = 48.4 mm (EN 1993-1-8 Table 3.3); make it at least 48.4 mm",
        "clause": "EN 1993-1-8 Table 3.3",
        "edition": "EN 1993-1-8:2005",
        "confidence": "checked",
    });
    assert_eq!(warns, [&want], "{r}");
    let edge = checks.iter().find(|c| c["text"].as_str().unwrap().starts_with("edge distance 35 mm ≥")).unwrap();
    assert_eq!(edge["level"], "ok", "{r}");
    assert_eq!(edge["clause"], "EN 1993-1-8 Table 3.3", "{r}");
}

/// `.check {params}` checks the plate the dialog's parameters would make: both breaks of an
/// Enforce plate (pitch 40, edge 20), with nothing made, changed or put on the undo stack.
#[test]
fn check_takes_the_dialogs_parameters() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let mut p = joint_plate_eurocode(&s, &members, "enforce", Some("40 mm"));
    p["edge_distance"] = json!("20 mm");
    let (before, steps, features) = (s.doc.to_json(), s.undo.len(), s.doc.features.len());
    let r = run(&mut s, "frame.joint_plate.check", json!({ "params": p }));
    let errors: Vec<&str> = r["checks"].as_array().unwrap().iter().filter(|c| c["level"] == "error").map(|c| c["text"].as_str().unwrap()).collect();
    assert_eq!(
        errors,
        [
            "edge distance 20 mm is under 1.2 d₀ = 26.4 mm (EN 1993-1-8 Table 3.3); make it at least 26.4 mm",
            "pitch 40 mm is under 2.2 d₀ = 48.4 mm (EN 1993-1-8 Table 3.3); make it at least 48.4 mm",
        ],
        "{r}"
    );
    assert_eq!(s.doc.to_json(), before);
    assert_eq!((s.undo.len(), s.doc.features.len()), (steps, features));
    // One of `feature` and `params`, not both or neither.
    for bad in [json!({}), json!({"feature": "Joint plate", "params": p})] {
        let r = s.execute("frame.joint_plate.check", &bad);
        assert!(matches!(&r, Err(crate::EngineError::BadParams { .. })) && format!("{r:?}").contains("one of `feature` and `params`"), "{r:?}");
    }
}

/// Note 5 under the default Enforce: two staggered lines with no spacings take the preset's pitch
/// and gauge that keep every pair of holes 2.4 d₀ = 52.8 apart (M20: Minimum 45.8 at pitch 52.8,
/// Typical 50 at pitch 70), so the check has no error and the plate is made.
#[test]
fn joint_plate_staggered_presets_meet_note_5() {
    for (preset, want) in [("minimum", "45.8 mm"), ("typical", "50 mm")] {
        let (mut s, members) = joint_plate_k("SHS 100x100x5");
        let mut p = joint_plate_eurocode(&s, &members, "enforce", None);
        p["lines"] = json!("two");
        p["pattern"] = json!("staggered");
        p["rules"]["preset"] = json!(preset);
        let r = run(&mut s, "frame.joint_plate.check", json!({ "params": p }));
        assert!(!r["checks"].as_array().unwrap().iter().any(|c| c["level"] == "error"), "{preset}: {r}");
        let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
        assert_eq!(joint_plate_bodies(&s, id).len(), 1, "{preset}");
        let Some(solidcraft_doc::FeatureKind::FrameJointPlate { gauge, .. }) = s.doc.feature(id).map(|f| &f.kind) else { panic!("a joint plate") };
        assert_eq!(gauge.as_ref(), want, "{preset}");
    }
}

/// `timeline.edit` can set a ruled plate's stored hole, which the command refuses: the check
/// holds it to the bolt's, so 18 mm on M20 is a Table 11 break, not a pass of the d₀ limits.
#[test]
fn joint_plate_hole_edited_off_the_bolt_is_a_break() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let p = joint_plate_eurocode(&s, &members, "warn", None);
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"hole_diameter": "18 mm"}}));
    let r = run(&mut s, "frame.joint_plate.check", json!({ "feature": id }));
    // Leaving out the fillet's toe on the corner radius (set-back 0), a weld rule.
    let bolt = |c: &&Value| c["level"] == "warn" && c["clause"] != "EN 10219-2 Table 3";
    let warns: Vec<&str> = r["checks"].as_array().unwrap().iter().filter(bolt).map(|c| c["text"].as_str().unwrap()).collect();
    assert_eq!(warns, ["hole 18 mm isn't M20's normal round hole 22 mm (EN 1090-2 6.6.1 Table 11); make it 22 mm"], "{r}");
}

/// A redefine with the same set, company set and bolt keeps what the command can't be told
/// (design 6.6): the stored snapshot, though today's edition differs, and a hole edited through
/// `timeline.edit`. Another bolt takes the set's numbers afresh.
#[test]
fn joint_plate_redefine_keeps_its_snapshot_and_edited_hole() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let p = joint_plate_eurocode(&s, &members, "warn", None);
    let id = run(&mut s, "frame.joint_plate", p.clone())["feature"].as_u64().unwrap();
    if let Some(solidcraft_doc::FeatureKind::FrameJointPlate { rules: Some(r), .. }) = s.doc_mut().feature_mut(id).map(|f| &mut f.kind) {
        if let Some(l) = r.snapshot.edge_min.as_mut() {
            l.value = 1.3;
        }
        r.snapshot.edition = "an older edition".into();
    }
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"hole_diameter": "24 mm"}}));
    let stored = |s: &Session| match s.doc.feature(id).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::FrameJointPlate { rules: Some(r), hole_diameter, reach, .. }) => (
            r.snapshot.edge_min.as_ref().map(|l| l.value),
            r.snapshot.edition.clone(),
            hole_diameter.as_ref().to_string(),
            reach.as_ref().to_string(),
        ),
        _ => panic!("a ruled joint plate"),
    };
    let mut q = p.clone();
    q["reach"] = json!("250 mm");
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.joint_plate", "params": q}));
    assert_eq!(stored(&s), (Some(1.3), "an older edition".to_string(), "24 mm".to_string(), "250 mm".to_string()));
    let mut q = p;
    q["rules"]["bolt"] = json!("M24");
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.joint_plate", "params": q}));
    let (edge, edition, hole, _) = stored(&s);
    assert_eq!((edge, hole.as_str()), (Some(1.2), "26 mm"));
    assert_ne!(edition, "an older edition");
}

/// A redefine takes what the command gives where it gives the hole: a rivet's or plug weld's typed
/// hole under a rule set, which has no bolt, and under Enforce the bolt's own hole in place of one
/// edited while the plate was Warn only, which Enforce would refuse.
#[test]
fn joint_plate_redefine_changes_a_typed_hole() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let hole = |s: &Session, id: u64| match s.doc.feature(id).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::FrameJointPlate { hole_diameter, .. }) => hole_diameter.as_ref().to_string(),
        _ => panic!("a joint plate"),
    };
    let spacings = json!({"edge_distance": "35", "pitch": "65", "gauge": "55", "end_clearance": "35", "rules": {"set": "eurocode", "mode": "warn"}});
    for (fixing, first, then) in [("rivet", "11 mm", "13 mm"), ("plug_weld", "20 mm", "24 mm")] {
        let mut p = joint_plate_fixing(&s, &members, fixing, spacings.clone());
        p["hole_diameter"] = json!(first);
        let id = run(&mut s, "frame.joint_plate", p.clone())["feature"].as_u64().unwrap();
        assert_eq!(hole(&s, id), first, "{fixing}");
        p["hole_diameter"] = json!(then);
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.joint_plate", "params": p}));
        assert_eq!(hole(&s, id), then, "{fixing}");
        run(&mut s, "timeline.delete", json!({"feature": id}));
    }
    let p = joint_plate_eurocode(&s, &members, "warn", None);
    let id = run(&mut s, "frame.joint_plate", p.clone())["feature"].as_u64().unwrap();
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"hole_diameter": "24 mm"}}));
    let mut q = p;
    q["rules"]["mode"] = json!("enforce");
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.joint_plate", "params": q}));
    assert_eq!(hole(&s, id), "22 mm");
}

/// `frame.joint_plate.check`'s `feature`: a number is the id even when another plate is named
/// it, and a name is the active component's.
#[test]
fn joint_plate_check_resolves_its_feature_as_the_timeline_does() {
    let ruled_text = |r: &Value| r["checks"].as_array().unwrap().iter().any(|c| c["text"].as_str().is_some_and(|t| t.starts_with("Eurocode rules")));
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let (p, q) = (joint_plate_eurocode(&s, &members, "warn", None), joint_plate_args(&s, &members));
    let ruled = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    let plain = run(&mut s, "frame.joint_plate", q)["feature"].as_u64().unwrap();
    run(&mut s, "timeline.rename", json!({"feature": plain, "name": ruled.to_string()}));
    assert!(ruled_text(&run(&mut s, "frame.joint_plate.check", json!({"feature": ruled}))));
    // "Node" in two components: the active one's.
    let mut s = Session::default();
    let a = run(&mut s, "component.create", json!({"name": "A", "grounded": false}))["component"].as_u64().unwrap();
    let (mut s, members) = joint_plate_k_in(s, "SHS 100x100x5");
    let mut p = joint_plate_eurocode(&s, &members, "warn", None);
    p["name"] = json!("Node");
    run(&mut s, "frame.joint_plate", p);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "B", "grounded": false}));
    let (mut s, members) = joint_plate_k_in(s, "SHS 100x100x5");
    let mut p = joint_plate_args(&s, &members);
    p["name"] = json!("Node");
    run(&mut s, "frame.joint_plate", p);
    assert!(!ruled_text(&run(&mut s, "frame.joint_plate.check", json!({"feature": "Node"}))));
    run(&mut s, "component.activate", json!({"component": a}));
    assert!(ruled_text(&run(&mut s, "frame.joint_plate.check", json!({"feature": "Node"}))));
}

/// Review Focus 4: hostile rules from a script are refused by name, by the command and by its
/// check of the same parameters, and change nothing.
#[test]
fn joint_plate_rules_refuse_hostile_values() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let good = joint_plate_eurocode(&s, &members, "enforce", None);
    let with = |change: &dyn Fn(&mut Value)| {
        let mut p = good.clone();
        change(&mut p);
        p
    };
    let cases = [
        ("`M999`", with(&|p| p["rules"]["bolt"] = json!("M999"))),
        ("`m20`", with(&|p| p["rules"]["bolt"] = json!("m20"))),
        ("`m20 `", with(&|p| p["rules"]["bolt"] = json!("m20 "))),
        ("`NaN`", with(&|p| p["rules"]["bolt"] = json!("NaN"))),
        ("`rules.bolt`", with(&|p| p["rules"]["bolt"] = json!(20))),
        ("unknown bolt ``", with(&|p| p["rules"]["bolt"] = json!(""))),
        ("`rules.bolt` is required", with(&|p| p["rules"].as_object_mut().unwrap().retain(|k, _| k != "bolt"))),
        ("`maybe`", with(&|p| p["rules"]["mode"] = json!("maybe"))),
        ("`rules.exposed`", with(&|p| p["rules"]["exposed"] = json!("yes"))),
        ("`extra`", with(&|p| p["rules"]["extra"] = json!(1))),
        ("`hole_diameter`", with(&|p| p["hole_diameter"] = json!("22 mm"))),
        ("`edge_distance` is required with `rules.preset` custom", with(&|p| p["rules"]["preset"] = json!("custom"))),
        // Under AISC: a 5000-character bolt, shown cut short, and a grade no set has.
        (
            "unknown bolt `nnnnnnnnnnnnnnnn` in `rules.bolt`: the AISC rule set takes",
            with(&|p| p["rules"] = json!({"set": "aisc", "bolt": "n".repeat(5000)})),
        ),
        ("`a999`", with(&|p| p["rules"] = json!({"set": "aisc", "bolt": "M20", "bolt_grade": "a999"}))),
    ];
    for (name, p) in cases {
        let (before, steps) = (s.doc.to_json(), s.undo.len());
        for (command, params) in [("frame.joint_plate", p.clone()), ("frame.joint_plate.check", json!({ "params": p }))] {
            let r = s.execute(command, &params);
            assert!(matches!(&r, Err(crate::EngineError::BadParams { .. })) && format!("{r:?}").contains(name), "{command} {name}: {r:?}");
            assert_eq!((s.doc.to_json(), s.undo.len()), (before.clone(), steps), "{command} {name}");
        }
    }
    // Custom with every spacing typed builds.
    let p = with(&|p| {
        p["rules"]["preset"] = json!("custom");
        for (k, v) in [("edge_distance", "30"), ("pitch", "60"), ("gauge", "60"), ("end_clearance", "30")] {
            p[k] = json!(v);
        }
    });
    run(&mut s, "frame.joint_plate", p);
}

/// AISC and AS through the command, each building on the K joint: a 3/4 in plate at AISC's
/// Minimum takes Table J3.3's 13/16 in hole (20.6375 mm), Table J3.4's 1 in edge and end and
/// 2⅔ d = 50.8 mm spacings; an AS M20 plate with machine-cut edges takes d + 2 = 22 mm and
/// Typical's 1.5 d edge and end (30 → 40) and 2.5 d spacings (50 → 65). Grade and steel left out
/// are the set's (ruling 13). A company set on an AISC base listing only 3/4 in makes a 3/4 in
/// plate and refuses M20, naming its list.
#[test]
fn joint_plate_takes_aisc_and_as() {
    use solidcraft_doc::joint_rules::{BoltGrade, EdgeCut, Set, SteelGrade};
    let cases = [
        (
            json!({"set": "aisc", "bolt": "3/4 in", "preset": "minimum"}),
            ["20.6375 mm", "25.4 mm", "50.8 mm", "50.8 mm", "25.4 mm"],
            (Set::Aisc, BoltGrade::A325, SteelGrade::A500C, EdgeCut::Sheared),
        ),
        (
            json!({"set": "as", "bolt": "M20", "edge_cut": "machine"}),
            ["22 mm", "40 mm", "65 mm", "65 mm", "40 mm"],
            (Set::As, BoltGrade::G8_8S, SteelGrade::C350L0, EdgeCut::Machine),
        ),
    ];
    for (rules, want, (set, grade, steel, cut)) in cases {
        let (mut s, members) = joint_plate_k("SHS 100x100x5");
        let mut p = joint_plate_args(&s, &members);
        p["lines"] = json!("one");
        p["rules"] = rules;
        let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
        assert_eq!(joint_plate_bodies(&s, id).len(), 1, "{set:?}");
        let Some(solidcraft_doc::FeatureKind::FrameJointPlate {
            hole_diameter, edge_distance, pitch, gauge, end_clearance, rules: Some(rules), ..
        }) = s.doc.feature(id).map(|f| &f.kind)
        else {
            panic!("a joint plate with rules")
        };
        let lengths = [hole_diameter, edge_distance, pitch, gauge, end_clearance].map(|e| e.as_ref());
        assert_eq!(lengths, want, "{set:?}");
        assert_eq!((rules.snapshot.set, rules.bolt_grade, rules.steel, rules.edge_cut), (set, grade, steel, cut));
    }
    let company = |bolt: &str| {
        let (s, members) = joint_plate_k("SHS 100x100x5");
        let mut p = joint_plate_args(&s, &members);
        p["lines"] = json!("one");
        let shop =
            json!({"name": "Shop", "base": "aisc", "edge_factor": 1, "pitch_factor": 1, "bolts": ["3/4 in"], "thicknesses": [], "punching": true});
        p["rules"] = json!({"set": "aisc", "bolt": bolt, "company": shop});
        (s, p)
    };
    let (mut s, p) = company("3/4 in");
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    assert_eq!(joint_plate_bodies(&s, id).len(), 1);
    let (mut s, p) = company("M20");
    let e = s.execute("frame.joint_plate", &p).unwrap_err().to_string();
    assert!(e.contains("bolt M20 isn't one of Shop's bolt sizes (3/4 in); pick one of them"), "{e}");
}

/// A grade, steel or bolt from another set, an inch setscrew (ruling 11), a company bolt its base
/// doesn't take and an edge cutting that isn't one are refused by name, by the command and by its
/// check of the same parameters, and change nothing.
#[test]
fn joint_plate_rules_refuse_values_from_another_set() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let mut good = joint_plate_args(&s, &members);
    good["lines"] = json!("one");
    let with = |rules: Value, setscrew: bool| {
        let mut p = good.clone();
        p["rules"] = rules;
        if setscrew {
            p["fixing"] = json!("setscrew");
        }
        p
    };
    let shop = json!({"name": "Shop", "base": "aisc", "edge_factor": 1, "pitch_factor": 1, "bolts": ["M14"], "thicknesses": [], "punching": true});
    let inch_shop =
        json!({"name": "Inch Shop", "base": "aisc", "edge_factor": 1, "pitch_factor": 1, "bolts": ["3/4 in"], "thicknesses": [], "punching": true});
    let cases = [
        (
            "`rules.bolt_grade` 8.8 belongs to the Eurocode rule set, not AISC: one of a307, a325, a490",
            with(json!({"set": "aisc", "bolt": "M20", "bolt_grade": "8.8"}), false),
        ),
        (
            "`rules.steel` a847 belongs to the AISC rule set, not AS: one of c250l0, c350l0, c450l0",
            with(json!({"set": "as", "bolt": "M20", "steel": "a847"}), false),
        ),
        ("unknown bolt `M14` in `rules.bolt`: the AISC rule set takes M12, M16, M20", with(json!({"set": "aisc", "bolt": "M14"}), false)),
        ("unknown bolt `3/4 in` in `rules.bolt`: the Eurocode rule set takes M12, M14", with(json!({"set": "eurocode", "bolt": "3/4 in"}), false)),
        (
            "`rules.bolt` 3/4 in: a setscrew takes a metric bolt: one of M12, M16, M20, M22, M24, M27, M30, M36",
            with(json!({"set": "aisc", "bolt": "3/4 in"}), true),
        ),
        (
            "`rules.bolt` 3/4 in: a setscrew takes a metric bolt, and company set Inch Shop allows none",
            with(json!({"set": "aisc", "bolt": "3/4 in", "company": inch_shop}), true),
        ),
        (r#"1-1/2 in, not \"M14\""#, with(json!({"set": "aisc", "bolt": "M20", "company": shop}), false)),
        ("`lasered`", with(json!({"set": "as", "bolt": "M20", "edge_cut": "lasered"}), false)),
    ];
    for (name, p) in cases {
        let (before, steps) = (s.doc.to_json(), s.undo.len());
        for (command, params) in [("frame.joint_plate", p.clone()), ("frame.joint_plate.check", json!({ "params": p }))] {
            let r = s.execute(command, &params);
            assert!(matches!(&r, Err(crate::EngineError::BadParams { .. })) && format!("{r:?}").contains(name), "{command} {name}: {r:?}");
            assert_eq!((s.doc.to_json(), s.undo.len()), (before.clone(), steps), "{command} {name}");
        }
    }
}

/// The K joint's plate with one hole line, `fixing`, and `extra`'s keys set over it.
fn joint_plate_fixing(s: &Session, members: &[String], fixing: &str, extra: Value) -> Value {
    let mut p = joint_plate_args(s, members);
    p["lines"] = json!("one");
    p["fixing"] = json!(fixing);
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

/// Each fixing makes a plate: a bolt, rivet or setscrew cuts the members, which the reply lists
/// as changed (a plug weld cuts none), and `.check`, of the parameters and of the plate made,
/// lists the fixing's own check under Eurocode.
#[test]
fn joint_plate_fixings_make_and_check() {
    let spacings = json!({"edge_distance": "35", "pitch": "65", "gauge": "55", "end_clearance": "35"});
    let with = |extra: Value| {
        let mut v = spacings.clone();
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let cases = [
        ("bolt", json!({"rules": {"set": "eurocode", "bolt": "M20"}}), Some("hole 22 mm = M20 + 2 mm")),
        (
            "rivet",
            with(json!({"hole_diameter": "11", "rules": {"set": "eurocode"}})),
            Some("rivet hole 11 mm: from the rivet maker's data, not checked"),
        ),
        (
            "setscrew",
            json!({"rules": {"set": "eurocode", "bolt": "M20", "steel": "s235"}}),
            Some("no confirmed Table 5.10 value for 8.8 in S235: check by hand"),
        ),
        ("setscrew", json!({"thread": "M12", "hole_diameter": "14"}), None),
        ("plug_weld", json!({"hole_diameter": "20", "rules": {"set": "eurocode"}}), Some("no rule-set limits for plug welds")),
    ];
    for (fixing, extra, check) in cases {
        let (mut s, members) = joint_plate_k("SHS 100x100x5");
        let p = joint_plate_fixing(&s, &members, fixing, extra);
        let texts = |r: &Value| r["checks"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let r = run(&mut s, "frame.joint_plate.check", json!({ "params": p }));
        assert!(check.is_none_or(|c| texts(&r).iter().any(|t| t == c)), "{fixing}: {r}");
        let made = run(&mut s, "frame.joint_plate", p);
        let id = made["feature"].as_u64().unwrap();
        assert_eq!(joint_plate_bodies(&s, id).len(), 1, "{fixing}: {made}");
        let mut changed: Vec<String> = made["changed_bodies"].as_array().unwrap().iter().map(|b| b.as_str().unwrap().to_string()).collect();
        changed.sort();
        let mut want = if fixing == "plug_weld" { Vec::new() } else { members.clone() };
        want.sort();
        assert_eq!(changed, want, "{fixing}: {made}");
        let r = run(&mut s, "frame.joint_plate.check", json!({ "feature": id }));
        assert!(check.is_none_or(|c| texts(&r).iter().any(|t| t == c)), "{fixing}: {r}");
        let Some(solidcraft_doc::FeatureKind::FrameJointPlate { fixing: stored, .. }) = s.doc.feature(id).map(|f| &f.kind) else {
            panic!("a joint plate")
        };
        assert_eq!(serde_json::to_value(stored).unwrap(), json!(fixing));
    }
}

/// Opens `fixture`, saved with its model by a build that drilled a bolted Joint Plate's plate
/// alone: `Chord` (−500,0)→(500,0) and `Brace` (0,0)→(300,300) on XY in SHS 100×100×5 with Auto
/// corners, and a Joint Plate on the chord's top face (z = 50) joining them, reach 260, t 10, one
/// hole line, the rest default. This build bolts through the members too: the design is shown as
/// saved at first, members whole, the rebuild beside the window says the members came out
/// differently and keeps them as saved, and Undo shows them drilled, as built here (#21885).
fn opens_a_bolted_joint_plate_saved_with_whole_members(fixture: &str) {
    let (mut fresh, members) = joint_plate_members(
        Session::default(),
        &[("Chord", "SHS 100x100x5", &[[[-500, 0], [500, 0]]]), ("Braces", "SHS 100x100x5", &[[[0, 0], [300, 300]]])],
    );
    let volume = |s: &Session, name: &str| s.model.state().body(name).unwrap().mesh().measure().volume;
    let whole = [volume(&fresh, &members[0]), volume(&fresh, &members[1])];
    let mut p = joint_plate_args(&fresh, &members);
    p["lines"] = json!("one");
    run(&mut fresh, "frame.joint_plate", p);
    let drilled = [volume(&fresh, &members[0]), volume(&fresh, &members[1])];
    assert!(drilled[0] < whole[0] - 1000. && drilled[1] < whole[1] - 1000., "bored here: {whole:?} → {drilled:?}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let members_of = |s: &Session| [volume(s, "Chord"), volume(s, "Brace")];
    let near = |got: [f64; 2], want: [f64; 2]| got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-6);
    assert!(near(members_of(&opened), whole), "shown as saved at first, whole: {:?}", members_of(&opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Chord came out differently") && said.contains("Brace came out differently"), "{said}");
    assert!(said.contains("Undo shows the rebuilt one"), "{said}");
    assert!(near(members_of(&opened), whole), "kept as saved: {:?}", members_of(&opened));
    run(&mut opened, "edit.undo", json!({}));
    assert!(near(members_of(&opened), drilled), "drilled: {:?} vs {drilled:?}", members_of(&opened));
    // The plate's holes are where this build lays them out.
    assert_eq!(plate_holes(&opened, "Joint plate"), plate_holes(&fresh, "Joint plate"));
}

/// `joint-plate-bolted-stage-7b.sc`, written by the CLI of a build of stage 7b (#31998), which
/// numbers its kernel results as this version does: the final stage's layout moves the plate's
/// holes, so its salt has the plate evaluated again on open, the rebuild says so, and Undo shows
/// the holes where this build lays them out (#21885).
#[test]
fn a_joint_plate_saved_by_stage_7b_gets_this_layouts_holes() {
    let (mut fresh, members) = joint_plate_members(
        Session::default(),
        &[("Chord", "SHS 100x100x5", &[[[-500, 0], [500, 0]]]), ("Braces", "SHS 100x100x5", &[[[0, 0], [300, 300]]])],
    );
    let mut p = joint_plate_args(&fresh, &members);
    p["lines"] = json!("one");
    run(&mut fresh, "frame.joint_plate", p);
    let laid = plate_holes(&fresh, "Joint plate");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/joint-plate-bolted-stage-7b.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let saved = plate_holes(&opened, "Joint plate");
    assert_ne!(saved, laid, "this layout moves the holes");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Joint plate came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert_eq!(plate_holes(&opened, "Joint plate"), saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(plate_holes(&opened, "Joint plate"), laid);
}

/// The (x, y) of each bore through body `name`'s faces (its axis upright, as a plate on the XY
/// chord's top face has them), to 0.01 mm, sorted.
fn plate_holes(s: &Session, name: &str) -> Vec<(i64, i64)> {
    let st = s.model.state();
    let b = st.body(name).unwrap();
    let mut out: Vec<(i64, i64)> = (0..b.body.face_count())
        .filter_map(|f| solidcraft_kernel::exact_cylinder_face(&b.body, f))
        .filter(|c| c.internal)
        .map(|c| ((c.axis_point.x * 100.0).round() as i64, (c.axis_point.y * 100.0).round() as i64))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// `joint-plate-bolted-0.68.0.sc`, written by the 0.68.0 release CLI. That release numbered its
/// kernel results otherwise, so its features are evaluated again whatever their fingerprints.
#[test]
fn a_bolted_joint_plate_saved_by_0_68_0_says_its_members_came_out_differently() {
    opens_a_bolted_joint_plate_saved_with_whole_members("joint-plate-bolted-0.68.0.sc");
}

/// `joint-plate-bolted-before-member-holes.sc`, written by the CLI of a build of main from just
/// before the member holes, which numbers its kernel results as this version does: only the salt
/// in the plate's fingerprint has it evaluated again.
#[test]
fn a_bolted_joint_plate_saved_before_its_member_holes_says_its_members_came_out_differently() {
    opens_a_bolted_joint_plate_saved_with_whole_members("joint-plate-bolted-before-member-holes.sc");
}

/// `joint-plate-bolted-stage-5.sc`, written by the CLI of a build of stage 5 (before the weld
/// runs), which numbers its kernel results as this version does: its saved results have no weld
/// runs. Opened, it is shown as saved; the rebuilt plate, behind Undo, has them (#21885). Stage
/// 6's salt in the plate's fingerprint keeps anything from reusing those saved results.
#[test]
fn a_joint_plate_saved_before_its_weld_runs_gets_them_on_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/joint-plate-bolted-stage-5.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    assert!(opened.model.state().joint_welds.is_empty(), "shown as saved at first, no weld runs");
    let said = opened.settle_recheck(true).join(" ");
    // This stage's layout moves the plate's holes and outline, so the rebuild says the plate came
    // out differently and keeps it as saved, its runs with it; Undo shows the rebuilt plate.
    assert!(said.contains("Joint plate came out differently"), "{said}");
    run(&mut opened, "edit.undo", json!({}));
    let st = opened.model.state();
    assert!(st.joint_welds.iter().any(|w| w.plate == "Joint plate"), "{:?}", st.joint_welds);
}

/// Opens `fixture`, saved by the 0.69.0 release CLI with a bolted Joint Plate on the members
/// `Rail` or `Chord` and `other`, one hole line, whose plate alone it drilled. Opened, `other` is
/// shown whole, as saved, the rebuild says it came out differently and keeps it, and Undo shows it
/// drilled, no feature failing. Gives what each member lost, in holes through both 5 mm walls
/// (`pi` 11² 10, on the display mesh, so a little under), and the plate's warning.
fn opens_a_plate_saved_by_0_69_0(fixture: &str, members: [&str; 2]) -> ([f64; 2], Option<String>) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({ "path": path }));
    let volumes = |s: &Session| members.map(|n| s.model.state().body(n).unwrap().mesh().measure().volume);
    let whole = volumes(&s);
    let said = s.settle_recheck(true).join(" ");
    assert!(members.iter().all(|m| said.contains(&format!("{m} came out differently"))), "{fixture}: {said}");
    assert_eq!(volumes(&s), whole, "{fixture}: kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(errors(&s).is_empty(), "{fixture}: {:?}", errors(&s));
    let drilled = volumes(&s);
    let hole = std::f64::consts::PI * 121.0 * 10.0;
    let plate = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameJointPlate { .. })).unwrap().id;
    let warning = s.model.result(plate).and_then(|r| r.warning.clone());
    ([(whole[0] - drilled[0]) / hole, (whole[1] - drilled[1]) / hole], warning)
}

/// A tee (`Chord` −500…500 on x, `Post` up to y 400) and a corner (`Rail` −500…0 on x, `Leg` up to
/// y 500), SHS 100×100×5, Auto corners, reach 260, t 10: every bolt finds both walls.
#[test]
fn bolted_plates_saved_by_0_69_0_reopen_with_their_members_drilled() {
    for (fixture, members, want) in
        [("joint-plate-tee-0.69.0.sc", ["Chord", "Post"], [6.0, 3.0]), ("joint-plate-corner-0.69.0.sc", ["Rail", "Leg"], [2.0, 2.0])]
    {
        let (holes, warning) = opens_a_plate_saved_by_0_69_0(fixture, members);
        assert!(holes.iter().zip(want).all(|(h, w)| (h / w - 1.0).abs() < 0.01), "{fixture}: {holes:?} holes");
        assert_eq!(warning, None, "{fixture}");
    }
}

/// The corner with `Leg` trimmed on a slant, 250 mm long at the wall under the plate and 150 mm at
/// the far one, which 0.69.0 built: its holes are 107.5 and 167.5 mm along, and the second has no
/// far wall. The plate still
/// builds, the near wall drilled, and its warning names the leg.
#[test]
fn a_bolted_plate_past_a_slanted_end_saved_by_0_69_0_still_builds() {
    let (holes, warning) = opens_a_plate_saved_by_0_69_0("joint-plate-brace-cut-on-a-slant-0.69.0.sc", ["Rail", "Leg"]);
    // The leg: one hole through both walls and one through the near wall and the part of the far
    // wall the slant leaves under it, where this stage's layout, clear of the members' faces,
    // puts it (1.5 holes before it).
    assert!(holes.iter().zip([2.0, 1.7]).all(|(h, w)| (h / w - 1.0).abs() < 0.01), "{holes:?} holes");
    assert_eq!(warning.as_deref(), Some("a hole misses the far wall of `Leg`: check where the member lies under the plate"));
}

/// A bolt hole should find the member's far wall: a brace trimmed on a slant ends 250 mm from the
/// joint at its bottom wall and 350 mm at its top, so a hole between them has a near wall to cut
/// (its faces grow) but no far wall. The plate is made, as before its members were drilled, with
/// a warning naming the brace; a rivet, fastened into the near wall only, is made without one.
#[test]
fn joint_plate_bolt_warns_of_a_missing_far_wall() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let at = 300.0 * std::f64::consts::FRAC_1_SQRT_2;
    let normal = [0.5, 0.5, -std::f64::consts::FRAC_1_SQRT_2];
    run(&mut s, "frame.trim", json!({"members": [members[1]], "to": {"plane": {"origin": [at, at, 0], "normal": normal}}, "end": "end"}));
    let mut p = joint_plate_fixing(&s, &members, "bolt", json!({}));
    p["reach"] = json!(380);
    let warning = |s: &Session, made: &Value| s.model.result(made["feature"].as_u64().unwrap()).and_then(|r| r.warning.clone()).unwrap_or_default();
    let missed = format!("a hole misses the far wall of `{}`", members[1]);
    let made = run(&mut s, "frame.joint_plate", p.clone());
    assert!(warning(&s, &made).contains(&missed), "{:?}", warning(&s, &made));
    run(&mut s, "edit.undo", json!({}));
    p["fixing"] = json!("rivet");
    p["hole_diameter"] = json!("11");
    let made = run(&mut s, "frame.joint_plate", p);
    assert!(!warning(&s, &made).contains(&missed), "{:?}", warning(&s, &made));
}

/// A setscrew's threads go on its own component's members, though another part built alike has
/// bores at the same points.
#[test]
fn joint_plate_setscrew_threads_stay_in_their_component() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "A", "grounded": false}));
    let (mut s, a) = joint_plate_k_in(s, "SHS 100x100x5");
    let p = joint_plate_fixing(&s, &a, "setscrew", json!({"thread": "M12", "hole_diameter": "14"}));
    run(&mut s, "frame.joint_plate", p);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "B", "grounded": false}));
    let (mut s, b) = joint_plate_k_in(s, "SHS 100x100x5");
    let p = joint_plate_fixing(&s, &b, "setscrew", json!({"thread": "M12", "hole_diameter": "14"}));
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    let st = s.model.state();
    let on: Vec<&str> = st.threads.iter().filter(|t| t.feature == id).map(|t| t.body.as_str()).collect();
    assert!(!on.is_empty() && on.iter().all(|t| b.iter().any(|m| m == t)), "{on:?} on {b:?}");
}

/// A setscrew's thread is stored by its own name: "M20x2.5" (M20's coarse pitch spelled out) is
/// stored as M20, the name the dialog lists, so editing the plate keeps it.
#[test]
fn joint_plate_stores_a_setscrews_thread_by_its_name() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let p = joint_plate_fixing(&s, &members, "setscrew", json!({"thread": "M20x2.5", "hole_diameter": "22"}));
    let made = run(&mut s, "frame.joint_plate", p);
    let id = made["feature"].as_u64().unwrap();
    let Some(solidcraft_doc::FeatureKind::FrameJointPlate { thread, .. }) = s.doc.feature(id).map(|f| &f.kind) else { panic!("a joint plate") };
    assert_eq!(thread.as_deref(), Some("M20"));
}

/// Review Focus 4: hostile fixing input from a script is refused by name, by the command and by
/// its check of the same parameters, and changes nothing.
#[test]
fn joint_plate_fixings_refuse_hostile_values() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let ruled = json!({"set": "eurocode", "bolt": "M20"});
    let rivet_rules = json!({"edge_distance": "35", "pitch": "65", "gauge": "55", "end_clearance": "35", "hole_diameter": "11"});
    let rivet = |rules: Value| {
        let mut v = rivet_rules.clone();
        v["rules"] = rules;
        joint_plate_fixing(&s, &members, "rivet", v)
    };
    // (what the refusal names, the parameters, whether it is refused before evaluation)
    let cases = [
        ("`nail`", joint_plate_fixing(&s, &members, "nail", json!({})), true),
        ("\"M999\"", joint_plate_fixing(&s, &members, "setscrew", json!({"thread": "M999", "hole_diameter": "14"})), true),
        ("\"UNC 1/2\"", joint_plate_fixing(&s, &members, "setscrew", json!({"thread": "UNC 1/2", "hole_diameter": "14"})), true),
        ("\"M20x1.5\"", joint_plate_fixing(&s, &members, "setscrew", json!({"thread": "M20x1.5", "hole_diameter": "22"})), true),
        ("`thread` comes from `rules.bolt`", joint_plate_fixing(&s, &members, "setscrew", json!({"thread": "M20", "rules": ruled})), true),
        ("`thread` is for setscrews only", joint_plate_fixing(&s, &members, "bolt", json!({"thread": "M12"})), true),
        ("`thread` is required", joint_plate_fixing(&s, &members, "setscrew", json!({"hole_diameter": "14"})), true),
        ("`hole_diameter` (the plate's clearance hole)", joint_plate_fixing(&s, &members, "setscrew", json!({"thread": "M12"})), true),
        ("`hole_diameter` (the rivet hole) is required", joint_plate_fixing(&s, &members, "rivet", json!({})), true),
        (
            "`hole_diameter` (the plug's diameter) is required",
            joint_plate_fixing(&s, &members, "plug_weld", json!({"rules": {"set": "eurocode"}})),
            true,
        ),
        ("Plate hole diameter: expression", joint_plate_fixing(&s, &members, "rivet", json!({"hole_diameter": "nan"})), true),
        ("`rules.bolt` is for bolts and setscrews", rivet(ruled.clone()), true),
        ("`rules.preset` minimum and typical", rivet(json!({"set": "eurocode", "preset": "typical"})), true),
        (
            "`pitch` is required for a rivet",
            {
                let mut p = rivet(json!({"set": "eurocode"}));
                p.as_object_mut().unwrap().remove("pitch");
                p
            },
            true,
        ),
        ("`s999`", joint_plate_fixing(&s, &members, "bolt", json!({"rules": {"set": "eurocode", "bolt": "M20", "steel": "s999"}})), true),
    ];
    for (name, p, early) in cases {
        let (before, steps) = (s.doc.to_json(), s.undo.len());
        for (command, params) in [("frame.joint_plate", p.clone()), ("frame.joint_plate.check", json!({ "params": p }))] {
            let r = s.execute(command, &params);
            let refused = matches!(&r, Err(crate::EngineError::BadParams { .. })) || (!early && r.is_err());
            let said = r.as_ref().err().map(ToString::to_string).unwrap_or_default();
            assert!(refused && said.contains(name), "{command} {name}: {r:?}");
            assert_eq!((s.doc.to_json(), s.undo.len()), (before.clone(), steps), "{command} {name}");
        }
    }
}

/// The K joint of [`joint_plate_k`] in 100 × 100 bars of Oak: timber (ruling 1). The session and
/// the member bodies, chord first.
fn joint_plate_timber() -> (Session, Vec<String>) {
    let mut s = Session::default();
    let mut members = Vec::new();
    let groups: [(&str, &[[[i32; 2]; 2]]); 2] = [("Chord", &[[[-500, 0], [500, 0]]]), ("Braces", &[[[0, 0], [300, 300]], [[0, 0], [-300, 300]]])];
    for (sketch, lines) in groups {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": sketch}));
        for points in lines {
            run(&mut s, "sketch.line", json!({ "points": points }));
        }
        run(&mut s, "sketch.finish", json!({}));
        let r = run(&mut s, "frame.member", json!({"sketch": sketch, "profile": {"kind": "bar", "width": 100, "height": 100}, "corner": "auto"}));
        members.extend(r["created_bodies"].as_array().unwrap().iter().map(|b| b.as_str().unwrap().to_string()));
    }
    assert_eq!(members.len(), 3, "{members:?}");
    run(&mut s, "material.assign", json!({"bodies": members, "material": "Oak"}));
    (s, members)
}

/// The timber K joint's plate: one hole line, 6 mm wood screws (the default) under the Timber set,
/// pilot 30 deep, plated on both sides, and `extra`'s keys set over it.
fn joint_plate_timber_args(s: &Session, members: &[String], extra: Value) -> Value {
    let mut p = joint_plate_args(s, members);
    for (k, v) in json!({"lines": "one", "sides": "both", "fixing": "wood_screw", "pilot_depth": "30", "rules": {"set": "timber"}})
        .as_object()
        .unwrap()
        .iter()
        .chain(extra.as_object().unwrap())
    {
        p[k] = v.clone();
    }
    p
}

/// The exact volume of the bodies named `names`.
fn exact_volume(s: &Session, names: &[String]) -> f64 {
    let st = s.model.state();
    names.iter().map(|n| solidcraft_kernel::measure_mass(&st.body(n).unwrap().body).unwrap().volume).sum()
}

/// What the members lost to a plate: `before` less their volume now, over one hole's `loss`: a
/// whole number of holes.
fn holes_lost(s: &Session, members: &[String], before: f64, loss: f64) -> f64 {
    let n = (before - exact_volume(s, members)) / loss;
    assert!(n > 0.5 && (n - n.round()).abs() < 1e-6, "{n} holes");
    n
}

/// A Timber plate takes the set's defaults: a 6 mm wood screw in a steel plate, Typical spacings
/// (edge 25, pitch 30, gauge 20, end 90), the ISO 273 plate hole 6.6 and the pilot 0.7 d = 4.2,
/// every member loaded, and 8.8 and S355 recorded with no effect. Both plates are made, and each
/// hole's pilots cut the timber 30 deep from both sides. Then an M16 bolt in one plate: hole
/// d + 1 = 17 through the plate and the whole 100 mm of timber (Typical pitch 100, gauge 80, end
/// 140, so reach 400 to leave room past the end clearance; the edge typed 45, as Typical's 60
/// leaves no room on a 100 mm face), one member's end unloaded.
#[test]
fn joint_plate_takes_timber() {
    use solidcraft_doc::joint_rules::{self, BoltGrade, EdgeGrade, Exc, HoleMaking, Mode, PlateMaterial, Preset, Set, SteelGrade};
    use std::f64::consts::PI;
    // M16 breaks the 100 mm chord's side distance across the grain (4 d = 64): Warn only.
    let use_of = |bolt: &str, plate| joint_rules::Use {
        snapshot: joint_rules::snapshot(Set::Timber).unwrap(),
        mode: if bolt == "M16" { Mode::Warn } else { Mode::Enforce },
        preset: Preset::Typical,
        bolt: bolt.into(),
        bolt_grade: BoltGrade::G8_8,
        exc: Exc::Exc2,
        edge_grade: EdgeGrade::P1,
        holes: HoleMaking::Drilled,
        exposed: true,
        steel: SteelGrade::S355,
        edge_cut: joint_rules::EdgeCut::Sheared,
        plate,
    };
    let cases = [
        (json!({}), "6 mm", PlateMaterial::Steel, ["6.6 mm", "18 mm", "30 mm", "25 mm", "90 mm"], 2, 2.0 * PI * 2.1 * 2.1 * 30.0),
        (
            json!({"fixing": "bolt", "sides": "one", "pilot_depth": null, "reach": 400, "edge_distance": "45",
                "rules": {"set": "timber", "bolt": "M16", "mode": "warn"}}),
            "M16",
            PlateMaterial::Steel,
            ["17 mm", "45", "100 mm", "80 mm", "140 mm"],
            1,
            PI * 8.5 * 8.5 * 100.0,
        ),
    ];
    for (extra, bolt, plate, lengths, plates, loss) in cases {
        let (mut s, members) = joint_plate_timber();
        let before = exact_volume(&s, &members);
        let mut p = joint_plate_timber_args(&s, &members, extra);
        p["joints"][0]["members"][1]["loaded"] = json!(bolt != "M16");
        let made = run(&mut s, "frame.joint_plate", p.clone());
        let id = made["feature"].as_u64().unwrap();
        assert_eq!(joint_plate_bodies(&s, id).len(), plates, "{bolt}: {made}");
        let mut changed: Vec<String> = made["changed_bodies"].as_array().unwrap().iter().map(|b| b.as_str().unwrap().to_string()).collect();
        changed.sort();
        let mut want = members.clone();
        want.sort();
        assert_eq!(changed, want, "{bolt}: the timber keeps its names: {made}");
        holes_lost(&s, &members, before, loss);
        let kind = s.doc.feature(id).unwrap().kind.clone();
        let solidcraft_doc::FeatureKind::FrameJointPlate {
            joints,
            hole_diameter,
            edge_distance,
            pitch,
            gauge,
            end_clearance,
            fixing,
            pilot_depth,
            pilot_diameter,
            rules: Some(rules),
            ..
        } = &kind
        else {
            panic!("a joint plate with rules: {kind:?}")
        };
        assert_eq!([hole_diameter, edge_distance, pitch, gauge, end_clearance].map(|e| e.as_ref()), lengths, "{bolt}");
        let screw = bolt == "6 mm";
        assert_eq!(serde_json::to_value(fixing).unwrap(), json!(if screw { "wood_screw" } else { "bolt" }));
        assert_eq!((pilot_depth.as_ref().map(|e| e.as_ref()), pilot_diameter), (screw.then_some("30"), &None), "{bolt}");
        assert_eq!(joints[0].members.iter().map(|m| m.loaded).collect::<Vec<_>>(), [true, screw, true], "{bolt}");
        assert_eq!(**rules, use_of(bolt, plate), "{bolt}");
        let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert_eq!(reopened.feature(id).unwrap().kind, kind, "{bolt}");
        // `.check` reads the same plate from the parameters and from the feature.
        let texts = |r: &Value| r["checks"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let of_feature = texts(&run(&mut s, "frame.joint_plate.check", json!({ "feature": id })));
        assert!(of_feature.iter().any(|t| t.contains("Timber")), "{bolt}: {of_feature:?}");
        if screw {
            assert!(of_feature.iter().any(|t| t == "pilot 4.2 mm = 0.7 d for 6 mm"), "{of_feature:?}");
        }
    }
}

/// Review Focus 4 and rulings 2, 3 and 5: hostile timber input from a script is refused by name,
/// by the command and by its check of the same parameters, and changes nothing. Each case is a
/// real joint: timber, or the steel K joint where a timber value meets steel.
#[test]
fn joint_plate_timber_refuses_hostile_values() {
    let (mut s, members) = joint_plate_timber();
    let (mut steel, steel_members) = joint_plate_k("SHS 100x100x5");
    let timber = |extra: Value| joint_plate_timber_args(&s, &members, extra);
    let on_steel = |extra: Value| joint_plate_timber_args(&steel, &steel_members, extra);
    let loaded = {
        let mut p = timber(json!({}));
        p["joints"][0]["members"][0]["loaded"] = json!("yes");
        p
    };
    let none = json!({"rules": null, "hole_diameter": "6.6", "pilot_diameter": "4.2"});
    // (on steel, what the refusal names, the parameters with a null key left out, whether it is
    // refused before evaluation)
    let cases = [
        (false, "`rules.bolt`", timber(json!({"rules": {"set": "timber", "bolt": "7 mm"}})), true),
        (false, "unknown wood screw `M16`", timber(json!({"rules": {"set": "timber", "bolt": "M16"}})), true),
        (false, "unknown bolt `6 mm`", timber(json!({"fixing": "bolt", "pilot_depth": null, "rules": {"set": "timber", "bolt": "6 mm"}})), true),
        (false, "loaded", loaded, true),
        (false, "rules.plate", timber(json!({"rules": {"set": "timber", "plate": "oak"}})), true),
        (false, "Pilot Depth", timber(json!({"pilot_depth": "nan"})), true),
        (false, "joint plate sizes must be", timber(json!({"pilot_depth": "-1"})), false),
        (false, "pilots from both sides that would meet", timber(json!({"pilot_depth": "50"})), false),
        (false, "not less than a member's depth", timber(json!({"pilot_depth": "100", "sides": "one"})), false),
        (false, "`pilot_diameter` comes from the screw under the Timber rule set (0.7 d)", timber(json!({"pilot_diameter": "4.2"})), true),
        (false, "`hole_diameter` comes from the wood screw", timber(json!({"hole_diameter": "6.6"})), true),
        (false, "`pilot_depth` is required for a wood screw", timber(json!({"pilot_depth": null})), true),
        (false, "`pilot_diameter` is required for a wood screw without a rule set", timber(json!({"rules": null, "hole_diameter": "6.6"})), true),
        (false, "`pilot_depth` is for wood screws only", timber(json!({"fixing": "bolt", "rules": {"set": "timber", "bolt": "M16"}})), true),
        (false, "the Timber rule set takes wood screws or bolts, not a rivet", timber(json!({"fixing": "rivet", "pilot_depth": null})), true),
        (
            false,
            "a joint plate on timber takes wood screws or bolts",
            timber(json!({"fixing": "rivet", "pilot_depth": null, "rules": null, "hole_diameter": "11"})),
            false,
        ),
        (
            false,
            "the Eurocode rule set is for steel members, not timber",
            timber(json!({"fixing": "bolt", "pilot_depth": null, "rules": {"set": "eurocode", "bolt": "M20"}})),
            false,
        ),
        (false, "a joint plate on timber isn't welded", timber(json!({"weld": {"prep": "bevel_top"}})), false),
        // A plate edge of 60 for M12 leaves no room for a hole on a 100 mm face, even at reach
        // 400: nothing would hold the plate there. (M12, as M16 breaks the chord's side distance
        // across the grain first.)
        (
            false,
            "Can't fit a hole on",
            timber(json!({"fixing": "bolt", "sides": "one", "pilot_depth": null, "reach": 400, "edge_distance": "60",
                "rules": {"set": "timber", "bolt": "M12"}})),
            false,
        ),
        (
            false,
            solidcraft_doc::joint_plate::TIMBER_NEEDS_HOLES,
            timber(json!({"lines": null, "fixing": null, "pilot_depth": null, "rules": null})),
            true,
        ),
        (true, "isn't timber: a wood screw goes into timber", on_steel(none.clone()), false),
        (true, "a wood screw goes into timber: the Eurocode rule set", on_steel(json!({"rules": {"set": "eurocode", "bolt": "M20"}})), true),
        (
            true,
            "the Timber rule set is for timber members, not steel",
            on_steel(json!({"fixing": "bolt", "pilot_depth": null, "rules": {"set": "timber", "bolt": "M16"}})),
            false,
        ),
        (
            true,
            "`rules.plate` plywood is for the Timber rule set",
            on_steel(json!({"fixing": "bolt", "pilot_depth": null, "rules": {"set": "eurocode", "bolt": "M20", "plate": "plywood"}})),
            true,
        ),
    ];
    for (on_steel, name, p, early) in cases {
        let s = if on_steel { &mut steel } else { &mut s };
        let p: Value = p.as_object().unwrap().iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect();
        let (before, steps) = (s.doc.to_json(), s.undo.len());
        for (command, params) in [("frame.joint_plate", p.clone()), ("frame.joint_plate.check", json!({ "params": p }))] {
            let r = s.execute(command, &params);
            // A break the layout finds is refused by the command and listed by `.check` as an error.
            let said = match &r {
                Err(e) => e.to_string(),
                Ok(v) => v["checks"].as_array().into_iter().flatten().filter(|c| c["level"] == "error").map(|c| c["text"].to_string()).collect(),
            };
            let refused = matches!(&r, Err(crate::EngineError::BadParams { .. })) || (!early && !said.is_empty());
            assert!(refused && said.contains(name), "{command} {name}: {r:?}");
            assert_eq!((s.doc.to_json(), s.undo.len()), (before.clone(), steps), "{command} {name}");
        }
    }
}

/// The K joint's plate with one hole line and `weld` (and `extra`'s keys) set over it.
fn joint_plate_weld(s: &Session, members: &[String], weld: Value, extra: Value) -> Value {
    let mut p = joint_plate_fixing(s, members, "bolt", extra);
    p["weld"] = weld;
    p
}

/// The weld settings and hole chamfer a joint plate feature stores.
fn stored_weld(s: &Session, id: u64) -> (solidcraft_doc::joint_plate::Weld, solidcraft_doc::Expr) {
    let Some(solidcraft_doc::FeatureKind::FrameJointPlate { weld, hole_chamfer, .. }) = s.doc.feature(id).map(|f| &f.kind) else {
        panic!("a joint plate")
    };
    (weld.clone(), hole_chamfer.clone())
}

/// What a joint plate's stored weld and hole chamfer work out to with the design's values.
fn weld_sizes(s: &Session, id: u64) -> solidcraft_doc::joint_plate::WeldSizes {
    let (weld, chamfer) = stored_weld(s, id);
    // The leg's default only reads the set: the plates read here have a leg or no rule set.
    weld.sizes(&s.doc.evaluation_values(), &chamfer, solidcraft_doc::joint_rules::Set::None).unwrap()
}

/// Every weld key set is stored as typed and works out in mm and radians (a leg kept with a
/// bevel, which doesn't use it), through a reopen and an edit with the same parameters; a leg
/// left out stays out, following the set's default
/// ([`default_leg`](solidcraft_doc::joint_plate::default_leg)); a bare-number angle is degrees.
#[test]
fn joint_plate_weld_round_trips() {
    use solidcraft_doc::joint_plate::{Finish, Overhang, Prep, Process, Weld, WeldSizes};
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let weld = json!({"prep": "bevel_top", "leg": "5 mm", "angle": "40 deg", "land": 1.5, "top_chamfer": "2 mm", "overhang": "none", "process": "smaw", "finish": "galvanized"});
    let p = joint_plate_weld(&s, &members, weld, json!({"hole_chamfer": "1 mm"}));
    let id = run(&mut s, "frame.joint_plate", p.clone())["feature"].as_u64().unwrap();
    assert_eq!(joint_plate_bodies(&s, id).len(), 1);
    let typed = Weld {
        prep: Prep::BevelTop,
        leg: Some("5 mm".into()),
        angle: "40 deg".into(),
        land: "1.5".into(),
        top_chamfer: "2 mm".into(),
        overhang: Overhang::None,
        process: Process::Smaw,
        finish: Finish::Galvanized,
    };
    assert_eq!(stored_weld(&s, id), (typed, "1 mm".into()));
    let want = WeldSizes {
        prep: Prep::BevelTop,
        leg: Some(5.0),
        angle: 40f64.to_radians(),
        land: 1.5,
        top_chamfer: 2.0,
        hole_chamfer: 1.0,
        overhang: Overhang::None,
        process: Process::Smaw,
        finish: Finish::Galvanized,
        set: solidcraft_doc::joint_rules::Set::None,
    };
    let got = weld_sizes(&s, id);
    assert!(rel(got.angle, want.angle) < 1e-12, "{got:?}");
    assert_eq!(WeldSizes { angle: want.angle, ..got }, want);
    let kind = s.doc.feature(id).unwrap().kind.clone();
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.feature(id).unwrap().kind, kind);
    // Editing the plate with the dialog's parameters keeps them.
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.joint_plate", "params": p}));
    assert_eq!(s.doc.feature(id).unwrap().kind, kind);
    assert_eq!(joint_plate_bodies(&s, id).len(), 1);

    // Each plate on a fresh K joint: a bolted plate's holes go through the members.
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let p = joint_plate_weld(&s, &members, json!({"finish": "galvanized"}), json!({}));
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    assert_eq!(stored_weld(&s, id), (Weld { finish: Finish::Galvanized, ..Weld::default() }, "0 mm".into()));
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let p = joint_plate_args(&s, &members);
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    assert_eq!(stored_weld(&s, id), (Weld::default(), "0 mm".into()));
    assert_eq!(weld_sizes(&s, id).leg(10.0), 6.0);
    // Task 6's dialog may send the angle as a bare number: degrees.
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let p = joint_plate_weld(&s, &members, json!({"prep": "bevel_top", "angle": 40}), json!({}));
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id));
    assert!(rel(weld_sizes(&s, id).angle, 40f64.to_radians()) < 1e-12, "{:?}", weld_sizes(&s, id));
}

/// The weld's lengths are expressions like the plate's others: a top chamfer of `thk / 4` follows
/// the parameter `thk` (the plate's thickness too), and the plate rebuilds with it, losing more.
#[test]
fn joint_plate_weld_sizes_follow_a_parameter() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    run(&mut s, "parameters.add", json!({"name": "thk", "expression": "10", "unit": "mm"}));
    let mut p = joint_plate_weld(&s, &members, json!({"top_chamfer": "thk / 4"}), json!({"hole_chamfer": "thk / 5"}));
    p["thickness"] = json!("thk");
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    assert_eq!(stored_weld(&s, id).0.top_chamfer.as_str(), "thk / 4");
    let volume = |s: &Session| joint_plate_bodies(s, id)[0].1;
    let thin = volume(&s);
    assert_eq!((weld_sizes(&s, id).top_chamfer, weld_sizes(&s, id).hole_chamfer), (2.5, 2.0));
    run(&mut s, "parameters.change", json!({"name": "thk", "expression": "12"}));
    assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id));
    assert_eq!((weld_sizes(&s, id).top_chamfer, weld_sizes(&s, id).hole_chamfer), (3.0, 2.4));
    assert!(volume(&s) > thin, "{} vs {thin}", volume(&s));
    // Halved, the plate rebuilds: the chamfers stay within a third of its thickness.
    run(&mut s, "parameters.change", json!({"name": "thk", "expression": "5"}));
    assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id));
    assert_eq!(joint_plate_bodies(&s, id).len(), 1);
}

/// Review Focus 4: hostile weld input from a script is refused by name, by the command and by
/// its check of the same parameters, before evaluation, and changes nothing (t = 10 mm).
#[test]
fn joint_plate_welds_refuse_hostile_values() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let weld = |w: Value| joint_plate_weld(&s, &members, w, json!({}));
    let bevel = |w: Value| {
        let mut w = w;
        w["prep"] = json!("bevel_top");
        joint_plate_weld(&s, &members, w, json!({}))
    };
    let chamfer = |c: &str, extra: Value| {
        let mut extra = extra;
        extra["hole_chamfer"] = json!(c);
        joint_plate_weld(&s, &members, json!({}), extra)
    };
    let cases = [
        ("`groove`", weld(json!({"prep": "groove"}))),
        ("`sealed`", weld(json!({"overhang": "sealed"}))),
        ("`tig`", weld(json!({"process": "tig"}))),
        ("`chrome`", weld(json!({"finish": "chrome"}))),
        ("`extra`", weld(json!({"extra": 1}))),
        ("`weld`", weld(json!("square"))),
        ("`weld.leg`", weld(json!({"leg": "nan"}))),
        ("`weld.leg`", weld(json!({"leg": "1.5 mm"}))),
        ("`weld.leg` must be 2 mm to the plate's thickness 10 mm, not 11 mm", weld(json!({"leg": "11 mm"}))),
        ("`weld.leg` must be at least 2 mm, not 1.5 mm", bevel(json!({"leg": "1.5 mm"}))),
        ("`weld.leg`", weld(json!({"leg": 0}))),
        ("`weld.land`", bevel(json!({"land": "nan"}))),
        ("`weld.land`", bevel(json!({"land": -1}))),
        ("`weld.land`", bevel(json!({"land": "0.005 mm"}))),
        ("`weld.land`", bevel(json!({"land": "10 mm"}))),
        ("`weld.angle`", bevel(json!({"angle": "90 deg"}))),
        ("`weld.angle`", bevel(json!({"angle": "0 deg"}))),
        ("`weld.angle`", bevel(json!({"angle": -10}))),
        ("`weld.angle`", bevel(json!({"angle": "70.01 deg"}))),
        ("`weld.angle`", bevel(json!({"angle": "nan"}))),
        ("`weld.angle`", bevel(json!({"angle": "5 mm"}))),
        ("`weld.top_chamfer`", weld(json!({"top_chamfer": "3.4 mm"}))),
        ("`weld.top_chamfer`", weld(json!({"top_chamfer": "nan"}))),
        ("`hole_chamfer`", chamfer("3.4 mm", json!({}))),
        ("`hole_chamfer`", chamfer("5.5 mm", json!({"thickness": 20}))),
        ("`hole_chamfer`", chamfer("nan", json!({}))),
        ("`hole_chamfer` is for hole lines", chamfer("1 mm", json!({"lines": "none"}))),
        ("`hole_chamfer` isn't for plug welds", chamfer("1 mm", json!({"fixing": "plug_weld", "hole_diameter": "20"}))),
    ];
    for (name, p) in cases {
        let (before, steps) = (s.doc.to_json(), s.undo.len());
        for (command, params) in [("frame.joint_plate", p.clone()), ("frame.joint_plate.check", json!({ "params": p }))] {
            let r = s.execute(command, &params);
            assert!(matches!(&r, Err(crate::EngineError::BadParams { .. })) && format!("{r:?}").contains(name), "{command} {name}: {r:?}");
            assert_eq!((s.doc.to_json(), s.undo.len()), (before.clone(), steps), "{command} {name}");
        }
    }
    // At the limits it builds: β 70°, land 0, chamfers of t/3, a 2 mm leg, and keys that don't
    // apply to the preparation kept.
    for w in [
        json!({"prep": "bevel_top", "angle": "70 deg", "land": 0, "leg": "30 mm"}),
        json!({"leg": "2 mm", "top_chamfer": "10 mm / 3", "land": "40 mm", "angle": "45 deg"}),
    ] {
        let (mut s, members) = joint_plate_k("SHS 100x100x5");
        let p = joint_plate_weld(&s, &members, w.clone(), json!({"hole_chamfer": "10 mm / 3"}));
        let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
        assert!(s.model.result(id).unwrap().error.is_none(), "{w}: {:?}", s.model.result(id));
    }
}

/// Ruling 11: under Enforce a fillet leg under EN 1993-1-8's minimum (throat 3 mm: 4.29 mm) is
/// refused with the rule's text and the fix, and the check of the same parameters lists it as an
/// error; at the minimum the plate is made.
#[test]
fn enforce_refuses_a_fillet_under_en_minimum() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let mut p = joint_plate_eurocode(&s, &members, "enforce", None);
    p["weld"] = json!({"leg": "4 mm"});
    let (before, steps) = (s.doc.to_json(), s.undo.len());
    let e = s.execute("frame.joint_plate", &p).unwrap_err().to_string();
    let want = "fillet leg 4 mm: throat 2.8 mm is under 3 mm (EN 1993-1-8 4.5.2); make the leg at least 4.29 mm";
    assert!(e.contains(&format!("{want}: edit the plate, or switch to Warn only")), "{e}");
    assert_eq!((s.doc.to_json(), s.undo.len()), (before, steps));
    let r = run(&mut s, "frame.joint_plate.check", json!({ "params": p.clone() }));
    let leg = r["checks"].as_array().unwrap().iter().find(|c| c["text"] == want).unwrap_or_else(|| panic!("{r}"));
    assert_eq!((&leg["level"], &leg["clause"]), (&json!("error"), &json!("EN 1993-1-8 4.5.2")), "{r}");
    p["weld"]["leg"] = json!("4.29 mm");
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    assert_eq!(joint_plate_bodies(&s, id).len(), 1);
}

/// A plate under 2 mm takes its thickness as its leg (the floor is min(2 mm, t)): its default
/// leg makes it, the thickness typed does too, and any other leg is refused saying so, the
/// design unchanged.
#[test]
fn joint_plate_thin_plate_leg_is_its_thickness() {
    let thin = |s: &Session, members: &[String], weld: Value| joint_plate_weld(s, members, weld, json!({"thickness": "1.5 mm"}));
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let p = thin(&s, &members, json!({"leg": "1 mm"}));
    let (before, steps) = (s.doc.to_json(), s.undo.len());
    let e = s.execute("frame.joint_plate", &p).unwrap_err().to_string();
    assert!(e.contains("`weld.leg` must be the plate's thickness 1.5 mm on a plate under 2 mm thick, not 1 mm"), "{e}");
    assert_eq!((s.doc.to_json(), s.undo.len()), (before, steps));
    // Each plate on members of its own: a second plate's holes would meet the first's.
    for weld in [json!({}), json!({"leg": "1.5 mm"})] {
        let (mut s, members) = joint_plate_k("SHS 100x100x5");
        let p = thin(&s, &members, weld);
        let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
        assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id));
    }
}

/// Weld runs follow a body transfer as threads do: moved into a component of its own, the plate's
/// runs stay where they were; moving that component moves the plate and its runs with it.
#[test]
fn joint_plate_weld_runs_follow_a_body_transfer() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let p = joint_plate_weld(&s, &members, json!({}), json!({}));
    run(&mut s, "frame.joint_plate", p);
    let runs = |s: &Session| s.world_state().unwrap().joint_welds.iter().flat_map(|w| w.points.clone()).collect::<Vec<Vec3>>();
    let plate_min = |s: &Session| s.world_state().unwrap().body("Joint plate").unwrap().body.exact_bounds().unwrap().min;
    let (before, plate_before) = (runs(&s), plate_min(&s));
    assert!(!before.is_empty());
    let c = run(&mut s, "component.create", json!({"name": "Plate", "grounded": false}));
    let (to, occurrence) = (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap());
    run(&mut s, "component.move_bodies", json!({"component": to, "bodies": ["Joint plate"]}));
    let moved = |s: &Session, by: Vec3| {
        let after = runs(s);
        assert_eq!(after.len(), before.len());
        assert!(after.iter().zip(&before).all(|(a, b)| a.dist(*b + by) < 1e-6), "runs off by more than {by:?}");
        assert!(plate_min(s).dist(plate_before + by) < 1e-6, "the plate itself moved by {by:?}");
    };
    moved(&s, Vec3::ZERO);
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [30, 20, 10]}));
    moved(&s, Vec3::new(30.0, 20.0, 10.0));
}

/// A plate in a component placed elsewhere, joined by a feature to a body of the root: its weld runs
/// are the root body's then, and stay where the plate was shown, also after reopening the design.
#[test]
fn joint_plate_weld_runs_stay_where_they_are_shown_when_a_join_takes_the_plate_in() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [600, 0, 60], "length": 100, "width": 40, "height": 10, "body_name": "Base"}));
    let (mut s, members) = joint_plate_k_in(s, "SHS 100x100x5");
    let p = joint_plate_weld(&s, &members, json!({}), json!({}));
    run(&mut s, "frame.joint_plate", p);
    let c = run(&mut s, "component.create", json!({"name": "Plate", "grounded": false}));
    run(&mut s, "component.move_bodies", json!({"component": c["component"], "bodies": ["Joint plate"]}));
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "translate": [30, 20, 10]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.capture_position", json!({}));
    let runs = |s: &Session| {
        let st = s.world_state().unwrap();
        (
            st.joint_welds.iter().map(|w| w.plate.clone()).collect::<Vec<_>>(),
            st.joint_welds.iter().flat_map(|w| w.points.clone()).collect::<Vec<Vec3>>(),
        )
    };
    let (_, shown) = runs(&s);
    assert!(!shown.is_empty());
    // From inside the plate (its top at z 70 there) to inside the base.
    let bridge = json!({"corner": [200, 10, 62], "length": 420, "width": 20, "height": 6, "operation": "join", "targets": ["Base", "Joint plate"]});
    run(&mut s, "solid.box", bridge);
    assert!(s.model.state().body("Joint plate").is_none(), "the base took the plate in");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&s, &reopened] {
        let (plates, after) = runs(s);
        assert!(plates.iter().all(|p| p == "Base"), "{plates:?}");
        assert_eq!(after.len(), shown.len());
        assert!(after.iter().zip(&shown).all(|(a, b)| a.dist(*b) < 1e-6), "{after:?}, shown at {shown:?}");
    }
}

/// `.check` lists the weld checks, of the parameters and of the plate made: a galvanized top
/// bevel under Eurocode gets the run lengths, the bevel's note and limits, the flare guide and
/// the vents for each member.
#[test]
fn check_lists_the_weld_checks() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let mut p = joint_plate_eurocode(&s, &members, "enforce", None);
    p["weld"] = json!({"prep": "bevel_top", "finish": "galvanized"});
    let texts = |r: &Value| r["checks"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let planned = texts(&run(&mut s, "frame.joint_plate.check", json!({ "params": p.clone() })));
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    let r = run(&mut s, "frame.joint_plate.check", json!({ "feature": id }));
    assert_eq!(texts(&r), planned);
    let has = |want: &dyn Fn(&str) -> bool, n: usize| assert_eq!(planned.iter().filter(|t| want(t)).count(), n, "{r}");
    has(&|t| t.starts_with("Weld runs: ") && t.contains(" mm of bevel weld where the plate's edge sits on the members"), 1);
    has(&|t| t == "ISO 9692-1 ref 1.9.1 is the nearest reference; a plate laid flat on a tube face isn't in its public part", 1);
    has(&|t| t == "bevel angle 45° is within 35°–60°", 1);
    has(&|t| t.starts_with("flare-bevel weld along "), 3);
    has(&|t| t.starts_with("galvanizing: "), 3);
    let note = r["checks"].as_array().unwrap().iter().find(|c| c["text"].as_str().unwrap().starts_with("ISO 9692-1")).unwrap();
    assert_eq!(note["confidence"], "unconfirmed", "{r}");
}

/// A company set tightening Eurocode: edge × 1.1, pitch × 1.1, M16/M20/M24, 8/10/12 mm plate,
/// no punching.
fn acme_company() -> Value {
    json!({"name": "Acme Fab", "base": "eurocode", "edge_factor": 1.1, "pitch_factor": 1.1, "bolts": ["M16", "M20", "M24"], "thicknesses": [8, 10, 12], "punching": false})
}

/// Ruling 1: the company set comes inline. Its Typical preset follows the tightened minimums
/// (M20: edge 1.2 × 1.1 × 22 = 29.04 → 40, pitch 2.2 × 1.1 × 22 = 53.24 → 70, within 14t of the 5 mm wall), the stored snapshot
/// carries the set through a reopen, and both kinds of check list its restrictions. Under Enforce
/// a bolt outside its list is refused by the command.
#[test]
fn company_rules_make_a_plate_and_check_it() {
    use solidcraft_doc::joint_rules::{self, Company};
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let mut p = joint_plate_eurocode(&s, &members, "enforce", None);
    p["rules"]["company"] = acme_company();
    let id = run(&mut s, "frame.joint_plate", p.clone())["feature"].as_u64().unwrap();
    assert_eq!(joint_plate_bodies(&s, id).len(), 1);
    let kind = s.doc.feature(id).unwrap().kind.clone();
    let solidcraft_doc::FeatureKind::FrameJointPlate { edge_distance, pitch, rules: Some(rules), .. } = &kind else {
        panic!("a joint plate with rules: {kind:?}")
    };
    assert_eq!([edge_distance.as_ref(), pitch.as_ref()], ["40 mm", "70 mm"]);
    let company: Company = serde_json::from_value(acme_company()).unwrap();
    assert_eq!(rules.snapshot, joint_rules::resolve(&company).unwrap());
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.feature(id).unwrap().kind, kind);

    let restrictions = |r: &Value| -> Vec<(String, String)> {
        r["checks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["clause"] == "Acme Fab")
            .map(|c| (c["level"].as_str().unwrap().to_string(), c["text"].as_str().unwrap().to_string()))
            .collect()
    };
    let ok = [
        ("ok".to_string(), "plate thickness 10 mm is one of Acme Fab's thicknesses".to_string()),
        ("ok".to_string(), "bolt M20 is one of Acme Fab's bolt sizes".to_string()),
    ];
    assert_eq!(restrictions(&run(&mut s, "frame.joint_plate.check", json!({"feature": id}))), ok);
    assert_eq!(restrictions(&run(&mut s, "frame.joint_plate.check", json!({"params": p.clone()}))), ok);

    p["rules"]["bolt"] = json!("M12");
    let r = run(&mut s, "frame.joint_plate.check", json!({ "params": p }));
    let bolt = "bolt M12 isn't one of Acme Fab's bolt sizes (M16, M20, M24); pick one of them";
    assert!(restrictions(&r).contains(&("error".to_string(), bolt.to_string())), "{r}");
    let (before, steps) = (s.doc.to_json(), s.undo.len());
    let e = s.execute("frame.joint_plate", &p).unwrap_err().to_string();
    assert!(e.contains(bolt), "{e}");
    assert_eq!((s.doc.to_json(), s.undo.len()), (before, steps));
}

/// Review Focus 3: a script's company set looser than its base, or malformed, is refused by name
/// by the command and its check, and changes nothing.
#[test]
fn company_rules_refuse_looser_values() {
    let (mut s, members) = joint_plate_k("SHS 100x100x5");
    let mut good = joint_plate_eurocode(&s, &members, "enforce", None);
    good["rules"]["company"] = acme_company();
    let with = |change: &dyn Fn(&mut Value)| {
        let mut p = good.clone();
        change(&mut p);
        p
    };
    let cases = [
        ("edge_factor must be 1 to 5, not 0.9", with(&|p| p["rules"]["company"]["edge_factor"] = json!(0.9))),
        ("pitch_factor must be 1 to 5, not 6", with(&|p| p["rules"]["company"]["pitch_factor"] = json!(6))),
        ("`rules.company.edge_factor`", with(&|p| p["rules"]["company"]["edge_factor"] = json!(f64::NAN))),
        ("`rules.company.pitch_factor`", with(&|p| p["rules"]["company"]["pitch_factor"] = json!("NaN"))),
        ("M99", with(&|p| p["rules"]["company"]["bolts"] = json!(["M20", "M99"]))),
        ("thicknesses must be over 0 and at most 1000 mm, not -1", with(&|p| p["rules"]["company"]["thicknesses"] = json!([10, -1]))),
        ("`rules.set` must be the company set's `base`", with(&|p| p["rules"]["set"] = json!("none"))),
        ("base must be eurocode", with(&|p| p["rules"]["company"]["base"] = json!("none"))),
        // Set None with a None base: the company is still validated, never silently dropped.
        (
            "base must be eurocode",
            with(&|p| {
                p["rules"]["set"] = json!("none");
                p["rules"]["company"]["base"] = json!("none");
                p["rules"]["company"]["edge_factor"] = json!(0.9);
            }),
        ),
        ("unknown field `extra`", with(&|p| p["rules"]["company"]["extra"] = json!(1))),
        ("`rules.company.punching` is required", with(&|p| p["rules"]["company"].as_object_mut().unwrap().retain(|k, _| k != "punching"))),
    ];
    for (name, p) in cases {
        let (before, steps) = (s.doc.to_json(), s.undo.len());
        for (command, params) in [("frame.joint_plate", p.clone()), ("frame.joint_plate.check", json!({ "params": p }))] {
            let r = s.execute(command, &params);
            assert!(matches!(&r, Err(crate::EngineError::BadParams { .. })) && format!("{r:?}").contains(name), "{command} {name}: {r:?}");
            assert_eq!((s.doc.to_json(), s.undo.len()), (before.clone(), steps), "{command} {name}");
        }
    }
}

/// Braces meeting 20 mm off the chord: refused at creation, naming the joint.
#[test]
fn joint_plate_refuses_an_offset_joint() {
    let braces: &[[[i32; 2]; 2]] = &[[[0, 20], [300, 320]], [[0, 20], [-300, 320]]];
    let (mut s, members) =
        joint_plate_members(Session::default(), &[("Chord", "SHS 100x100x5", &[[[-500, 0], [500, 0]]]), ("Braces", "SHS 100x100x5", braces)]);
    let before = s.doc.to_json();
    let e = s.execute("frame.joint_plate", &joint_plate_args(&s, &members)).unwrap_err().to_string();
    assert!(e.contains("joint of ") && e.contains(" doesn't meet at one point"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// A request whose second joint is refused after the first joint's face is captured changes
/// nothing: not the design, not the part's move still pending.
#[test]
fn joint_plate_refused_at_a_later_joint_changes_nothing() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Truss", "grounded": false}))["component"].as_u64().unwrap();
    let (mut s, members) = joint_plate_k_in(s, "SHS 100x100x5");
    let occurrence = s.doc.occurrence_of(part).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "capture": false, "translate": [0, 5, 0]}));
    assert!(s.pending_moves.contains_key(&occurrence));
    let good = joint_plate_args(&s, &members);
    let mut second = good["joints"][0].clone();
    second["members"][2] = json!({"body": "No such body"});
    let mut p = good.clone();
    p["joints"] = json!([good["joints"][0].clone(), second]);
    let (before, pending) = (s.doc.to_json(), s.pending_moves.clone());
    let r = s.execute("frame.joint_plate", &p);
    assert!(matches!(r, Err(crate::EngineError::BadParams { .. })), "{r:?}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.pending_moves, pending);
    // The first joint alone captures the part's position: the refusal undid that.
    run(&mut s, "frame.joint_plate", good);
    assert!(!s.pending_moves.contains_key(&occurrence));
}

/// A copied part's joint plate takes the copy's members and face, and builds the same bodies.
#[test]
fn joint_plate_component_copy_keeps_its_joints() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Truss", "grounded": false}))["component"].as_u64().unwrap();
    let (mut s, members) = joint_plate_k_in(s, "SHS 80x80x5");
    let p = joint_plate_args(&s, &members);
    let id = run(&mut s, "frame.joint_plate", p)["feature"].as_u64().unwrap();
    let built = joint_plate_bodies(&s, id);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copied = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 2000, 0]}))["component"].as_u64().unwrap();
    let f = s.doc.features.iter().find(|f| f.component == copied && matches!(f.kind, solidcraft_doc::FeatureKind::FrameJointPlate { .. })).unwrap();
    let solidcraft_doc::FeatureKind::FrameJointPlate { joints, .. } = &f.kind else { panic!("a joint plate") };
    for m in &joints[0].members {
        assert_eq!(s.doc.feature(m.member.feature.0).unwrap().component, copied, "{m:?}");
    }
    let anchor = crate::cmd::sketch::face::anchor(&joints[0].plane).unwrap();
    assert_eq!(anchor.component, copied);
    assert!(s.model.result(f.id).unwrap().error.is_none(), "{:?}", s.model.result(f.id));
    // The copy's bodies under the copy's names, the same sizes.
    let names = ["Joint plate (2)", "Joint plate packer 1 (2)", "Joint plate packer 2 (2)"];
    let want: Vec<(String, f64)> = names.iter().zip(&built).map(|(n, b)| (n.to_string(), b.1)).collect();
    assert_same_bodies(&joint_plate_bodies(&s, f.id), &want);
}

// Mounting and bolted end plates (#7485).
fn plate_post() -> Session {
    plate_post_in(Session::default())
}

fn plate_post_in(mut s: Session) -> Session {
    run(&mut s, "parameters.add", json!({"name":"PostHeight","expression":"300 mm"}));
    run(&mut s, "sketch.create", json!({"plane":"XZ","name":"PostPath"}));
    run(&mut s, "sketch.line", json!({"points":[[200,0],[200,"-PostHeight"]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "frame.member",
        json!({"sketch":"PostPath","profile":{"kind":"rect_tube","width":40,"height":40,"wall":3,"outer_radius":0},"body_name":"Post","name":"MemberFeature"}),
    );
    s
}

/// A point on the material of the cap, including a hollow cap whose centroid is in its bore.
fn plate_pick(s: &Session, body: &str, high: bool) -> Value {
    let state = s.world_state().unwrap();
    let body = state.body(body).unwrap();
    let face =
        body.body.faces(0.001).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z * if high { 1. } else { -1. } > 0.999)).unwrap();
    let mesh = body.mesh();
    let (triangle, _) = mesh.triangles.iter().zip(&mesh.tri_face).find(|(_, index)| **index as usize == face.index).unwrap();
    let [a, b, c] = mesh.tri(triangle).unwrap();
    json!({"face":(a+b+c)/3.,"body":body.name,"index":face.index})
}

fn rectangular_plate(s: &Session, high: bool) -> Value {
    let mut p = plate_pick(s, "Post", high);
    p["width"] = json!(100);
    p["height"] = json!(80);
    p["thickness"] = json!(8);
    p["body_name"] = json!(if high { "EndPlate" } else { "BasePlate" });
    p
}

#[test]
fn mounting_plates_are_centred_on_hollow_member_ends_and_leave_the_member_alone() {
    let mut s = plate_post();
    let before = bodies(&mut s)[0].clone();
    let mut p = rectangular_plate(&s, true);
    p["holes"] = json!({"pattern":"rectangle","diameter":10,"pitch_x":70,"pitch_y":50});
    run(&mut s, "frame.plate", p);
    let p = rectangular_plate(&s, false);
    run(&mut s, "frame.plate", p);
    let bs = bodies(&mut s);
    let post = bs.iter().find(|b| b.0 == "Post").unwrap();
    assert_eq!(post, &before, "plate holes never cut the supporting member");
    let top = bs.iter().find(|b| b.0 == "EndPlate").unwrap();
    assert!(near3(top.2, [150., -40., 300.]) && near3(top.3, [250., 40., 308.]), "{top:?}");
    assert!(rel(top.1, (100. * 80. - 4. * PI * 25.) * 8.) < MEASURED, "{top:?}");
    let bottom = bs.iter().find(|b| b.0 == "BasePlate").unwrap();
    assert!(near3(bottom.2, [150., -40., -8.]) && near3(bottom.3, [250., 40., 0.]), "{bottom:?}");
}

#[test]
fn round_bolted_end_plate_has_the_analytic_volume() {
    let mut s = plate_post();
    let mut p = plate_pick(&s, "Post", true);
    p.as_object_mut().unwrap().extend(json!({"shape":"round","diameter":120,"thickness":8,"body_name":"Flange","holes":{"pattern":"circle","diameter":10,"pitch_diameter":90,"count":6,"angle":"15 deg"}}).as_object().unwrap().clone());
    run(&mut s, "frame.plate", p);
    let flange = bodies(&mut s).into_iter().find(|b| b.0 == "Flange").unwrap();
    assert!(near3(flange.2, [140., -60., 300.]) && near3(flange.3, [260., 60., 308.]), "{flange:?}");
    assert!(rel(flange.1, PI * (3600. - 6. * 25.) * 8.) < MEASURED, "{flange:?}");
}

#[test]
fn plates_follow_frame_edits_and_renames_and_survive_undo_and_reopen() {
    let mut s = plate_post();
    let p = rectangular_plate(&s, true);
    run(&mut s, "frame.plate", p);
    run(&mut s, "parameters.change", json!({"name":"PostHeight","expression":"450 mm"}));
    run(&mut s, "body.rename", json!({"body":"Post","name":"Upright"}));
    let plate = bodies(&mut s).into_iter().find(|b| b.0 == "EndPlate").unwrap();
    assert!(near3(plate.2, [150., -40., 450.]) && near3(plate.3, [250., 40., 458.]), "{plate:?}");
    let json = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&json).unwrap());
    let after = bodies(&mut reopened).into_iter().find(|b| b.0 == "EndPlate").unwrap();
    assert_eq!(after.0, plate.0);
    assert!(rel(after.1, plate.1) < 1e-9 && near3(after.2, plate.2) && near3(after.3, plate.3) && near3(after.4, plate.4));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    let old = bodies(&mut s).into_iter().find(|b| b.0 == "EndPlate").unwrap();
    assert!((old.2[2] - 300.).abs() < 1e-6);
    run(&mut s, "edit.redo", json!({}));
    assert!(bodies(&mut s).iter().any(|b| b.0 == "EndPlate" && (b.2[2] - 450.).abs() < 1e-6));
}

#[test]
fn plate_offsets_and_rotation_are_in_the_support_face_frame() {
    let mut s = plate_post();
    let mut p = rectangular_plate(&s, true);
    p["offset"] = json!(2);
    p["x_offset"] = json!(10);
    p["y_offset"] = json!(20);
    p["angle"] = json!("90 deg");
    run(&mut s, "frame.plate", p);
    let plate = bodies(&mut s).into_iter().find(|b| b.0 == "EndPlate").unwrap();
    // The selected face's canonical frame is X/Y; offsets apply before the plate turns.
    assert!(near3(plate.2, [170., -30., 302.]) && near3(plate.3, [250., 70., 310.]), "{plate:?}");
}

#[test]
fn invalid_plates_and_hole_patterns_leave_the_design_unchanged() {
    let mut s = plate_post();
    let valid = rectangular_plate(&s, true);
    for patch in [
        json!({"thickness":0}),
        json!({"width":-1}),
        json!({"angle":1e20}),
        json!({"offset":1e20}),
        json!({"diameter":100}),
        json!({"shape":"round"}),
        json!({"index":99999}),
        json!({"path":[999]}),
        json!({"holes":{"pattern":"circle","diameter":10,"pitch_diameter":50,"count":129}}),
        json!({"holes":{"pattern":"circle","diameter":10,"pitch_diameter":50,"count":0}}),
        json!({"holes":{"pattern":"rectangle","diameter":10,"pitch_x":90,"pitch_y":50}}),
        json!({"holes":{"pattern":"rectangle","diameter":10,"pitch_x":5,"pitch_y":50}}),
        json!({"holes":{"pattern":"rectangle","diameter":10,"pitch_x":70,"pitch_y":50,"typo":3}}),
    ] {
        let mut p = valid.clone();
        p.as_object_mut().unwrap().extend(patch.as_object().unwrap().clone());
        let before = s.doc.to_json();
        assert!(s.execute("frame.plate", &p).is_err(), "refuse {p}");
        assert_eq!(s.doc.to_json(), before, "failed plate is atomic: {p}");
    }
}

#[test]
fn losing_the_support_face_never_attaches_a_plate_to_a_nearby_body() {
    let mut s = plate_post();
    let p = rectangular_plate(&s, true);
    let id = run(&mut s, "frame.plate", p)["feature"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner":[180,-20,0],"length":40,"width":40,"height":300,"body_name":"Replacement"}));
    run(&mut s, "timeline.delete", json!({"features":["MemberFeature"]}));
    assert!(s.model.result(id).unwrap().error.is_some());
    assert!(s.model.state().body("EndPlate").is_none());
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.state().body("EndPlate").is_none());
}

#[test]
fn plates_in_a_moved_component_keep_their_attachment_and_copy_independently() {
    let mut s = Session::default();
    let comp = run(&mut s, "component.create", json!({"name":"Bracket","grounded":false}))["component"].as_u64().unwrap();
    s = plate_post_in(s);
    let occurrence = s.doc.occurrence_of(comp).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[100,200,300],"capture":true}));
    let mut p = plate_pick(&s, "Post", true);
    p.as_object_mut().unwrap().extend(json!({"width":100,"height":80,"thickness":8,"body_name":"Pad"}).as_object().unwrap().clone());
    run(&mut s, "frame.plate", p);
    let pad = bodies(&mut s).into_iter().find(|b| b.0 == "Pad").unwrap();
    assert!(near3(pad.2, [250., 160., 600.]) && near3(pad.3, [350., 240., 608.]), "{pad:?}");
    run(&mut s, "component.activate", json!({"component":"root"}));
    let copied = run(&mut s, "component.paste_new", json!({"component":comp,"translate":[500,0,0]}));
    let state = s.model.state();
    let copy = state.body("Pad (2)").unwrap();
    let original = state.body("Pad").unwrap();
    assert_ne!(copy.feature, original.feature);
    let feature = s.doc.feature(copy.feature).unwrap();
    let solidcraft_doc::FeatureKind::FramePlate { plane, member, .. } = &feature.kind else { panic!("copied plate") };
    let anchor = solidcraft_doc::face_anchor::plane_face_anchor(plane).unwrap();
    assert_eq!(anchor.target.body, "Post (2)");
    assert_eq!(anchor.component, copied["component"].as_u64().unwrap());
    assert_eq!(member.as_ref().unwrap().feature.0, anchor.target.origin_feature);
    assert!(matches!(s.doc.feature(anchor.target.origin_feature).unwrap().kind, solidcraft_doc::FeatureKind::FrameMember { .. }));
    let width = s.doc.feature(original.feature).unwrap().param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name":width,"expression":"140 mm"}));
    let state = s.model.state();
    let original = state.body("Pad").unwrap().mesh().bounds();
    let copied_bounds = state.body("Pad (2)").unwrap().mesh().bounds();
    assert!((original.max.x - original.min.x - 140.).abs() < 1e-6);
    assert!((copied_bounds.max.x - copied_bounds.min.x - 100.).abs() < 1e-6);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.state().body("Pad (2)").is_some());
}

#[test]
fn a_root_plate_follows_later_rotation_and_translation_of_its_support_occurrence() {
    let mut s = Session::default();
    let comp = run(&mut s, "component.create", json!({"name":"PostPart","grounded":false}))["component"].as_u64().unwrap();
    s = plate_post_in(s);
    let occurrence = s.doc.occurrence_of(comp).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[100,200,300],"capture":true}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let p = rectangular_plate(&s, true);
    run(&mut s, "frame.plate", p);
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence":occurrence,"space":"world","axis":[0,0,1],"angle":"90 deg","translate":[10,20,30],"capture":true}),
    );
    let plate = bodies(&mut s).into_iter().find(|b| b.0 == "EndPlate").unwrap();
    assert!(near3(plate.2, [-230., 270., 630.]) && near3(plate.3, [-150., 370., 638.]), "{plate:?}");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let after = bodies(&mut reopened).into_iter().find(|b| b.0 == "EndPlate").unwrap();
    assert!(near3(after.2, plate.2) && near3(after.3, plate.3));
}

#[test]
fn plate_dimensions_are_parameter_expressions_and_bare_lengths_use_design_units() {
    let mut s = plate_post();
    run(&mut s, "parameters.add", json!({"name":"PlateWidth","expression":"100 mm"}));
    let mut p = rectangular_plate(&s, true);
    p["width"] = json!("PlateWidth");
    run(&mut s, "frame.plate", p);
    run(&mut s, "parameters.change", json!({"name":"PlateWidth","expression":"140 mm"}));
    let plate = bodies(&mut s).into_iter().find(|b| b.0 == "EndPlate").unwrap();
    assert!(near3(plate.2, [130., -40., 300.]) && near3(plate.3, [270., 40., 308.]), "{plate:?}");
    let mut s = plate_post();
    s.doc_mut().units = "cm".into();
    let mut p = rectangular_plate(&s, true);
    p["width"] = json!(10);
    p["height"] = json!(8);
    p["thickness"] = json!(0.8);
    run(&mut s, "frame.plate", p);
    let plate = bodies(&mut s).into_iter().find(|b| b.0 == "EndPlate").unwrap();
    assert!(near3(plate.2, [150., -40., 300.]) && near3(plate.3, [250., 40., 308.]), "{plate:?}");
}

#[test]
fn a_reused_name_in_the_same_frame_feature_does_not_steal_a_plate() {
    let mut s = plate_post();
    let source = s.doc.find_feature("MemberFeature").unwrap().id;
    let old = sketch_lines(&s, "PostPath")[0].0.clone();
    let p = rectangular_plate(&s, true);
    let plate = run(&mut s, "frame.plate", p)["feature"].as_u64().unwrap();
    run(&mut s, "sketch.edit", json!({"sketch":"PostPath"}));
    run(&mut s, "sketch.line", json!({"points":[[400,0],[400,"-PostHeight"]]}));
    run(&mut s, "sketch.finish", json!({}));
    let new = sketch_lines(&s, "PostPath").into_iter().find(|line| line.0 != old).unwrap().0;
    let names = serde_json::Map::from_iter([(old, json!("Other")), (new, json!("Post"))]);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":source,"command":"frame.member","params":{"sketch":"PostPath","profile":{"kind":"rect_tube","width":40,"height":40,"wall":3,"outer_radius":0},"body_name":"Post","names":names}}),
    );
    assert!(s.model.result(plate).unwrap().error.is_some(), "the original line lost its body name; do not attach to the other line");
    assert!(s.model.state().body("EndPlate").is_none());
}

#[test]
fn a_plate_can_attach_to_a_member_from_a_line_added_after_the_member_feature() {
    let mut s = plate_post();
    run(&mut s, "sketch.edit", json!({"sketch":"PostPath"}));
    run(&mut s, "sketch.line", json!({"points":[[400,0],[400,"-PostHeight"]]}));
    run(&mut s, "sketch.finish", json!({}));
    let mut p = plate_pick(&s, "Post (2)", true);
    p.as_object_mut().unwrap().extend(json!({"width":100,"height":80,"thickness":8,"body_name":"New end plate"}).as_object().unwrap().clone());
    let id = run(&mut s, "frame.plate", p)["feature"].as_u64().unwrap();
    let solidcraft_doc::FeatureKind::FramePlate { member: Some(member), .. } = &s.doc.feature(id).unwrap().kind else { panic!("plate member") };
    let solidcraft_doc::FeatureKind::FrameMember { names, .. } = &s.doc.feature(member.feature.0).unwrap().kind else { panic!("member") };
    assert_eq!(names.get(&member.line).unwrap(), "Post (2)");
    let plate = bodies(&mut s).into_iter().find(|b| b.0 == "New end plate").unwrap();
    assert!(near3(plate.2, [350., -40., 300.]) && near3(plate.3, [450., 40., 308.]), "{plate:?}");
}

#[test]
fn saved_plate_planes_cannot_silently_ignore_a_wrapped_offset() {
    let mut s = plate_post();
    let p = rectangular_plate(&s, true);
    let id = run(&mut s, "frame.plate", p)["feature"].as_u64().unwrap();
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let feature = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"].as_u64() == Some(id)).unwrap();
    let plane = feature["plane"].take();
    feature["plane"] = json!({"type":"offset","base":plane,"distance":"10 mm"});
    let reopened = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert!(reopened.model.result(id).unwrap().error.as_deref().unwrap().contains("direct persistent planar face"));
    assert!(reopened.model.state().body("EndPlate").is_none());
}

/// #27426: a mounting plate on a flat face of a patterned (or re-patterned) copy of a frame
/// member succeeds instead of failing with `plate support is no longer the selected frame member`,
/// follows edits to the pattern, survives save/reopen, and fails cleanly if the copy disappears.
#[test]
fn a_mounting_plate_places_on_a_patterned_copy_of_a_frame_member() {
    let mut s = plate_post();
    // Pattern the frame member along +X at 200 mm spacing -> creates "Post (2)" centred at x = 400.
    let pat1 = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 200}))["feature"]
        .as_u64()
        .unwrap();
    // Pattern the copy along +Y at 150 mm spacing -> creates "Post (2) (2)" centred at (400, 150).
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Post (2)"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 150}));

    let member_feature_before = s.doc.find_feature("MemberFeature").unwrap().clone();

    // Mounting plate on the top face of the first patterned copy ("Post (2)").
    let mut p1 = plate_pick(&s, "Post (2)", true);
    p1.as_object_mut().unwrap().extend(json!({"width": 100, "height": 80, "thickness": 8, "body_name": "CopyPlate"}).as_object().unwrap().clone());
    let id1 = run(&mut s, "frame.plate", p1)["feature"].as_u64().unwrap();
    let solidcraft_doc::FeatureKind::FramePlate { member, .. } = &s.doc.feature(id1).unwrap().kind else { panic!("plate feature") };
    assert!(member.is_none(), "patterned copy is not directly owned by the FrameMember feature");
    assert_eq!(
        s.doc.find_feature("MemberFeature").unwrap(),
        &member_feature_before,
        "placing a plate on a patterned copy leaves the source FrameMember untouched"
    );
    let copy_plate = bodies(&mut s).into_iter().find(|b| b.0 == "CopyPlate").unwrap();
    assert!(near3(copy_plate.2, [350., -40., 300.]) && near3(copy_plate.3, [450., 40., 308.]), "{copy_plate:?}");

    // Mounting plate on the top face of the twice-patterned copy ("Post (2) (2)").
    let mut p2 = plate_pick(&s, "Post (2) (2)", true);
    p2.as_object_mut().unwrap().extend(json!({"width": 100, "height": 80, "thickness": 8, "body_name": "CopyPlate2"}).as_object().unwrap().clone());
    let id2 = run(&mut s, "frame.plate", p2)["feature"].as_u64().unwrap();
    let copy_plate2 = bodies(&mut s).into_iter().find(|b| b.0 == "CopyPlate2").unwrap();
    assert!(near3(copy_plate2.2, [350., 110., 300.]) && near3(copy_plate2.3, [450., 190., 308.]), "{copy_plate2:?}");

    // Save/reopen preserves both plates.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let reopened_plate = bodies(&mut reopened).into_iter().find(|b| b.0 == "CopyPlate").unwrap();
    assert!(near3(reopened_plate.2, copy_plate.2) && near3(reopened_plate.3, copy_plate.3));
    let reopened_plate2 = bodies(&mut reopened).into_iter().find(|b| b.0 == "CopyPlate2").unwrap();
    assert!(near3(reopened_plate2.2, copy_plate2.2) && near3(reopened_plate2.3, copy_plate2.3));

    // Deleting the pattern removes the copied support bodies and fails both plates cleanly.
    run(&mut s, "timeline.delete", json!({"features": [pat1]}));
    assert!(s.model.result(id1).unwrap().error.is_some());
    assert!(s.model.result(id2).unwrap().error.is_some());
    assert!(s.model.state().body("CopyPlate").is_none());
    assert!(s.model.state().body("CopyPlate2").is_none());
}

/// The last Frame Member's record of its members' ends ([`solidcraft_doc::ModelState::member_ends`]).
fn member_ends(s: &Session) -> Vec<solidcraft_doc::frame_corners::MemberEnds> {
    let fid = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    s.model.state().member_ends(fid).to_vec()
}

/// A plane end's origin and unit normal; panics on any other finish.
fn plane_of(e: &solidcraft_doc::frame_corners::EndCut) -> ([f64; 3], [f64; 3]) {
    match e {
        solidcraft_doc::frame_corners::EndCut::Plane { origin, normal } => ([origin.x, origin.y, origin.z], [normal.x, normal.y, normal.z]),
        other => panic!("not a plane end: {other:?}"),
    }
}

/// The side of the rectangle (0, 0)-(600, 400) ([`rectangle_frame`]) that body `name` runs along, by its centre of
/// mass, apart from its end records: 0 bottom, 1 right, 2 top, 3 left. A tube's centre lies on its line, near the
/// line's middle, (300, 0), (600, 200), (300, 400) or (0, 200).
fn rectangle_side(s: &mut Session, name: &str) -> usize {
    let c = measured(s, name).4;
    let middles = [[300.0, 0.0], [600.0, 200.0], [300.0, 400.0], [0.0, 200.0]];
    let far = |k: usize| (c[0] - middles[k][0]).det_hypot(c[1] - middles[k][1]);
    (0..4).min_by(|&a, &b| far(a).total_cmp(&far(b))).unwrap()
}

/// Whether `a` and `b` are the same point or vector, to `tol` in each coordinate.
fn close3(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < tol)
}

#[test]
fn a_mitred_rectangle_records_each_end_on_its_corners_bisector() {
    use std::f64::consts::{FRAC_1_SQRT_2 as H, SQRT_2 as R};
    // The rectangle (0, 0)-(600, 400) has four 90° corners. Each mitre plane holds the corner's inner bisector, so its
    // normal is (±1, ±1, 0)/√2, pointing into the member it cuts. A weld gap g sets each plane back g/2 along that
    // normal: with g = 4, the corner plus 2·(±1/√2, ±1/√2) = (±√2, ±√2). Each member's pair, by hand:
    // bottom (0, 0)-(600, 0), right (600, 0)-(600, 400), top (600, 400)-(0, 400), left (0, 400)-(0, 0).
    let normals: [[[f64; 3]; 2]; 4] =
        [[[H, -H, 0.0], [-H, -H, 0.0]], [[H, H, 0.0], [H, -H, 0.0]], [[-H, H, 0.0], [H, H, 0.0]], [[-H, -H, 0.0], [-H, H, 0.0]]];
    let at_0: [[[f64; 3]; 2]; 4] = [
        [[0.0, 0.0, 0.0], [600.0, 0.0, 0.0]],
        [[600.0, 0.0, 0.0], [600.0, 400.0, 0.0]],
        [[600.0, 400.0, 0.0], [0.0, 400.0, 0.0]],
        [[0.0, 400.0, 0.0], [0.0, 0.0, 0.0]],
    ];
    let at_4: [[[f64; 3]; 2]; 4] = [
        [[R, -R, 0.0], [600.0 - R, -R, 0.0]],
        [[600.0 + R, R, 0.0], [600.0 + R, 400.0 - R, 0.0]],
        [[600.0 - R, 400.0 + R, 0.0], [R, 400.0 + R, 0.0]],
        [[-R, 400.0 - R, 0.0], [-R, R, 0.0]],
    ];
    for (gap, origins) in [(0.0, at_0), (4.0, at_4)] {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "gap": gap}));
        let ends = member_ends(&s);
        let names: Vec<String> = bodies(&mut s).into_iter().map(|b| b.0).collect();
        let mut recorded: Vec<String> = ends.iter().map(|e| e.body.clone()).collect();
        recorded.sort();
        let mut want = names.clone();
        want.sort();
        assert_eq!(recorded, want, "one record per body");
        let mut matched = Vec::new();
        for e in &ends {
            let m = rectangle_side(&mut s, &e.body);
            let planes = [plane_of(&e.ends[0]), plane_of(&e.ends[1])];
            let is = |k: usize, (o, n): ([f64; 3], [f64; 3])| close3(o, origins[m][k], 1e-9) && close3(n, normals[m][k], 1e-12);
            // Either end may be the record's start: the rectangle's lines run either way round.
            assert!((is(0, planes[0]) && is(1, planes[1])) || (is(1, planes[0]) && is(0, planes[1])), "gap {gap}, side {m}: {e:?}");
            matched.push(m);
        }
        matched.sort();
        assert_eq!(matched, [0, 1, 2, 3], "gap {gap}: each member once");
    }
}

#[test]
fn a_butted_rectangle_records_square_plane_ends() {
    // Butt: the 600 tubes run out to the 400s' outer faces, planes x = -20 and x = 620 square to their lines; the 400s
    // stop at the 600s' near faces, y = 20 and y = 380, square to theirs. Each normal points into its member.
    let long = [(0, -20.0, [1.0, 0.0, 0.0]), (0, 620.0, [-1.0, 0.0, 0.0])];
    let short = [(1, 20.0, [0.0, 1.0, 0.0]), (1, 380.0, [0.0, -1.0, 0.0])];
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "butt"}));
    let ends = member_ends(&s);
    assert_eq!(ends.len(), 4, "{ends:?}");
    let mut kinds = Vec::new();
    for e in &ends {
        let planes = [plane_of(&e.ends[0]), plane_of(&e.ends[1])];
        let is = |(axis, at, normal): (usize, f64, [f64; 3]), (o, n): ([f64; 3], [f64; 3])| (o[axis] - at).abs() < 1e-9 && close3(n, normal, 1e-12);
        let pair = |w: [(usize, f64, [f64; 3]); 2]| (is(w[0], planes[0]) && is(w[1], planes[1])) || (is(w[1], planes[0]) && is(w[0], planes[1]));
        // The bottom and top are the 600s, the sides the 400s.
        let (kind, want) = if rectangle_side(&mut s, &e.body).is_multiple_of(2) { ("long", long) } else { ("short", short) };
        assert!(pair(want), "{kind}: {e:?}");
        kinds.push(kind);
    }
    kinds.sort_unstable();
    assert_eq!(kinds, ["long", "long", "short", "short"]);
}

#[test]
fn coped_auto_and_none_frames_record_coped_fitted_and_square_ends() {
    use solidcraft_doc::frame_corners::EndCut;
    // A Coped Butt frame: the 600s through, cut by planes; the 400s coped to them at both ends. Auto at 90° (60° to
    // 120° from in line): a butt whose short tube is fitted to the long one. None: every end left square.
    for (p, short) in [
        (json!({"corner": "butt", "coped": true}), Some(EndCut::Coped)),
        (json!({"corner": "auto"}), Some(EndCut::Fitted)),
        (json!({"corner": "none"}), None),
    ] {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        let mut params = json!({"sketch": "Frame", "profile": tube()});
        params.as_object_mut().unwrap().extend(p.as_object().unwrap().clone());
        run(&mut s, "frame.member", params.clone());
        let ends = member_ends(&s);
        assert_eq!(ends.len(), 4, "{params}: {ends:?}");
        // The 600s' ends: planes square to X, x = -20 with normal +X and x = 620 with -X (as the butt above).
        let through = |end: &EndCut| matches!(end, EndCut::Plane { normal, .. } if (normal.x.abs() - 1.0).abs() < 1e-12 && normal.y.abs() < 1e-12);
        let mut kinds = Vec::new();
        for e in &ends {
            // The bottom and top are the 600s, the sides the 400s.
            let long = rectangle_side(&mut s, &e.body).is_multiple_of(2);
            match short {
                None => assert_eq!(e.ends, [EndCut::Square; 2], "{params}: {e:?}"),
                Some(_) if long => {
                    assert!(e.ends.iter().all(through), "{params}: {e:?}");
                    kinds.push("long");
                }
                Some(finish) => {
                    assert_eq!(e.ends, [finish; 2], "{params}: {e:?}");
                    kinds.push("short");
                }
            }
        }
        if short.is_some() {
            kinds.sort_unstable();
            assert_eq!(kinds, ["long", "long", "short", "short"], "{params}");
        }
    }
}

#[test]
fn an_angled_butt_records_the_long_tubes_square_end_and_the_short_one_on_it() {
    // Auto at 20° from in line (30° or less): an angled butt. The long tube is cut square to its own line at the
    // corner, the short one on that same plane, keeping its own side: one plane through the corner, the two normals
    // opposite. The second line runs at 20°: (cos 20°, sin 20°) = (0.9396926207859084, 0.3420201433256687), so its far
    // end is 300 times that. Either tube may be the long one: square to the first line, the normals are ∓X; square
    // to the second, ∓(cos 20°, sin 20°), each pointing into its own tube.
    const C: f64 = 0.939_692_620_785_908_4;
    const S: f64 = 0.342_020_143_325_668_7;
    let (mut s, r) = polyline_frame(json!([[-300, 0], [0, 0], [300.0 * C, 300.0 * S]]), "auto");
    r.unwrap();
    let ends = member_ends(&s);
    assert_eq!(ends.len(), 2, "{ends:?}");
    // (first line's normal, second line's normal), by which line is cut square.
    let cases = [([-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]), ([-C, -S, 0.0], [C, S, 0.0])];
    let mut at_corner = [None, None];
    for e in &ends {
        // The second tube's centre of mass lies above the X axis, the first's on it.
        let second = measured(&mut s, &e.body).4[1] > 1.0;
        let planes: Vec<_> = e.ends.iter().filter(|end| matches!(end, solidcraft_doc::frame_corners::EndCut::Plane { .. })).map(plane_of).collect();
        assert_eq!(planes.len(), 1, "{e:?}: the free end stays square");
        assert!(e.ends.contains(&solidcraft_doc::frame_corners::EndCut::Square), "{e:?}");
        let (o, n) = planes[0];
        assert!(close3(o, [0.0; 3], 1e-9), "{e:?}");
        at_corner[usize::from(second)] = Some(n);
    }
    let [Some(first), Some(second)] = at_corner else { panic!("{ends:?}: one end on each line") };
    assert!(cases.iter().any(|(a, b)| close3(first, *a, 1e-12) && close3(second, *b, 1e-12)), "{first:?} {second:?}");
}

#[test]
fn the_third_member_at_a_point_records_its_fitted_end() {
    use solidcraft_doc::frame_corners::EndCut;
    // As `the_third_member_at_a_point_is_fitted_to_the_first_two`: the two in line stay square, the upright is fitted
    // at its foot and square at its top.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "T"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [300, 0], [600, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[300, 0], [300, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "T", "profile": tube(), "corner": "mitre"}));
    let ends = member_ends(&s);
    assert_eq!(ends.len(), 3, "{ends:?}");
    for e in &ends {
        let up = measured(&mut s, &e.body).4[1] > 1.0;
        let want = if up { [EndCut::Fitted, EndCut::Square] } else { [EndCut::Square; 2] };
        assert_eq!(e.ends, want, "{e:?}");
    }
}

#[test]
fn member_ends_survive_a_saved_model() {
    // A frame with no corners (the kind a saved model is adopted for, since Trim/Extend needs its
    // member records) keeps its record through the saved model.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube()}));
    let before = member_ends(&s);
    assert_eq!(before.len(), 4);
    let saved = s.model.saved(&s.doc).unwrap();
    let adopted = solidcraft_doc::Model::adopt(&s.doc, &saved).unwrap();
    let fid = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. })).unwrap().id;
    assert_eq!(adopted.state().member_ends(fid), before.as_slice());
    // A mitred frame's plane ends are written and read back as they are.
    let mut s = Session::default();
    rectangle_frame(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "mitre"}));
    let mitred = member_ends(&s);
    let json = serde_json::to_value(&mitred).unwrap();
    assert_eq!(serde_json::from_value::<Vec<solidcraft_doc::frame_corners::MemberEnds>>(json).unwrap(), mitred);
}

#[test]
fn a_trim_leaves_the_member_ends_and_puts_its_plane_on_the_member_record() {
    // A bar along X from 0 to 100, extended by Trim/Extend to the plane x = 150: its own build
    // finished both ends square, and the trim's end plane is on its member record.
    let mut s = Session::default();
    let m = members_3d(&mut s, "Bar", &[([0.0, 0.0, 0.0], [100.0, 0.0, 0.0])]);
    let built = member_ends(&s);
    assert_eq!(built.len(), 1);
    assert_eq!(built[0].ends, [solidcraft_doc::frame_corners::EndCut::Square; 2]);
    run(&mut s, "frame.trim", json!({"members": m, "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 0]}}}));
    assert_eq!(member_ends(&s), built);
    let st = s.model.state();
    let record = st.frame_member(&m[0]).unwrap();
    assert!(record.ends[0].is_none(), "the start is untouched");
    let end = record.ends[1].expect("the end is cut in the trim's plane");
    assert!((end.origin.x - 150.0).abs() < 1e-9, "{:?}", end.origin);
    // The normal points out of the member, along +X.
    let n = end.normal();
    assert!((n.x.abs() - 1.0).abs() < 1e-9 && n.x > 0.0, "{n:?}");
}

#[test]
fn an_angled_channel_brace_reaches_the_far_face_at_both_ends_fitted_in_its_frame_or_to_an_earlier_one() {
    // A 2800 x 1000 frame of 150 x 75 channel, webs out, with two parallel braces from its top rail to its bottom one
    // at about 32°: one in the frame's own feature (a T at each end), one in a second feature fitted to the first (Fit
    // Ends), turned half round. Each end is square to its brace, so one side of it trails its line's end by 31.6; it
    // must still reach across the rail's open side to the inside of its web (y 1031.5 and -31.5) at both ends. Only
    // the line's end was reached before: the first brace stopped 12.1 short at the bottom rail, the second (not
    // extended at all) 49.6 short there. With the frame set off its lines by an anchor (on either side), each section's
    // corners are where the anchor puts them, and each brace still reaches the inside of each rail's web: measured as
    // if centred, a trailing corner was missed.
    let cases = [("0", None), ("180", None), ("0", Some("left")), ("0", Some("right")), ("180", Some("left")), ("180", Some("right"))];
    for (angle, anchor) in cases {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [2800, 0]], "ids": ["l1"]}));
        run(&mut s, "sketch.line", json!({"points": [[2800, 1000], [0, 1000]], "ids": ["l3"]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 1000], [0, 0]], "ids": ["l4"]}));
        run(&mut s, "sketch.line", json!({"points": [[150, 1000], [1719.5, 0]], "ids": ["l5"]}));
        run(&mut s, "sketch.line", json!({"points": [[1080.5, 1000], [2650, 0]], "ids": ["l6"]}));
        run(&mut s, "sketch.line", json!({"points": [[780.5, 1000], [2350, 0]], "ids": ["l7"]}));
        run(&mut s, "sketch.finish", json!({}));
        let profile = json!({"kind": "channel", "height": 150, "width": 75, "web": 6, "flange": 9.5, "root_radius": 10});
        let mut frame = json!({"sketch": "S", "profile": profile, "corner": "auto", "coped": true, "fit_ends": true});
        if let Some(a) = anchor {
            frame["anchor"] = json!(a);
        }
        let mut first = frame.clone();
        first["lines"] = json!(["l3", "l4", "l1", "l5"]);
        run(&mut s, "frame.member", first);
        let mut second = frame;
        (second["lines"], second["angle"]) = (json!([if anchor.is_some() { "l7" } else { "l6" }]), json!(angle));
        run(&mut s, "frame.member", second);
        let m = run(&mut s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        let at = |b: &Value, k: &str, i: usize| b["bbox"][k][i].as_f64().unwrap();
        // By their length across the sketch: the rails' about 2800, the braces' about 1600, the post's its depth.
        let wide = |b: &Value| at(b, "max", 0) - at(b, "min", 0);
        let braces: Vec<&Value> = bodies.iter().filter(|b| (1000.0..2500.0).contains(&wide(b))).collect();
        assert_eq!(braces.len(), 2, "{m}");
        // The inside of each rail's web: 6 in from its outer side (webs out).
        let rails: Vec<&Value> = bodies.iter().filter(|b| wide(b) > 2700.0).collect();
        assert_eq!(rails.len(), 2, "{m}");
        let bottom = rails.iter().map(|b| at(b, "min", 1)).fold(f64::INFINITY, f64::min) + 6.0;
        let top = rails.iter().map(|b| at(b, "max", 1)).fold(f64::NEG_INFINITY, f64::max) - 6.0;
        for b in &braces {
            let (lo, hi) = (at(b, "min", 1), at(b, "max", 1));
            assert!(
                (lo - bottom).abs() < 1e-6 && (hi - top).abs() < 1e-6,
                "angle {angle}, anchor {anchor:?}: {} spans y {lo} to {hi}, not {bottom} to {top}",
                b["name"]
            );
        }
        let vol = |b: &Value| b["volume_mm3"].as_f64().unwrap();
        assert!(anchor.is_some() || (vol(braces[0]) - vol(braces[1])).abs() < 1e-3, "angle {angle}: the braces differ: {braces:?}");
        let o = overlap_all(&mut s);
        assert!(o < 1e-3, "angle {angle}, anchor {anchor:?}: the members overlap by {o} mm³");
    }
}

/// An earlier Frame Member `Beam` of `beam` along X, (0, 0)…(1000, 0), and a later one `B` of the 40 tube ([`tube`]),
/// Butt and Fit Ends, its line from (500, 0) on the beam's, `degrees` off it, 400 long.
fn tube_onto(beam: Value, degrees: f64) -> Session {
    let end = [500.0 + 400.0 * degrees.to_radians().det_cos(), 400.0 * degrees.to_radians().det_sin()];
    tubes_onto(beam, "XY", &[[[500.0, 0.0], end]])
}

/// An earlier Frame Member `Beam` of `beam` along X, (0, 0)…(1000, 0), and a later one `B` (bodies `B`, `B (2)`…) of
/// the 40 tube ([`tube`]), Butt and Fit Ends, along `lines` in a sketch on `plane`.
fn tubes_onto(beam: Value, plane: &str, lines: &[[[f64; 2]; 2]]) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [1000, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "S", "profile": beam, "corner": "butt", "body_name": "Beam"}));
    run(&mut s, "sketch.create", json!({"plane": plane, "name": "T"}));
    for l in lines {
        run(&mut s, "sketch.line", json!({"points": l}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "T", "profile": tube(), "corner": "butt", "fit_ends": true, "body_name": "B"}));
    s
}

/// The face names of the 40 tube `B` on line `l1` of the fourth feature ([`tubes_onto`]) fitted at its start to
/// `Beam`'s face `k` and left as it was drawn otherwise: its 16 sides' and far end's own names, and the fitted end's.
/// Building an end on and cutting it back gives each side a `#[…]` mark.
fn plain_fitted_names(k: usize) -> Vec<String> {
    let mut want: Vec<String> = (0..=17).filter(|&k| k != 16).map(|k| format!("F4:l1:face:{k}")).collect();
    want.push(format!("F4:l1:corner_start:Beam:face:{k}"));
    want.sort();
    want
}

/// A 100 x 50 I-beam (web 4.5: its faces at y ±2.25, flanges 7 thick at z ±43…±50).
fn i_beam_100() -> Value {
    json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7})
}

#[test]
fn a_tube_fitted_at_an_angle_to_an_earlier_i_beam_butts_its_web_across_the_open_side() {
    // The 40 tube at 50° to the I-beam, its line ending on the beam's (connector_test1's l5). Its end, square to it,
    // trails 20 cos 50° = 12.9 off the beam's line, in the open side between the flanges: the end is built on across it
    // and cut flat on the web face, y 2.25. Its outer side, 20 off its line, meets that face at
    // x = 500 − 20 sin 50° − (20 cos 50° − 2.25) / tan 50°; before, only the square end was cut, its corner left at
    // x = 500 − 20 sin 50°, 10.6 off the web.
    let mut s = tube_onto(i_beam_100(), 50.0);
    let (sn, c) = (50f64.to_radians().det_sin(), 50f64.to_radians().det_cos());
    let b = measured(&mut s, "B");
    let x = 500.0 - 20.0 * sn - (20.0 * c - 2.25) * c / sn;
    assert!((b.2[1] - 2.25).abs() < 1e-6 && (b.2[0] - x).abs() < 1e-6, "B's end is not all on the web (x {x}, y 2.25): {b:?}");
    // The whole end on the web: the section times the length along the line from the web face.
    let want = tube_area() * (400.0 - 2.25 / sn);
    assert!(rel(b.1, want) < 1e-6, "B is not cut flat on the web: {b:?}, want volume {want}");
    let faces = built(&mut s).1;
    assert!(faces["B"].iter().any(|n| n.contains("corner_start:Beam:face:")), "B is not fitted to the beam: {:?}", faces["B"]);
    let o = overlap_all(&mut s);
    assert!(o < 1e-3, "the members overlap by {o} mm³");
}

#[test]
fn a_tube_square_to_an_earlier_i_beam_is_fitted_flat_on_its_web_as_before() {
    // The 40 tube square to the I-beam, its line ending on the beam's: its whole end, as drawn, lies in the web, so it
    // is cut flat on the web face (y 2.25) without being built on, and its faces keep the names they had before an end
    // into an open member could be built on: its 16 sides' and far end's own, and the fitted end's (building it on and
    // cutting it back gave each side a `#[…]` mark).
    let mut s = tube_onto(i_beam_100(), 90.0);
    let b = measured(&mut s, "B");
    assert!(near3(b.2, [480.0, 2.25, -20.0]) && near3(b.3, [520.0, 400.0, 20.0]), "{b:?}");
    assert!(rel(b.1, tube_area() * (400.0 - 2.25)) < 1e-6, "{b:?}");
    assert_eq!(built(&mut s).1["B"], plain_fitted_names(8));
}

#[test]
fn a_post_square_on_an_earlier_i_beams_flange_keeps_its_faces_names() {
    // A 40 post up Z from the I-beam's line at x 500 (on XZ a sketch's y is −Z), through its top flange: it is cut
    // flat on the flange's top (z 50). Its end as drawn, at the beam's middle, lies partly in the open sides beside the
    // web; built on through the beam it is cut back to that same shape, so it is left as drawn and keeps its names.
    let mut s = tubes_onto(i_beam_100(), "XZ", &[[[500.0, 0.0], [500.0, -400.0]]]);
    let b = measured(&mut s, "B");
    assert!(near3(b.2, [480.0, -20.0, 50.0]) && near3(b.3, [520.0, 20.0, 400.0]), "{b:?}");
    assert!(rel(b.1, tube_area() * 350.0) < 1e-6, "{b:?}");
    // Its faces' names as main gave them (measured there): the fit cuts the part below the flange into pieces of their
    // own, which marks the sides it splits.
    assert_eq!(
        built(&mut s).1["B"],
        main_names(
            "F4",
            "corner_start:Beam:face:12",
            &[
                "corner_start:Beam:face:12",
                "face:0#[{to},F4:l1:face:17]",
                "face:1#[{to},F4:l1:face:17]",
                "face:10#[{to},F4:l1:face:17]",
                "face:11#[{to},F4:l1:face:17]",
                "face:12#[{to},F4:l1:face:11,F4:l1:face:13,F4:l1:face:17]",
                "face:13#[{to},F4:l1:face:17]",
                "face:14#[{to},F4:l1:face:17]",
                "face:15#[{to},F4:l1:face:17]",
                "face:17",
                "face:2#[{to},F4:l1:face:17]",
                "face:3#[{to},F4:l1:face:17,F4:l1:face:2,F4:l1:face:4]",
                "face:4#[{to},F4:l1:face:17]",
                "face:5#[{to},F4:l1:face:17]",
                "face:6#[{to},F4:l1:face:17]",
                "face:7#[{to},F4:l1:face:0,F4:l1:face:17,F4:l1:face:6]",
                "face:8#[{to},F4:l1:face:15,F4:l1:face:17,F4:l1:face:9]",
                "face:9#[{to},F4:l1:face:17]",
            ]
        )
    );
}

#[test]
fn a_tube_clear_of_an_earlier_open_member_is_left_as_drawn() {
    // Tubes whose ends meet nothing, though they lie within the I-beam's reach (its section's farthest point, 55.9 from
    // its line): one along Y from (1030, 0), past the beam's end (x 1000), and two square to it stopping 5 clear of
    // its flange tips (y ±25). None is fitted or built on: each runs its whole drawn length.
    let lines = [[[1030.0, 0.0], [1030.0, 400.0]], [[300.0, 30.0], [300.0, 400.0]], [[700.0, -30.0], [700.0, -400.0]]];
    let mut s = tubes_onto(i_beam_100(), "XY", &lines);
    let bs: Vec<Measured> = bodies(&mut s).into_iter().filter(|b| b.0 == "B" || b.0.starts_with("B (")).collect();
    assert_eq!(bs.len(), 3, "{bs:?}");
    for (lo, hi) in [(0.0, 400.0), (30.0, 400.0), (-400.0, -30.0)] {
        let b = bs.iter().find(|b| (b.2[1] - lo).abs() < 1e-6 && (b.3[1] - hi).abs() < 1e-6);
        assert!(b.is_some_and(|b| rel(b.1, tube_area() * (hi - lo)) < 1e-6), "no tube left y {lo}…{hi}: {bs:?}");
    }
}

#[test]
fn an_angled_tube_ending_in_an_i_beams_open_side_clear_of_it_is_left_as_drawn() {
    // The 40 tube at 60° from (500, 30), 30 off the I-beam's line: its end lies within the beam's reach (55.9) and its
    // low corner, 30 − 20 cos 60° = 20, dips into the open side between the flanges (y < 25, z ±20 against the flanges'
    // ±43…±50), clear of the web (y 2.25). It touches nothing, though its box overlaps the beam's, so it is left as
    // drawn: its whole length, as main left it.
    let (sn, c) = (60f64.to_radians().det_sin(), 60f64.to_radians().det_cos());
    let mut s = tubes_onto(i_beam_100(), "XY", &[[[500.0, 30.0], [500.0 + 400.0 * c, 30.0 + 400.0 * sn]]]);
    let b = measured(&mut s, "B");
    assert!((b.2[1] - 20.0).abs() < 1e-6 && (b.2[0] - (500.0 - 20.0 * sn)).abs() < 1e-6, "B's end moved: {b:?}");
    assert!(rel(b.1, tube_area() * 400.0) < 1e-6, "B is not its whole drawn length: {b:?}");
    // Not fitted at all: its 18 faces' own names, as main gave them (measured there).
    let mut want: Vec<String> = (0..=17).map(|k| format!("F4:l1:face:{k}")).collect();
    want.sort();
    assert_eq!(built(&mut s).1["B"], want);
}

#[test]
fn a_tube_fitted_at_an_angle_to_an_earlier_tube_is_not_built_on() {
    // A 25 wide, 60 tall tube along X (faces y ±12.5); the 40 tube at 40° from its line. The 40 tube's end trails
    // 20 cos 40° = 15.3 off the line, past the near face: a closed tube meeting a closed tube is only cut, so that
    // corner stays square where it was, x = 500 − 20 sin 40°, and its faces keep their names.
    let mut s = tube_onto(box_25_60(), 40.0);
    assert_box_tube_fit_as_on_main(&mut s, "F4");
}

#[test]
fn a_tube_meeting_only_an_earlier_box_tube_beside_an_i_beam_is_not_built_on() {
    // As the last test, with an earlier I-beam along X 45 off the box tube's line (y −70…−20): the 40 tube's end lies
    // within the beam's reach (its section's farthest point, 55.9 from its line) but meets only the box tube, so it is
    // only cut, as main cut it.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [1000, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, -45], [1000, -45]], "ids": ["l2"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "S", "lines": ["l1"], "profile": box_25_60(), "corner": "butt", "body_name": "Beam"}));
    run(&mut s, "frame.member", json!({"sketch": "S", "lines": ["l2"], "profile": i_beam_100(), "corner": "butt", "body_name": "IBeam"}));
    let end = [500.0 + 400.0 * 40f64.to_radians().det_cos(), 400.0 * 40f64.to_radians().det_sin()];
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "T"}));
    run(&mut s, "sketch.line", json!({"points": [[500, 0], end]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "T", "profile": tube(), "corner": "butt", "fit_ends": true, "body_name": "B"}));
    assert_box_tube_fit_as_on_main(&mut s, "F5");
}

/// A 25 wide, 60 tall box tube (2 wall).
fn box_25_60() -> Value {
    json!({"kind": "rect_tube", "width": 25, "height": 60, "wall": 2})
}

/// Tube `B` (feature `feature`'s line `l1`) as main fitted the 40 tube at 40° onto the 25 × 60 box tube `Beam`
/// ([`a_tube_fitted_at_an_angle_to_an_earlier_tube_is_not_built_on`]): its trailing corner square where it was, at
/// x = 500 − 20 sin 40°, and its volume and faces' names as main gave them (measured there, not worked out).
fn assert_box_tube_fit_as_on_main(s: &mut Session, feature: &str) {
    let b = measured(s, "B");
    let x = 500.0 - 20.0 * 40f64.to_radians().det_sin();
    assert!((b.2[1] - 12.5).abs() < 1e-6 && (b.2[0] - x).abs() < 1e-6, "B's end corner moved off (x {x}): {b:?}");
    // Its volume and its faces' names as main built them (measured there, not worked out).
    assert!(rel(b.1, 159_874.407_687_141_36) < 1e-9, "{b:?}");
    assert_eq!(
        built(s).1["B"],
        main_names(
            feature,
            "corner_start:Beam:face:4",
            &[
                "corner_start:Beam:face:4",
                "face:0#[{to},F4:l1:face:1,F4:l1:face:17]",
                "face:1",
                "face:10",
                "face:11",
                "face:12",
                "face:13",
                "face:14",
                "face:15#[{to},F4:l1:face:14,F4:l1:face:17]",
                "face:16#[{to},F4:l1:face:11,F4:l1:face:12,F4:l1:face:13,F4:l1:face:2,F4:l1:face:3,F4:l1:face:4]",
                "face:17",
                "face:2",
                "face:3",
                "face:4",
                "face:5",
                "face:6#[{to},F4:l1:face:17,F4:l1:face:5]",
                "face:7#[{to},F4:l1:face:17]",
                "face:8#[{to},F4:l1:face:17]",
                "face:9#[{to},F4:l1:face:10,F4:l1:face:17]",
            ]
        )
    );
}

/// Tube `B`'s face names as main gave them, sorted: `names` without their `<feature>:l1:` prefix, `{to}` standing for
/// the fitted end's role `to`, and `F4` in them for `feature` (main's names were measured with B the fourth feature).
fn main_names(feature: &str, to: &str, names: &[&str]) -> Vec<String> {
    let to = format!("{feature}:l1:{to}");
    let mut want: Vec<String> =
        names.iter().map(|n| format!("{feature}:l1:{}", n.replace("F4:", &format!("{feature}:")).replace("{to}", &to))).collect();
    want.sort();
    want
}

/// A V of I-beams (Fit Ends) whose point lies on the bottom channel's line of a 600 x 400 channel
/// frame, its arms ending on the top channel's. Where the arms meet inside the channel, their
/// corner builds them on through it and out; with Fit Ends nothing is left outside the frame
/// (the channel's outer faces at y = -25 and 425), whatever the corner type.
#[test]
fn a_corner_inside_an_earlier_channel_leaves_nothing_outside_the_frame() {
    for corner in ["butt", "mitre", "auto"] {
        let mut s = Session::default();
        rectangle_frame(&mut s);
        let channel = json!({"kind": "channel", "height": 100, "width": 50, "web": 6, "flange": 8});
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": channel, "corner": "auto", "fit_ends": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "V"}));
        run(&mut s, "sketch.line", json!({"points": [[150, 400], [300, 0], [450, 400]]}));
        run(&mut s, "sketch.finish", json!({}));
        let beam = json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7});
        run(&mut s, "frame.member", json!({"sketch": "V", "profile": beam, "corner": corner, "fit_ends": true, "body_name": "Arm"}));
        let bs = bodies(&mut s);
        for b in &bs {
            assert!(b.2[1] > -25.0 - 1e-6 && b.3[1] < 425.0 + 1e-6, "{corner}: {} sticks out of the frame: {bs:?}", b.0);
        }
        assert_eq!(bs.iter().filter(|b| b.0.starts_with("Arm")).count(), 2, "{corner}: {bs:?}");
    }
}

/// In a channel frame (600 x 400), I-beams up x = 550 and along (400, 0)-(450, 400); a round tube
/// (90 mm, Fit Ends, 5 mm gap) along y = 150 from the left channel to the post crosses the diagonal
/// between its middle and its end, some 100 mm short of it. The diagonal is a crossing, not its end:
/// the tube is split there, and the piece past it runs on to the post and is fitted to it.
#[test]
fn a_tube_fitted_at_its_end_keeps_its_piece_past_an_earlier_tube_it_crosses() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let channel = json!({"kind": "channel", "height": 100, "width": 50, "web": 6, "flange": 8});
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": channel, "corner": "auto", "fit_ends": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Beams"}));
    run(&mut s, "sketch.line", json!({"points": [[550, 400], [550, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[400, 0], [450, 400]]}));
    run(&mut s, "sketch.finish", json!({}));
    let beam = json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7});
    run(&mut s, "frame.member", json!({"sketch": "Beams", "profile": beam, "corner": "butt", "fit_ends": true, "body_name": "Beam"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 150], [550, 150]]}));
    run(&mut s, "sketch.finish", json!({}));
    let tube = json!({"kind": "round_tube", "diameter": 90, "wall": 3.2});
    run(&mut s, "frame.member", json!({"sketch": "Rail", "profile": tube, "corner": "auto", "fit_ends": true, "gap": 5, "body_name": "Tube"}));
    let bs = bodies(&mut s);
    let tubes: Vec<_> = bs.iter().filter(|b| b.0.starts_with("Tube")).collect();
    assert_eq!(tubes.len(), 2, "{bs:?}");
    // The piece past the diagonal runs on into the post between its flanges, to 5 mm short of its web (x = 547.75).
    let reach = tubes.iter().map(|b| b.3[0]).fold(f64::NEG_INFINITY, f64::max);
    assert!((reach - 542.75).abs() < 1e-6, "{reach}: {bs:?}");
    // Its start, on the left channel's line in its open side, reaches 5 mm short of the inside of the channel's web
    // (x = -19), as main built it (measured there).
    let start = tubes.iter().map(|b| b.2[0]).fold(f64::INFINITY, f64::min);
    assert!((start + 14.0).abs() < 1e-6, "{start}: {bs:?}");
}

/// The same frame with a 120 mm tube, deeper than the 100 mm channels and I-beams it is fitted to:
/// they can't cut through it, so it is notched over them, and ends flush with their far sides (the
/// left channel's outer face, x = -25, and the post's, x = 575), the gap counting only where it meets them.
#[test]
fn a_tube_deeper_than_the_tubes_its_ends_fit_stops_at_their_far_sides() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let channel = json!({"kind": "channel", "height": 100, "width": 50, "web": 6, "flange": 8});
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": channel, "corner": "auto", "fit_ends": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Beams"}));
    run(&mut s, "sketch.line", json!({"points": [[550, 400], [550, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let beam = json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7});
    run(&mut s, "frame.member", json!({"sketch": "Beams", "profile": beam, "corner": "butt", "fit_ends": true, "body_name": "Beam"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 150], [550, 150]]}));
    run(&mut s, "sketch.finish", json!({}));
    let tube = json!({"kind": "round_tube", "diameter": 120, "wall": 3.2});
    run(&mut s, "frame.member", json!({"sketch": "Rail", "profile": tube, "corner": "auto", "fit_ends": true, "gap": 5, "body_name": "Tube"}));
    let bs = bodies(&mut s);
    let tubes: Vec<_> = bs.iter().filter(|b| b.0.starts_with("Tube")).collect();
    assert!(!tubes.is_empty(), "{bs:?}");
    let lo = tubes.iter().map(|t| t.2[0]).fold(f64::INFINITY, f64::min);
    let hi = tubes.iter().map(|t| t.3[0]).fold(f64::NEG_INFINITY, f64::max);
    assert!((lo + 25.0).abs() < 1e-6 && (hi - 575.0).abs() < 1e-6, "not flush with the frame: {bs:?}");
}

/// A channel leg (Auto, Fit Ends) coming down at a slant from (-300, 0, 1180) onto the corner at the
/// origin of a 600 x 400 channel frame: it is notched over the corner and ends flush with the
/// frame's underside (z = -50), nothing of it below.
#[test]
fn a_slanted_leg_fitted_onto_a_frame_corner_ends_flush_with_its_underside() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let channel = json!({"kind": "channel", "height": 100, "width": 50, "web": 6, "flange": 8});
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": channel, "corner": "auto", "fit_ends": true}));
    // On XZ a sketch's y is -Z: (-300, -1180) is x = -300, z = 1180.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Leg"}));
    run(&mut s, "sketch.line", json!({"points": [[-300, -1180], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Leg", "profile": channel, "corner": "auto", "fit_ends": true, "body_name": "Leg"}));
    let bs = bodies(&mut s);
    let leg: Vec<_> = bs.iter().filter(|b| b.0.starts_with("Leg")).collect();
    assert!(!leg.is_empty(), "{bs:?}");
    let low = leg.iter().map(|b| b.2[2]).fold(f64::INFINITY, f64::min);
    assert!((low + 50.0).abs() < 1e-6, "the leg reaches z = {low}: {bs:?}");
}

/// A 150 mm round tube (Auto, Fit Ends) coming down from (-700, 1300, 1180) onto the frame's corner
/// at (600, 0), as much from the side as from above: nothing of it is left past the corner's
/// underside (z = -50) or its outer faces (x = 625, y = -25), whichever it meets first.
#[test]
fn a_tube_coming_onto_a_frame_corner_from_the_side_stays_inside_its_outer_faces() {
    let mut s = Session::default();
    rectangle_frame(&mut s);
    let channel = json!({"kind": "channel", "height": 100, "width": 50, "web": 6, "flange": 8});
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": channel, "corner": "auto", "fit_ends": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Brace"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[-700, 1300, 1180], [600, 0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let tube = json!({"kind": "round_tube", "diameter": 150, "wall": 3.2});
    run(&mut s, "frame.member", json!({"sketch": "Brace", "profile": tube, "corner": "auto", "fit_ends": true, "body_name": "Brace"}));
    let bs = bodies(&mut s);
    let brace: Vec<_> = bs.iter().filter(|b| b.0.starts_with("Brace")).collect();
    assert!(!brace.is_empty(), "{bs:?}");
    for b in &brace {
        assert!(b.2[2] > -50.0 - 1e-6 && b.3[0] < 625.0 + 1e-6 && b.2[1] > -25.0 - 1e-6, "{} runs out of the frame: {bs:?}", b.0);
    }
}

/// A 1000 x 1000 channel frame round the origin, I-beams (Butt) from (500, 500) to (0, -500), up x = 0 and along
/// the diagonal (-500, -500)-(500, 500), and a 120 mm round tube (Auto, 5 mm gap) along y = -243.54 from the left
/// channel to the post, deeper than the I-beams: it is notched over the diagonal at its middle. A 40 mm box tube
/// (Fit Ends, 2 mm gap) up x = -260.78, added after, is split where it crosses the round tube and fitted round it:
/// the notch at its middle doesn't hide the round tube from the frames after it.
#[test]
fn a_tube_notched_at_its_middle_is_still_fitted_to_by_later_frames() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-500, -500], "p1": [500, 500]}));
    run(&mut s, "sketch.finish", json!({}));
    let channel = json!({"kind": "channel", "height": 100, "width": 50, "web": 6, "flange": 8});
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": channel, "corner": "auto", "fit_ends": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Beams"}));
    run(&mut s, "sketch.line", json!({"points": [[500, 500], [0, -500]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 500], [0, -500]]}));
    run(&mut s, "sketch.line", json!({"points": [[-500, -500], [500, 500]]}));
    run(&mut s, "sketch.finish", json!({}));
    let beam = json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7});
    run(&mut s, "frame.member", json!({"sketch": "Beams", "profile": beam, "corner": "butt", "fit_ends": true, "body_name": "Beam"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[-500, -243.54], [0, -243.54]]}));
    run(&mut s, "sketch.finish", json!({}));
    let tube = json!({"kind": "round_tube", "diameter": 120, "wall": 3.2});
    run(&mut s, "frame.member", json!({"sketch": "Rail", "profile": tube, "corner": "auto", "fit_ends": true, "gap": 5, "body_name": "Rail"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Post"}));
    run(&mut s, "sketch.line", json!({"points": [[-260.78, 500], [-260.78, -500]]}));
    run(&mut s, "sketch.finish", json!({}));
    let rect = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    run(&mut s, "frame.member", json!({"sketch": "Post", "profile": rect, "corner": "butt", "fit_ends": true, "gap": 2, "body_name": "Post"}));
    let bs = bodies(&mut s);
    let posts: Vec<_> = bs.iter().filter(|b| b.0.starts_with("Post")).collect();
    // Split by the rail (y -303.54…-183.54; it crosses the diagonal inside that span), each piece 2 mm off it.
    assert_eq!(posts.len(), 2, "{bs:?}");
    for p in &posts {
        assert!(p.3[1] <= -301.0 || p.2[1] >= -186.0, "{} runs through the rail: {bs:?}", p.0);
    }
}

#[test]
fn a_member_trimmed_past_its_middle_is_fitted_to_only_where_it_remains() {
    // A bar on x = 0…400 trimmed back to x = 250…400 keeps its name and loses its middle: a later member fits to
    // what is left of it (x = 300), not to the stock the trim took away (x = 100).
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bar"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let rect = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    let bar = made(&run(&mut s, "frame.member", json!({"sketch": "Bar", "profile": rect, "body_name": "Bar"})));
    run(&mut s, "frame.trim", json!({"members": bar, "to": {"plane": {"origin": [250, 0, 0], "normal": [1, 0, 0]}}, "end": "start"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cross"}));
    run(&mut s, "sketch.line", json!({"points": [[100, -200], [100, 200]]}));
    run(&mut s, "sketch.line", json!({"points": [[300, -200], [300, 200]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Cross", "profile": rect, "corner": "butt", "fit_ends": true, "body_name": "Cross"}));
    let bs = bodies(&mut s);
    let bar = bs.iter().find(|b| b.0 == "Bar").unwrap();
    assert!((bar.2[0] - 250.0).abs() < 1e-6, "the bar is trimmed to x = 250: {bs:?}");
    let crossing = |x: f64| bs.iter().filter(|b| b.0.starts_with("Cross") && (b.4[0] - x).abs() < 30.0).count();
    assert_eq!(crossing(100.0), 1, "nothing is left of the bar at x = 100 to split it: {bs:?}");
    assert_eq!(crossing(300.0), 2, "the bar at x = 300 splits it: {bs:?}");
}

/// `Post` (a 40 tube, from `capped_post`) and `Post2` of `profile`, 300 mm up Z at x = 200.
fn two_posts(profile: Value) -> Session {
    let mut s = capped_post(tube());
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Post2 path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[200, 0, 0], [200, 0, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Post2 path", "name": "Post2 member", "body_name": "Post2", "profile": profile}));
    s
}

/// The 80 x 80 plate a 40 tube gets by default, `t` thick.
fn end_plate_80(t: f64) -> Value {
    json!({"x0": -40, "x1": 40, "y0": -40, "y1": 40, "thickness": t})
}

/// The names of the bodies that aren't the posts, in the order the model has them.
fn plate_names(s: &mut Session) -> Vec<String> {
    bodies(s).into_iter().map(|b| b.0).filter(|n| !n.starts_with("Post")).collect()
}

#[test]
fn end_plate_on_both_tube_ends_defaults_to_section_plus_twenty() {
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    let r = run(&mut s, "frame.end_plate", json!({"faces": [top, bottom]}));
    assert_eq!(r["created_bodies"], json!(["EP-1.1", "EP-1.2"]), "{r}");
    assert_eq!(r["left_out"], json!([]), "{r}");
    for name in ["EP-1.1", "EP-1.2"] {
        let plate = measured(&mut s, name);
        assert!(rel(plate.1, 80.0 * 80.0 * 10.0) < 1e-9, "{plate:?}");
        assert!((plate.3[0] - plate.2[0] - 80.0).abs() < 1e-6 && (plate.3[1] - plate.2[1] - 80.0).abs() < 1e-6, "{plate:?}");
    }
    // Inward by default: the post is cut back 10 at each end, and the plates stand where its ends were.
    let post = measured(&mut s, "Post");
    assert!((post.2[2] - 10.0).abs() < 1e-6 && (post.3[2] - 290.0).abs() < 1e-6, "{post:?}");
    let top = measured(&mut s, "EP-1.1");
    assert!((top.2[2] - 290.0).abs() < 1e-6 && (top.3[2] - 300.0).abs() < 1e-6, "{top:?}");
    let solidcraft_doc::FeatureKind::FrameEndPlate { mark, ends, bolt, direction, .. } = &s.doc.features.last().unwrap().kind else { panic!() };
    assert_eq!(mark, "EP-1");
    assert_eq!(ends.iter().map(|e| e.number).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(&**bolt, "16 mm");
    assert_eq!(*direction, solidcraft_doc::end_cap::Direction::Inward);
}

/// Paste every feature of `s` moved by 500 along y: each
/// body is where the original's is, 500 further, and the paste reports no error.
fn paste_all_beside(s: &mut Session) {
    let before = bodies(s);
    let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    run(s, "timeline.copy", json!({"features": features}));
    let pasted = run(s, "timeline.paste", json!({"translate": [0, 500, 0]}));
    assert!(pasted["errors"].as_array().unwrap().is_empty(), "{pasted}");
    let after = bodies(s);
    assert_eq!(after.len(), 2 * before.len(), "{after:?}");
    for b in &before {
        let shifted = |p: [f64; 3]| [p[0], p[1] + 500.0, p[2]];
        assert!(
            after.iter().any(|c| c.0 != b.0 && rel(c.1, b.1) < 1e-9 && near3(c.2, shifted(b.2)) && near3(c.3, shifted(b.3))),
            "no copy of {b:?} in {after:?}"
        );
    }
}

/// A frame part pasted with the members it is on goes on the pasted members (#43329).
#[test]
fn a_pasted_end_plate_cap_and_mounting_plate_go_on_the_pasted_member() {
    let top = |s: &Session| face_pick(s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    for direction in ["inward", "outward"] {
        let mut s = capped_post(tube());
        let faces = json!([top(&s)]);
        run(&mut s, "frame.end_plate", json!({"faces": faces, "direction": direction}));
        paste_all_beside(&mut s);
        let mut s = capped_post(tube());
        let faces = json!([top(&s)]);
        run(&mut s, "frame.end_cap", json!({"faces": faces, "thickness": 6, "direction": direction}));
        paste_all_beside(&mut s);
    }
    let mut s = plate_post();
    let p = rectangular_plate(&s, true);
    run(&mut s, "frame.plate", p);
    paste_all_beside(&mut s);
}

#[test]
fn a_pasted_gusset_goes_between_the_pasted_supports() {
    let mut s = gusset_joint();
    let p = gusset_args(&s);
    run(&mut s, "frame.gusset", p);
    paste_all_beside(&mut s);
}

/// A mirror across a face, and a plane offset from one, pasted with the body go by the pasted
/// body's face: the mirrored half and the stud on the plane move with it.
#[test]
fn a_pasted_mirror_and_plane_on_a_face_follow_the_pasted_body() {
    let boxed = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        s
    };
    // Moved across the mirror plane too, or the copy's plane could be the original's unseen.
    let shift = [300.0, 500.0, 200.0];
    let paste = |mut s: Session| {
        let before = bodies(&mut s);
        let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
        run(&mut s, "timeline.copy", json!({"features": features}));
        let pasted = run(&mut s, "timeline.paste", json!({"translate": shift}));
        assert!(pasted["errors"].as_array().unwrap().is_empty(), "{pasted}");
        let after = bodies(&mut s);
        assert_eq!(after.len(), 2 * before.len(), "{after:?}");
        for b in &before {
            let moved = |p: [f64; 3]| [p[0] + shift[0], p[1] + shift[1], p[2] + shift[2]];
            assert!(after.iter().any(|c| near3(c.2, moved(b.2)) && near3(c.3, moved(b.3))), "no copy of {b:?} in {after:?}");
        }
    };
    let mut s = boxed();
    let side = face_pick(&s, "Block", [40.0, 15.0, 5.0], [1.0, 0.0, 0.0]);
    run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": side}));
    paste(s);
    let mut s = boxed();
    let top = face_pick(&s, "Block", [20.0, 15.0, 10.0], [0.0, 0.0, 1.0]);
    run(&mut s, "construct.plane.offset", json!({"base": top, "offset": 20, "name": "Above"}));
    run(&mut s, "sketch.create", json!({"plane": "Above"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new", "body_name": "Stud"}));
    paste(s);
}

/// A mirror across a face, and a plane on one, pasted with the body but without the feature that made
/// the face stay on the original's face: the paste is not refused.
#[test]
fn a_mirror_and_plane_pasted_without_the_feature_that_made_their_face_stay() {
    for command in ["solid.mirror", "construct.plane.offset"] {
        let mut s = Session::default();
        let block = run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        let boss = run(&mut s, "solid.cylinder", json!({"base": [20, 15, 10], "radius": 4, "height": 6, "operation": "join"}));
        let top = face_pick(&s, "Block", [20.0, 15.0, 16.0], [0.0, 0.0, 1.0]);
        let p = match command {
            "solid.mirror" => json!({"bodies": ["Block"], "plane": top}),
            _ => json!({"base": top, "offset": 20}),
        };
        let on_face = run(&mut s, command, p)["feature"].as_u64().unwrap();
        let plane = |s: &Session, id: u64| match &s.doc.feature(id).unwrap().kind {
            solidcraft_doc::FeatureKind::Mirror { plane, .. } | solidcraft_doc::FeatureKind::ConstructionPlane { plane } => plane.clone(),
            kind => panic!("{kind:?}"),
        };
        let kept = plane(&s, on_face);
        assert_eq!(crate::cmd::sketch::face::anchor(&kept).unwrap().target.origin_feature, boss["feature"].as_u64().unwrap(), "{command}");
        run(&mut s, "timeline.copy", json!({"features": [block["feature"], on_face]}));
        let pasted = run(&mut s, "timeline.paste", json!({}));
        assert!(pasted["errors"].as_array().unwrap().is_empty(), "{command}: {pasted}");
        assert_eq!(plane(&s, s.doc.features.last().unwrap().id), kept, "{command}");
    }
}

/// Pasted without its member and moved, an end plate would lie on the original's: it is refused, as
/// a trim to a face left behind is. Pasted in place, it stays on that member.
#[test]
fn a_moved_end_plate_pasted_without_its_member_is_refused() {
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let id = run(&mut s, "frame.end_plate", json!({"faces": [top], "direction": "outward"}))["feature"].as_u64().unwrap();
    run(&mut s, "timeline.copy", json!({"features": [id]}));
    let before = s.doc.to_json();
    let refused = s.execute("timeline.paste", &json!({"translate": [0, 500, 0]})).unwrap_err().to_string();
    assert!(refused.contains("external exact face attachment"), "{refused}");
    assert_eq!(s.doc.to_json(), before);
    let pasted = run(&mut s, "timeline.paste", json!({}));
    assert!(pasted["errors"].as_array().unwrap().is_empty(), "{pasted}");
}

/// A pasted end plate names the pasted member, not the original's.
#[test]
fn a_pasted_end_plate_names_its_own_member() {
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_plate", json!({"faces": [top], "direction": "outward"}));
    let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    run(&mut s, "timeline.copy", json!({"features": features}));
    run(&mut s, "timeline.paste", json!({"translate": [0, 500, 0]}));
    let f = s.doc.features.last().unwrap();
    let solidcraft_doc::FeatureKind::FrameEndPlate { ends, .. } = &f.kind else { panic!("{}", f.name) };
    let anchor = crate::cmd::sketch::face::anchor(&ends[0].plane).unwrap();
    assert!(!features.contains(&anchor.target.origin_feature) && !features.contains(&ends[0].member.feature.0), "{anchor:?}");
    assert_ne!(anchor.target.body, "Post");
}

#[test]
fn ends_of_another_profile_are_left_out_with_the_reason() {
    let mut s = two_posts(json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7}));
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let beam = measured(&mut s, "Post2");
    let mid = [(beam.2[0] + beam.3[0]) / 2.0, (beam.2[1] + beam.3[1]) / 2.0, 300.0];
    let beam_top = face_pick(&s, "Post2", mid, [0.0, 0.0, 1.0]);
    let r = run(&mut s, "frame.end_plate", json!({"faces": [top.clone(), beam_top.clone()]}));
    assert_eq!(r["created_bodies"], json!(["EP-1.1"]), "{r}");
    assert_eq!(r["left_out"][0]["index"], json!(1), "{r}");
    let reason = r["left_out"][0]["reason"].as_str().unwrap();
    assert!(reason.contains("I-Beam") && reason.contains("Rect Tube"), "{reason}");
    // The first end sets the type: picked first, the beam makes it a beam's and the tube is left out.
    run(&mut s, "edit.undo", json!({}));
    let r = run(&mut s, "frame.end_plate", json!({"faces": [beam_top, top]}));
    assert_eq!(r["created_bodies"], json!(["EP-1.1"]), "{r}");
    assert_eq!(r["left_out"][0]["index"], json!(1), "{r}");
    // None fitting is refused with the first reason.
    run(&mut s, "edit.undo", json!({}));
    let side = face_pick(&s, "Post", [20.0, 0.0, 150.0], [1.0, 0.0, 0.0]);
    let before = s.doc.to_json();
    let e = s.execute("frame.end_plate", &json!({"faces": [side]})).unwrap_err().to_string();
    assert!(e.contains("not an end of the member"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// The editor asks before adding a picked end: one that the type's ends rule out says why.
#[test]
fn end_plate_refusal_says_why_a_pick_would_be_left_out() {
    let mut s = two_posts(json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7}));
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    let beam = measured(&mut s, "Post2");
    let beam_top = face_pick(&s, "Post2", [(beam.2[0] + beam.3[0]) / 2.0, (beam.2[1] + beam.3[1]) / 2.0, 300.0], [0.0, 0.0, 1.0]);
    let side = face_pick(&s, "Post", [20.0, 0.0, 150.0], [1.0, 0.0, 0.0]);
    let refusal = |s: &Session, feature, picked: &[Value], pick: &Value| crate::cmd::end_plate_refusal(s, feature, picked, pick);
    // A new type: the first end fits, and sets the type.
    assert_eq!(refusal(&s, None, &[], &top), None);
    assert_eq!(refusal(&s, None, std::slice::from_ref(&top), &bottom), None);
    let other = refusal(&s, None, std::slice::from_ref(&top), &beam_top).unwrap();
    assert!(other.contains("I-Beam") && other.contains("Rect Tube"), "{other}");
    assert!(refusal(&s, None, &[], &side).unwrap().contains("not an end of the member"));
    assert!(refusal(&s, None, std::slice::from_ref(&top), &top).unwrap().contains("picked twice"));
    // In one pass (Apply to N), each pick that fits counts as picked for the ones after it.
    let all = crate::cmd::end_plate_refusals(&s, None, &[], &[top.clone(), bottom.clone(), top.clone(), beam_top.clone()]);
    assert_eq!(all[..2], [None, None], "{all:?}");
    assert!(all[2].as_deref().is_some_and(|w| w.contains("picked twice")), "{all:?}");
    assert!(all[3].as_deref().is_some_and(|w| w.contains("I-Beam")), "{all:?}");
    // An end another type has; the type being edited may take its own ends again.
    let id = run(&mut s, "frame.end_plate", json!({"faces": [top.clone()], "direction": "outward"}))["feature"].as_u64().unwrap();
    assert!(refusal(&s, None, &[], &top).unwrap().contains("already has EP-1"));
    assert_eq!(refusal(&s, Some(id), &[], &top), None);
    // Edited, the type keeps its own profile: the beam is refused with no other pick.
    assert!(refusal(&s, Some(id), &[], &beam_top).unwrap().contains("I-Beam"));
}

#[test]
fn end_plate_inspect_lists_the_free_ends_that_fit() {
    // A tube post and an I-beam post; EP-1 on the tube's top.
    let mut s = two_posts(json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7}));
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let r = run(&mut s, "frame.end_plate", json!({"faces": [top]}));
    let id = r["feature"].as_u64().unwrap();
    let r = run(&mut s, "frame.end_plate.inspect", json!({"feature": id}));
    // The tube's bottom only: not its top (EP-1 has it) nor the beam's ends (another profile).
    let fitting = r["fitting"].as_array().unwrap();
    assert_eq!(fitting.len(), 1, "{r}");
    assert_eq!(fitting[0]["body"], "Post", "{r}");
    assert!(fitting[0]["point"][2].as_f64().unwrap().abs() < 1e-6, "{r}");
    // The listed face is a pick the command takes.
    let pick = json!({"body": fitting[0]["body"], "index": fitting[0]["index"], "face": fitting[0]["point"]});
    let r = run(&mut s, "frame.end_plate", json!({"faces": [pick]}));
    assert_eq!(r["left_out"], json!([]), "{r}");
}

/// #30889: on a mitred end the inspect reply's section (the sketch's outline) and the default
/// plate are where the member meets the end plate's back face: on the end face itself for
/// outward plates; for inward ones, moved along the tilt by the depth the member is cut back,
/// 10 for a plate 10 thick and 22 with a face plate 12 thick on it (45°: tan = 1).
#[test]
fn end_plate_on_a_mitred_end_draws_the_section_where_the_member_meets_the_plate() {
    let mut s = Session::default();
    l_corner(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "L", "profile": tube(), "corner": "mitre", "names": {"l1": "A", "l2": "B"}}));
    let r = 0.5f64.sqrt();
    let end = face_pick(&s, "A", [18.5, 18.5, 0.0], [-r, r, 0.0]);
    let middle = |lo: f64, hi: f64| (lo + hi) / 2.0;
    let mut got = Vec::new();
    for (direction, face) in [("outward", None), ("inward", None), ("inward", Some(12.0))] {
        let mut p = json!({"faces": [end.clone()], "direction": direction});
        if let Some(t) = face {
            p["face_plate"] = json!({"x0": -60, "x1": 60, "y0": -40, "y1": 40, "thickness": t});
        }
        let id = run(&mut s, "frame.end_plate", p)["feature"].as_u64().unwrap();
        let reply = run(&mut s, "frame.end_plate.inspect", json!({"feature": id}));
        let outline: Vec<[f64; 2]> =
            reply["section"][0].as_array().unwrap().iter().map(|q| [q[0].as_f64().unwrap(), q[1].as_f64().unwrap()]).collect();
        let (lo, hi) = outline.iter().fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), q| {
            ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])])
        });
        let solidcraft_doc::FeatureKind::FrameEndPlate { plate, .. } = &s.doc.feature(id).unwrap().kind else { panic!() };
        let num = |e: &solidcraft_doc::Expr| e.trim_end_matches(" mm").parse::<f64>().unwrap();
        got.push(([middle(lo[0], hi[0]), middle(lo[1], hi[1])], [middle(num(&plate.x0), num(&plate.x1)), middle(num(&plate.y0), num(&plate.y1))]));
        run(&mut s, "edit.undo", json!({}));
    }
    let [(face_own, _), (ten, _), (twenty_two, _)] = got[..] else { panic!("{got:?}") };
    assert!(face_own[0].abs() < 1e-6 && face_own[1].abs() < 1e-6, "outward: on the end face, about its centre: {got:?}");
    assert!((ten[0].abs() - 10.0).abs() < 1e-6 && ten[1].abs() < 1e-6, "inward 10: moved 10 along the tilt: {got:?}");
    assert!((twenty_two[0] - 2.2 * ten[0]).abs() < 1e-6 && twenty_two[1].abs() < 1e-6, "inward 10 + 12: 22 the same way: {got:?}");
    for (section, plate) in &got {
        assert!((section[0] - plate[0]).abs() < 1e-3 && (section[1] - plate[1]).abs() < 1e-3, "the default plate centred on the section: {got:?}");
    }
}

/// The default plate covers every end's section where its member meets the plate: a symmetric
/// profile takes mitres that slope opposite ways on one type, their sections moved apart.
#[test]
fn an_inward_default_plate_covers_each_ends_section_where_its_member_meets_it() {
    let mut s = Session::default();
    l_corner(&mut s);
    run(&mut s, "frame.member", json!({"sketch": "L", "profile": tube(), "corner": "mitre", "names": {"l1": "A", "l2": "B"}}));
    let r = 0.5f64.sqrt();
    let a = face_pick(&s, "A", [18.5, 18.5, 0.0], [-r, r, 0.0]);
    let b = face_pick(&s, "B", [18.5, 18.5, 0.0], [r, -r, 0.0]);
    let face_plate = json!({"x0": -60, "x1": 60, "y0": -40, "y1": 40, "thickness": 12});
    let id = run(&mut s, "frame.end_plate", json!({"faces": [a, b], "face_plate": face_plate}))["feature"].as_u64().unwrap();
    let f = s.doc.feature(id).unwrap();
    let solidcraft_doc::FeatureKind::FrameEndPlate { ends, plate, .. } = &f.kind else { panic!() };
    assert_eq!(ends.len(), 2, "both ends on one type");
    let (vals, before) = (s.doc.evaluation_values(), s.model.state_before(id));
    let boxes: Vec<([f64; 2], [f64; 2])> = ends
        .iter()
        .map(|e| {
            let fr = solidcraft_doc::end_plate::end_frame(&s.doc, &vals, f.component, &before, e).unwrap();
            fr.section_at(22.0)[0].iter().fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), q| {
                ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])])
            })
        })
        .collect();
    let centre = |(lo, hi): ([f64; 2], [f64; 2])| [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let (c0, c1) = (centre(boxes[0]), centre(boxes[1]));
    assert!((c0[0] - c1[0]).abs() + (c0[1] - c1[1]).abs() > 40.0, "the two sections lie apart: {boxes:?}");
    let lo = [boxes[0].0[0].min(boxes[1].0[0]), boxes[0].0[1].min(boxes[1].0[1])];
    let hi = [boxes[0].1[0].max(boxes[1].1[0]), boxes[0].1[1].max(boxes[1].1[1])];
    let num = |e: &solidcraft_doc::Expr| e.trim_end_matches(" mm").parse::<f64>().unwrap();
    let got = [num(&plate.x0), num(&plate.y0), num(&plate.x1), num(&plate.y1)];
    let want = [lo[0] - 20.0, lo[1] - 20.0, hi[0] + 20.0, hi[1] + 20.0];
    assert!(got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1e-3), "both sections and 20 all round: {got:?} {want:?}");
}

/// The faces an end can be (what `fitting` tries, and the view picks through the frame while the
/// Endplate Connector picks ends): a member's faces across its line, not those along it.
#[test]
fn member_end_faces_are_the_faces_across_each_members_line() {
    let s = capped_post(tube());
    let st = s.model.state();
    let post = st.bodies.iter().position(|b| b.name == "Post").unwrap();
    let index = |at: [f64; 3], n: [f64; 3]| face_pick(&s, "Post", at, n)["index"].as_u64().unwrap() as usize;
    let mut want = vec![(post, index([18.5, 0.0, 300.0], [0.0, 0.0, 1.0])), (post, index([18.5, 0.0, 0.0], [0.0, 0.0, -1.0]))];
    want.sort();
    let mut got: Vec<(usize, usize)> = crate::cmd::member_end_faces(&s.doc, &st).map(|e| (e.body, e.index)).collect();
    got.sort();
    assert_eq!(got, want, "the post's top and bottom, not its sides");
}

#[test]
fn an_end_another_type_has_is_refused() {
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_plate", json!({"faces": [top.clone()]}));
    // The post's end is cut back to 290 now: that end is EP-1's.
    let cut = face_pick(&s, "Post", [18.5, 0.0, 290.0], [0.0, 0.0, 1.0]);
    let before = s.doc.to_json();
    let e = s.execute("frame.end_plate", &json!({"faces": [cut]})).unwrap_err().to_string();
    assert!(e.contains("already has EP-1"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    // An outward plate leaves the end where it was: picked again, it is still EP-1's.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "frame.end_plate", json!({"faces": [top.clone()], "direction": "outward"}));
    let e = s.execute("frame.end_plate", &json!({"faces": [top.clone()]})).unwrap_err().to_string();
    assert!(e.contains("already has EP-1"), "{e}");
    // One end picked twice is one plate.
    run(&mut s, "edit.undo", json!({}));
    let r = run(&mut s, "frame.end_plate", json!({"faces": [top.clone(), top]}));
    assert_eq!(r["created_bodies"], json!(["EP-1.1"]), "{r}");
    assert!(r["left_out"][0]["reason"].as_str().unwrap().contains("picked twice"), "{r}");
}

/// An end pick and the ends other types have compare in one frame: a type made in a component
/// turned over (180° about X) and one made from the top level each take one end of the same member.
#[test]
fn end_plates_from_two_components_take_the_two_ends_of_a_turned_member() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Turned", "grounded": false}))["component"].as_u64().unwrap();
    let o = s.doc.occurrence_of(c).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": o, "axis": [1, 0, 0], "angle": "180 deg", "capture": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Post path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Post path", "body_name": "Post", "profile": tube()}));
    // The post's two ends, picked where the view shows them: the planar faces across its
    // longest world extent, at a point inside each.
    let st = s.model.state();
    let path = s.doc.first_path(c);
    let post = s.doc.world_body_name(&st, "Post", c, &path);
    let b = st.body("Post").unwrap();
    let frame = solidcraft_doc::EmbossFace::component_frame(&s.doc, c, &path).unwrap();
    let frame = s.doc.model_body_offset(b).map_or(frame, |o| solidcraft_doc::mat_mul(&frame, o));
    let (lo, hi) = (measured(&mut s, "Post").2, measured(&mut s, "Post").3);
    let k = (0..3).max_by(|&i, &j| (hi[i] - lo[i]).total_cmp(&(hi[j] - lo[j]))).unwrap();
    let ends: Vec<Value> = (0..b.body.face_count())
        .filter(|&i| {
            b.body.planar_face(i).is_some_and(|pl| {
                let n = solidcraft_doc::apply_vector(&frame, pl.normal());
                [n.x, n.y, n.z][k].abs() > 0.999
            })
        })
        .map(|i| {
            let p = solidcraft_doc::apply_point(&frame, solidcraft_doc::end_cap::face_inside_point(&b.body, i).unwrap());
            json!({"face": [p.x, p.y, p.z], "body": post, "index": i})
        })
        .collect();
    assert_eq!(ends.len(), 2, "{ends:?}");
    // The member runs across the turn: not along X, its frame and the world's differ.
    assert_ne!(k, 0);
    let (top, bottom) = (ends[0].clone(), ends[1].clone());
    // EP-1 made in the turned component, its pick in that component's frame.
    run(&mut s, "component.activate", json!({"component": c}));
    let r = run(&mut s, "frame.end_plate", json!({"faces": [top.clone()], "direction": "outward"}));
    let ep1 = s.doc.features.last().unwrap();
    assert_eq!(ep1.component, c);
    assert_eq!(r["left_out"], json!([]), "{r}");
    run(&mut s, "component.activate", json!({"component": 0}));
    let r = run(&mut s, "frame.end_plate", json!({"faces": [bottom], "direction": "outward"}));
    assert_eq!(r["left_out"], json!([]), "{r}");
    // The top is still EP-1's.
    let e = s.execute("frame.end_plate", &json!({"faces": [top]})).unwrap_err().to_string();
    assert!(e.contains("already has EP-1"), "{e}");
}

#[test]
fn redefine_updates_every_plate_and_keeps_names() {
    let mut s = two_posts(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    let top2 = face_pick(&s, "Post2", [218.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let r = run(&mut s, "frame.end_plate", json!({"faces": [top.clone(), bottom.clone(), top2.clone()], "name": "Plates"}));
    assert_eq!(r["created_bodies"], json!(["EP-1.1", "EP-1.2", "EP-1.3"]), "{r}");
    let params = json!({"faces": [top, top2.clone()], "plate": end_plate_80(12.0)});
    run(&mut s, "timeline.redefine", json!({"feature": "Plates", "command": "frame.end_plate", "params": params}));
    assert_eq!(plate_names(&mut s), ["EP-1.1", "EP-1.3"]);
    for name in ["EP-1.1", "EP-1.3"] {
        let plate = measured(&mut s, name);
        assert!(rel(plate.1, 80.0 * 80.0 * 12.0) < 1e-9 && (plate.3[2] - 300.0).abs() < 1e-6, "{plate:?}");
    }
    let ends = |s: &Session| match &s.doc.features.iter().find(|f| f.name == "Plates").unwrap().kind {
        solidcraft_doc::FeatureKind::FrameEndPlate { mark, ends, .. } => (mark.clone(), ends.iter().map(|e| e.number).collect::<Vec<_>>()),
        _ => panic!(),
    };
    assert_eq!(ends(&s), ("EP-1".to_string(), vec![1, 3]));
    // A renamed plate keeps its name when another end goes, and a new end is numbered past every
    // number the type has had.
    run(&mut s, "body.rename", json!({"body": "EP-1.3", "name": "Brace plate"}));
    let params = json!({"faces": [bottom, top2], "plate": end_plate_80(12.0)});
    run(&mut s, "timeline.redefine", json!({"feature": "Plates", "command": "frame.end_plate", "params": params}));
    assert_eq!(plate_names(&mut s), ["EP-1.4", "Brace plate"]);
    assert_eq!(ends(&s), ("EP-1".to_string(), vec![4, 3]));
    let brace = measured(&mut s, "Brace plate");
    assert!((brace.2[0] - 160.0).abs() < 1e-6 && (brace.3[2] - 300.0).abs() < 1e-6, "{brace:?}");
}

#[test]
fn end_plate_rename_sticks_through_an_edit_and_undo() {
    // Three ends and no face plate: the plates' names are in slots 0, 2 and 4.
    let mut s = two_posts(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    let top2 = face_pick(&s, "Post2", [218.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_plate", json!({"faces": [top, bottom, top2], "name": "Plates"}));
    run(&mut s, "body.rename", json!({"body": "EP-1.3", "name": "Brace plate"}));
    run(&mut s, "timeline.edit", json!({"feature": "Plates", "set": {"plate.thickness": "12 mm"}}));
    assert_eq!(plate_names(&mut s), ["EP-1.1", "EP-1.2", "Brace plate"]);
    assert!(rel(measured(&mut s, "Brace plate").1, 80.0 * 80.0 * 12.0) < 1e-9);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(plate_names(&mut s), ["EP-1.1", "EP-1.2", "Brace plate"]);
    // Undoing the rename: the designs alone say which body it renamed, the plate in slot 4.
    let renamed = s.doc.clone();
    let made: std::collections::BTreeMap<u64, (Vec<String>, Vec<usize>)> = s
        .doc
        .features
        .iter()
        .filter_map(|f| s.model.result(f.id).map(|r| (f.id, r)))
        .map(|(id, r)| {
            (id, (r.state.bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect(), r.state.pattern_left_out(id).to_vec()))
        })
        .collect();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(plate_names(&mut s), ["EP-1.1", "EP-1.2", "EP-1.3"]);
    let inferred = s.doc.body_rename_from(&renamed, |id| made.get(&id).cloned().unwrap_or_default());
    assert_eq!(inferred, Some(("Brace plate".to_string(), "EP-1.3".to_string())));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(plate_names(&mut s), ["EP-1.1", "EP-1.2", "Brace plate"]);
}

#[test]
fn inspect_lists_section_and_checks() {
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    let holes = json!([{"x": -30, "y": -30}, {"x": 30, "y": -30}, {"x": -30, "y": 30}, {"x": 30, "y": 30}]);
    let id = run(&mut s, "frame.end_plate", json!({"faces": [top, bottom], "holes": holes}))["feature"].clone();
    let r = run(&mut s, "frame.end_plate.inspect", json!({"feature": id}));
    assert_eq!(r["mark"], "EP-1");
    assert_eq!(r["variant"], "Rect Tube 40x40x3, square cut");
    assert_eq!(r["ends"], json!([{"number": 1, "body": "EP-1.1", "face_body": null}, {"number": 2, "body": "EP-1.2", "face_body": null}]));
    // With a face plate, an end names its body too.
    let mut fp = capped_post(tube());
    let face = json!({"x0": -40, "x1": 40, "y0": -40, "y1": 40, "thickness": 10});
    let top_fp = face_pick(&fp, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let fid = run(&mut fp, "frame.end_plate", json!({"faces": [top_fp], "face_plate": face}))["feature"].clone();
    let ends = run(&mut fp, "frame.end_plate.inspect", json!({"feature": fid}))["ends"].clone();
    assert_eq!(ends, json!([{"number": 1, "body": "EP-1.1", "face_body": "EP-1.1 FP"}]));
    // The tube's outline and its hole, 40 across about the centre.
    let section = r["section"].as_array().unwrap();
    assert_eq!(section.len(), 2, "{r}");
    let xs: Vec<f64> = section[0].as_array().unwrap().iter().map(|q| f(&q[0])).collect();
    let (lo, hi) = (xs.iter().cloned().fold(f64::INFINITY, f64::min), xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
    assert!((lo + 20.0).abs() < 1e-6 && (hi - 20.0).abs() < 1e-6, "{lo} {hi}");
    // M16 holes 10 from the edges: under 1.5d.
    let checks = r["checks"].as_array().unwrap();
    assert!(checks.iter().any(|c| c["level"] == "warn" && c["text"].as_str().unwrap().contains("edge")), "{checks:?}");
    assert_eq!(checks.last().unwrap()["text"], "These checks are placeholders; the standards rules come later");
    let e = s.execute("frame.end_plate.inspect", &json!({"feature": "Post member"})).unwrap_err().to_string();
    assert!(e.contains("not an Endplate Connector"), "{e}");
    // An L of tubes mitred at (600, 0): the member along x ends in a 45° cut about the profile's y.
    let (mut s, r) = polyline_frame(json!([[0, 0], [600, 0], [600, 400]]), "mitre");
    r.unwrap();
    let along_x = bodies(&mut s).into_iter().find(|b| b.2[0] < 1.0).unwrap().0;
    let n = std::f64::consts::FRAC_1_SQRT_2;
    let mitre = face_pick(&s, &along_x, [618.5, -18.5, 0.0], [n, n, 0.0]);
    let id = run(&mut s, "frame.end_plate", json!({"faces": [mitre]}))["feature"].clone();
    let r = run(&mut s, "frame.end_plate.inspect", json!({"feature": id}));
    assert_eq!(r["variant"], "Rect Tube 40x40x3, 45.0° about y");
}

/// The Hole Edge Limit is the plate's own, saved with it and reported by the checks; it changes no
/// geometry.
#[test]
fn end_plate_edge_limit_is_saved_and_checked() {
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let plate = json!({"x0": -40, "x1": 40, "y0": -40, "y1": 40, "thickness": 10, "edge_limit": "15 mm"});
    let holes = json!([{"x": 30, "y": 0}, {"x": 0, "y": 0}]);
    let id = run(&mut s, "frame.end_plate", json!({"faces": [top], "plate": plate, "holes": holes}))["feature"].clone();
    let solidcraft_doc::FeatureKind::FrameEndPlate { plate, face, .. } = &s.doc.features.last().unwrap().kind else { panic!() };
    assert_eq!(plate.edge_limit.as_deref(), Some("15 mm"));
    assert!(face.is_none());
    let r = run(&mut s, "frame.end_plate.inspect", json!({"feature": id}));
    let texts: Vec<&str> = r["checks"].as_array().unwrap().iter().filter_map(|c| c["text"].as_str()).collect();
    // Ø 18 at x 30 on a plate to x 40: its edge is 1 from the side; the middle hole's is 31.
    assert!(texts.contains(&"Hole 1 is 1 mm from the edge, under the 15 mm limit"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.starts_with("Hole 2 is")), "{texts:?}");
    // The plate is the same solid as without the limit.
    let plate = measured(&mut s, "EP-1.1");
    assert!(rel(plate.1, 80.0 * 80.0 * 10.0 - 2.0 * std::f64::consts::PI * 81.0 * 10.0) < 1e-3, "{plate:?}");
}

#[test]
fn end_plate_redefine_fits_ends_to_the_types_variant() {
    // A redefine that lists an end of another profile first keeps the type's profile: the tube
    // ends stay, the beam's is left out and the reply says why.
    let mut s = two_posts(json!({"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7}));
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    let beam = measured(&mut s, "Post2");
    let mid = [(beam.2[0] + beam.3[0]) / 2.0, (beam.2[1] + beam.3[1]) / 2.0, 300.0];
    let beam_top = face_pick(&s, "Post2", mid, [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_plate", json!({"faces": [top.clone(), bottom.clone()], "name": "Plates"}));
    let params = json!({"faces": [beam_top, top, bottom], "plate": end_plate_80(12.0)});
    let r = run(&mut s, "timeline.redefine", json!({"feature": "Plates", "command": "frame.end_plate", "params": params}));
    assert_eq!(r["left_out"][0]["index"], json!(0), "{r}");
    assert!(r["left_out"][0]["reason"].as_str().unwrap().contains("I-Beam"), "{r}");
    assert_eq!(r["left_out"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(plate_names(&mut s), ["EP-1.1", "EP-1.2"]);
    assert!(rel(measured(&mut s, "EP-1.2").1, 80.0 * 80.0 * 12.0) < 1e-9);
}

#[test]
fn end_plate_redefine_never_reuses_a_removed_ends_number() {
    let mut s = two_posts(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    let top2 = face_pick(&s, "Post2", [218.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_plate", json!({"faces": [top.clone(), bottom.clone(), top2.clone()], "name": "Plates"}));
    // The highest end goes, then an end comes back: it is a new plate, not EP-1.3 again.
    let redefine = |s: &mut Session, faces: Value| {
        run(s, "timeline.redefine", json!({"feature": "Plates", "command": "frame.end_plate", "params": {"faces": faces}}))
    };
    redefine(&mut s, json!([top.clone(), bottom.clone()]));
    assert_eq!(plate_names(&mut s), ["EP-1.1", "EP-1.2"]);
    redefine(&mut s, json!([top, bottom, top2]));
    assert_eq!(plate_names(&mut s), ["EP-1.1", "EP-1.2", "EP-1.4"]);
}

/// The mark of Endplate Connector `id`.
fn end_plate_mark(s: &Session, id: u64) -> String {
    match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::FrameEndPlate { mark, .. } => mark.clone(),
        k => panic!("{k:?}"),
    }
}

#[test]
fn a_pasted_end_plate_takes_the_next_mark_and_can_be_redefined() {
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let id = run(&mut s, "frame.end_plate", json!({"faces": [top], "name": "Plates"}))["feature"].clone();
    run(&mut s, "timeline.copy", json!({"features": [id]}));
    let copy = run(&mut s, "timeline.paste", json!({}))["pasted"][0]["id"].as_u64().unwrap();
    // Picked now: the plates have cut the post back, so its faces are numbered afresh.
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    assert_eq!((end_plate_mark(&s, id.as_u64().unwrap()), end_plate_mark(&s, copy)), ("EP-1".to_string(), "EP-2".to_string()));
    // Redefined with its own mark, as the editor once sent it: the copy's mark is its own.
    let params = json!({"faces": [bottom], "mark": end_plate_mark(&s, copy)});
    run(&mut s, "timeline.redefine", json!({"feature": copy, "command": "frame.end_plate", "params": params}));
    assert_eq!(end_plate_mark(&s, copy), "EP-2");
}

#[test]
fn a_cloned_end_plate_takes_the_next_mark() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Post path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Post path", "name": "Post member", "body_name": "Post", "profile": tube()}));
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    run(&mut s, "frame.end_plate", json!({"faces": [top]}));
    let new = run(&mut s, "component.paste_new", json!({"component": part, "translate": [100, 0, 0]}))["component"].as_u64().unwrap();
    let marks: Vec<(u64, String)> = s
        .doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::FrameEndPlate { mark, .. } => Some((f.component, mark.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(marks, [(part, "EP-1".to_string()), (new, "EP-2".to_string())]);
}

#[test]
fn end_plate_timeline_edit_leaves_mark_variant_and_ends_to_redefine() {
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let id = run(&mut s, "frame.end_plate", json!({"faces": [top]}))["feature"].clone();
    for set in [json!({"mark": "EP-9"}), json!({"ends": []})] {
        let before = s.doc.to_json();
        let e = s.execute("timeline.edit", &json!({"feature": id, "set": set})).unwrap_err().to_string();
        assert!(e.contains("timeline.redefine"), "{set}: {e}");
        assert_eq!(s.doc.to_json(), before);
    }
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"plate.thickness": "12 mm"}}));
}

#[test]
fn an_end_plate_on_a_coped_ends_set_back_face_is_refused() {
    // v's coped bottom end sits on h's flat at y = 20, its slivers reaching down to y = 14 in h's
    // radii: the flat is set back from the member's end, so no plate goes there. v's plain top
    // end takes one.
    let mut s = coped_or_not(true, true);
    let st = s.model.state();
    let v = st.body("V").unwrap();
    let on = solidcraft_doc::appearance::faces_within(v, solidcraft_kernel::api::Vec3::new(218.5, 20.0, 0.0), 1e-6);
    let index = on.iter().copied().find(|i| v.body.planar_face(*i).is_some_and(|pl| pl.normal().y < -0.999));
    let index = index.unwrap_or_else(|| panic!("no flat face at the coped end: {on:?}"));
    let step = json!({"body": "V", "index": index, "face": [218.5, 20.0, 0.0]});
    let before = s.doc.to_json();
    let e = s.execute("frame.end_plate", &json!({"faces": [step]})).unwrap_err().to_string();
    assert!(e.contains("not an end of the member"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    let top = face_pick(&s, "V", [218.5, 100.0, 0.0], [0.0, 1.0, 0.0]);
    let r = run(&mut s, "frame.end_plate", json!({"faces": [top]}));
    assert_eq!(r["left_out"], json!([]), "{r}");
}

#[test]
fn end_plate_hostile_params_never_panic() {
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    let plate = |t: Value| json!({"x0": -40, "x1": 40, "y0": -40, "y1": 40, "thickness": t});
    let hundred: Vec<Value> = (0..100).map(|i| json!({"x": i, "y": 0})).collect();
    let (mut one, mut also_one) = (top.clone(), bottom.clone());
    one["number"] = json!(1);
    also_one["number"] = json!(1);
    let bad = [
        json!({}),
        json!({"faces": []}),
        json!({"faces": vec![top.clone(); 300]}),
        json!({"faces": [top.clone()], "plate": plate(json!("NaN"))}),
        json!({"faces": [top.clone()], "plate": plate(json!(1e308))}),
        json!({"faces": [top.clone()], "plate": plate(json!("1e308 mm"))}),
        json!({"faces": [top.clone()], "plate": plate(json!(-5))}),
        json!({"faces": [top.clone()], "plate": plate(json!(0))}),
        json!({"faces": [top.clone()], "holes": hundred}),
        json!({"faces": [top.clone()], "bogus": 1}),
        json!({"faces": [top.clone()], "plate": {"x0": -40, "x1": 40, "y0": -40, "y1": 40, "thickness": 10, "bogus": 1}}),
        json!({"faces": [top.clone()], "bolt": "wide"}),
        json!({"faces": [top.clone()], "bolt": -16, "holes": [{"x": 0, "y": 30}]}),
        json!({"faces": [top.clone()], "holes": [{"x": 1e308, "y": 0}]}),
        json!({"faces": [top.clone()], "holes": [{"x": 0, "y": 0}, {"x": 1, "y": 0}]}),
        json!({"faces": [top.clone()], "mark": ""}),
        json!({"faces": [top.clone()], "mark": "M".repeat(65)}),
        json!({"faces": [json!({"face": top["face"], "body": "Post", "index": top["index"], "number": 0})]}),
        json!({"faces": [json!({"face": top["face"], "body": "Post", "index": top["index"], "number": 1_000_001})]}),
        json!({"faces": [top.clone()], "direction": "sideways"}),
        json!({"faces": [{"face": [1e308, 0, 0], "body": "Post", "index": 0}]}),
        json!({"faces": [{"face": [0, 0, 300], "body": "Post", "index": u64::MAX}]}),
        json!({"faces": [one, also_one]}),
        json!({"faces": [top.clone()], "face_plate": {"x0": -40, "x1": 40, "y0": -40, "y1": 40, "thickness": 1e308}}),
        json!({"faces": [top.clone()], "plate": {"x0": -40, "x1": 40, "y0": -40, "y1": 40, "thickness": 10, "edge_limit": -1}}),
        json!({"faces": [top.clone()], "plate": {"x0": -40, "x1": 40, "y0": -40, "y1": 40, "thickness": 10, "edge_limit": "NaN"}}),
        json!({"faces": [top.clone()], "face_plate": {"x0": -40, "x1": 40, "y0": -40, "y1": 40, "thickness": 10, "edge_limit": "-2 mm"}}),
    ];
    for p in bad {
        let before = s.doc.to_json();
        match s.execute("frame.end_plate", &p) {
            Err(crate::EngineError::Internal(..)) | Ok(_) => panic!("{p} should be refused, not panic or pass"),
            Err(_) => {}
        }
        assert_eq!(s.doc.to_json(), before, "{p} changed the design");
    }
    for p in [json!({}), json!({"feature": "nothing"}), json!({"feature": 1e308}), json!({"feature": "Post member", "plate": "both"})] {
        match s.execute("frame.end_plate.inspect", &p) {
            Err(crate::EngineError::Internal(..)) | Ok(_) => panic!("{p} should be refused"),
            Err(_) => {}
        }
    }
}

#[test]
fn redefining_a_trim_in_a_turned_component_reads_its_world_plane_as_the_command_did() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BarLine"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[100, 0, 0], [300, 0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.create", json!({"name": "Frame", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Frame:1", "axis": [0, 0, 1], "angle": "90 deg", "translate": [40, 70, 0], "capture": true}));
    run(&mut s, "frame.member", json!({"sketch": "BarLine", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Bar"}));
    let params = json!({"members": ["Bar"], "to": {"plane": {"origin": [160, 0, 0], "normal": [1, 0, 0]}}});
    let trim = run(&mut s, "frame.trim", params.clone())["feature"].as_u64().unwrap();
    let made = s.doc.feature(trim).unwrap().kind.clone();
    run(&mut s, "timeline.redefine", json!({"feature": trim, "command": "frame.trim", "params": params}));
    assert_eq!(s.doc.feature(trim).unwrap().kind, made);
}

/// Column `C` (an I-beam 200 x 200, web 8, flanges 12) along Y at x 600, turned so a flange faces
/// −X at x 500, and the 40 tube `B` along X from the origin to it, turned the same way so its
/// plate's x runs across the flange. With `B`'s end at x 500, picked.
fn beam_onto_column() -> (Session, Value) {
    beam_onto_column_turned("90 deg")
}

/// [`beam_onto_column`] with the column turned by `angle`: by 0 its flange tips face −X at x 500,
/// its web at x 596.
fn beam_onto_column_turned(angle: &str) -> (Session, Value) {
    let mut s = Session::default();
    let column = json!({"kind": "i_beam", "height": 200, "width": 200, "web": 8, "flange": 12});
    for (name, line, profile) in [("C", json!([[600, -300], [600, 300]]), column), ("B", json!([[0, 0], [500, 0]]), tube())] {
        let path = format!("{name} path");
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": path}));
        run(&mut s, "sketch.line", json!({"points": line}));
        run(&mut s, "sketch.finish", json!({}));
        let angle = if name == "C" { angle } else { "90 deg" };
        run(&mut s, "frame.member", json!({"sketch": path, "profile": profile, "body_name": name, "angle": angle}));
    }
    let c = measured(&mut s, "C");
    assert!((c.2[0] - 500.0).abs() < 1e-6 && (c.2[2] + 100.0).abs() < 1e-6, "{c:?}");
    let end = face_pick(&s, "B", [500.0, 18.5, 0.0], [1.0, 0.0, 0.0]);
    (s, end)
}

/// Four Ø22 mating holes beside the column's web (the web and its root radii reach 12 from the
/// middle, the flange 100), on a 160 x 120 plate.
fn mating_params(end: &Value) -> Value {
    json!({"faces": [end], "name": "Plates",
        "plate": {"x0": -80, "x1": 80, "y0": -60, "y1": 60, "thickness": 10},
        "holes": [{"x": 50, "y": 30}, {"x": -50, "y": 30}, {"x": 50, "y": -30}, {"x": -50, "y": -30}],
        "mating": {"hole": 22}})
}

/// The mating surface of Endplate Connector `name`.
fn mating_of(s: &Session, name: &str) -> Option<solidcraft_doc::end_plate::Mating> {
    match &s.doc.features.iter().find(|f| f.name == name).unwrap().kind {
        solidcraft_doc::FeatureKind::FrameEndPlate { mating, .. } => mating.clone(),
        k => panic!("{k:?}"),
    }
}

const VERDICTS: [&str; 7] = ["flat", "root_radius", "corner_radius", "behind", "off", "open", "proud"];

#[test]
fn end_plate_mating_cuts_the_column_and_inspect_lists_its_kind() {
    let (mut s, end) = beam_onto_column();
    let before = measured(&mut s, "C").1;
    let id = run(&mut s, "frame.end_plate", mating_params(&end))["feature"].clone();
    let mating = mating_of(&s, "Plates").unwrap();
    assert_eq!((mating.hole.as_deref(), &*mating.slot, &*mating.hole_top), (Some("22"), "0 mm", "0 mm"));
    // One wall: the flange loses four Ø22 holes 12 deep.
    let lost = before - measured(&mut s, "C").1;
    let want = 4.0 * PI * 11.0 * 11.0 * 12.0;
    assert!(rel(lost, want) < 1e-3, "{lost} vs {want}");
    // Without a kind asked for, no kind's scan lines or clearances: the counts and verdicts only.
    let r = run(&mut s, "frame.end_plate.inspect", json!({"feature": id}));
    let k = &r["mating"][0];
    assert!(k["lines"].as_array().unwrap().is_empty(), "{k}");
    assert!(k["holes"].as_array().unwrap().iter().all(|h| h["state"] == "clear" && h["clearance"].is_null()), "{k}");
    assert_eq!(k["conflicts"], 0, "{k}");
    let r = run(&mut s, "frame.end_plate.inspect", json!({"feature": id, "mating_kind": 0}));
    let kinds = r["mating"].as_array().unwrap();
    assert_eq!(kinds.len(), 1, "{r}");
    let k = &kinds[0];
    assert!(k["label"].as_str().unwrap().contains("flange"), "{k}");
    assert_eq!(k["ends"], json!([1]));
    assert!((f(&k["thickness"]) - 12.0).abs() < 1e-6 && k["tube"] == false && k["taper"] == false && f(&k["gap"]).abs() < 1e-6, "{k}");
    assert_eq!(k["conflicts"], 0, "{k}");
    assert!(!k["outline"].as_array().unwrap().is_empty(), "{k}");
    assert_eq!(k["holes"].as_array().unwrap().len(), 4);
    for h in k["holes"].as_array().unwrap() {
        // Each rim, 39 from the middle, clears the web's 12 by about 27.
        assert_eq!(h["state"], "clear", "{k}");
        assert!((26.0..28.5).contains(&f(&h["clearance"])), "{h}");
    }
    let plate: Vec<&str> = k["plate"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(!plate.is_empty() && plate.iter().all(|v| VERDICTS.contains(v)), "{plate:?}");
    // The scan lines, both ways, see the web behind the flange.
    let lines = k["lines"].as_array().unwrap();
    assert!((4..=64).contains(&lines.len()), "{}", lines.len());
    let runs: Vec<&Value> = lines.iter().flat_map(|l| l["runs"].as_array().unwrap()).collect();
    assert!(runs.iter().all(|r| VERDICTS.contains(&r["verdict"].as_str().unwrap()) && (0.0..=1.0).contains(&f(&r["at"]))), "{lines:?}");
    assert!(runs.iter().any(|r| r["verdict"] == "behind"), "{lines:?}");
    // No conflict: no check line names the end.
    assert!(r["checks"].as_array().unwrap().iter().all(|c| !c["text"].as_str().unwrap().starts_with("EP-1.1:")), "{r}");
}

#[test]
fn end_plate_edits_keep_the_mating_surface() {
    let (mut s, end) = beam_onto_column();
    run(&mut s, "frame.end_plate", mating_params(&end));
    let mating = mating_of(&s, "Plates");
    assert!(mating.is_some());
    run(&mut s, "timeline.edit", json!({"feature": "Plates", "set": {"plate.thickness": "12 mm"}}));
    assert_eq!(mating_of(&s, "Plates"), mating);
    // A redefine that doesn't mention it keeps it; null takes it off.
    let mut params = mating_params(&end);
    params.as_object_mut().unwrap().remove("mating");
    params.as_object_mut().unwrap().remove("name");
    let redefine = |s: &mut Session, params: &Value| {
        run(s, "timeline.redefine", json!({"feature": "Plates", "command": "frame.end_plate", "params": params}));
    };
    redefine(&mut s, &params);
    assert_eq!(mating_of(&s, "Plates"), mating);
    params["mating"] = Value::Null;
    redefine(&mut s, &params);
    assert_eq!(mating_of(&s, "Plates"), None);
    // Given again, then a face plate instead: the face plate unticks it.
    params["mating"] = json!({"hole": 22});
    redefine(&mut s, &params);
    assert_eq!(mating_of(&s, "Plates"), mating);
    params.as_object_mut().unwrap().remove("mating");
    params["face_plate"] = json!({"x0": -80, "x1": 80, "y0": -60, "y1": 60, "thickness": 8});
    redefine(&mut s, &params);
    assert_eq!(mating_of(&s, "Plates"), None);
}

/// In an inch design a mating hole of `1 - w` is 1 in less `w` (0.2 in), as the rebuild reads it: the
/// command accepts it, and the flange loses four holes of 0.8 in (20.32 mm), not a refusal for
/// 1 mm less 5.08 mm.
#[test]
fn end_plate_mating_sizes_beside_a_parameter_read_in_the_designs_unit() {
    let (mut s, end) = beam_onto_column();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
    let before = measured(&mut s, "C").1;
    run(
        &mut s,
        "frame.end_plate",
        json!({"faces": [end], "name": "Plates",
            "plate": {"x0": "-80 mm", "x1": "80 mm", "y0": "-60 mm", "y1": "60 mm", "thickness": "10 mm"},
            "holes": [{"x": "50 mm", "y": "30 mm"}, {"x": "-50 mm", "y": "30 mm"}, {"x": "50 mm", "y": "-30 mm"}, {"x": "-50 mm", "y": "-30 mm"}],
            "mating": {"hole": "1 - w"}}),
    );
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    assert_eq!(mating_of(&s, "Plates").and_then(|m| m.hole), Some("1 - w".into()));
    let lost = before - measured(&mut s, "C").1;
    let want = 4.0 * PI * 10.16 * 10.16 * 12.0;
    assert!(rel(lost, want) < 1e-3, "{lost} vs {want}");
}

/// Mating numbers that won't do never drop the holes silently: a size out of range is a warning
/// line, an expression that won't evaluate (a deleted parameter) fails the connector.
#[test]
fn end_plate_mating_sizes_that_dont_evaluate_say_so() {
    let (mut s, end) = beam_onto_column();
    let id = run(&mut s, "frame.end_plate", mating_params(&end))["feature"].as_u64().unwrap();
    let cut = measured(&mut s, "C").1;
    run(&mut s, "timeline.edit", json!({"feature": "Plates", "set": {"mating.hole": "0 mm"}}));
    let r = s.model.result(id).unwrap();
    assert!(r.error.is_none(), "{:?}", r.error);
    let warning = r.warning.clone().unwrap_or_default();
    assert!(warning.contains("EP-1: the mating holes' sizes don't evaluate"), "{warning}");
    let r = run(&mut s, "frame.end_plate.inspect", json!({"feature": "Plates"}));
    let line = r["checks"].as_array().unwrap().iter().find(|c| c["text"].as_str().unwrap().starts_with("EP-1: the mating holes' sizes"));
    assert_eq!(line.map(|c| (&c["level"], &c["mating"], c.get("kind"))), Some((&json!("warn"), &json!(true), None)), "{r}");
    // Nothing is cut while it says so.
    assert!(measured(&mut s, "C").1 > cut + 1.0, "no holes are cut");
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "22 mm"}));
    run(&mut s, "timeline.edit", json!({"feature": "Plates", "set": {"mating.hole": "D"}}));
    assert!(s.model.result(id).unwrap().error.is_none());
    s.doc_mut().params.retain(|p| p.name != "D");
    s.refresh();
    let error = s.model.result(id).unwrap().error.clone().unwrap_or_default();
    assert!(error.contains('D'), "a deleted parameter fails the connector: {error:?}");
}

/// A design opened with the model its file keeps has no mating report until the connector
/// evaluates again: inspect finds the mating faces anyway.
#[test]
fn end_plate_inspect_after_a_cache_load_finds_the_mating_faces() {
    let (mut s, end) = beam_onto_column();
    let id = run(&mut s, "frame.end_plate", mating_params(&end))["feature"].as_u64().unwrap();
    let saved = s.model.saved(&s.doc).unwrap();
    let mut opened = Session::opened(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), Some(&saved));
    assert!(opened.model.result(id).unwrap().state.mating_report(id).is_none(), "read back from the cache");
    let r = run(&mut opened, "frame.end_plate.inspect", json!({"feature": id}));
    let kinds = r["mating"].as_array().unwrap();
    assert_eq!(kinds.len(), 1, "{r}");
    assert!(kinds[0]["holes"].as_array().unwrap().iter().all(|h| h["state"] == "clear"), "{r}");
}

/// A tube trimmed to a column's flange tips, its web 96 behind, with a face plate and no Mating
/// Surface: inspect gives what the plates face beside them, the web between its root radii (160
/// by the column's 600) and the two flange tips (12 by 600), in plate mm.
#[test]
fn end_plate_inspect_gives_the_faces_beside_a_plate_trimmed_to_the_flange_tips() {
    let (mut s, end) = beam_onto_column_turned("0 deg");
    let plate = json!({"x0": -60, "x1": 60, "y0": -60, "y1": 60, "thickness": 10});
    run(&mut s, "frame.end_plate", json!({"faces": [end], "name": "Plates", "plate": plate, "face_plate": plate, "holes": [{"x": 0, "y": 0}]}));
    let r = run(&mut s, "frame.end_plate.inspect", json!({"feature": "Plates"}));
    assert_eq!(r["mating"], json!([]), "{r}");
    let span = |l: &Value, i: usize| {
        let v: Vec<f64> = l.as_array().unwrap().iter().map(|p| f(&p[i])).collect();
        v.iter().copied().fold(f64::NEG_INFINITY, f64::max) - v.iter().copied().fold(f64::INFINITY, f64::min)
    };
    let mut extents: Vec<(f64, f64)> = r["beside"].as_array().unwrap().iter().map(|l| (span(l, 0), span(l, 1))).collect();
    extents.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(extents.len(), 3, "{extents:?}");
    let want = [(12.0, 600.0), (12.0, 600.0), (160.0, 600.0)];
    assert!(extents.iter().zip(want).all(|(a, b)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3), "{extents:?}");
}

#[test]
fn end_plate_face_and_mating_together_are_refused() {
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let face_plate = json!({"x0": -40, "x1": 40, "y0": -40, "y1": 40, "thickness": 8});
    let both = json!({"faces": [top], "face_plate": face_plate, "mating": {"hole": 18}, "name": "Plates"});
    let before = s.doc.to_json();
    let e = s.execute("frame.end_plate", &both).unwrap_err().to_string();
    assert!(e.contains("a connector has a face plate or a mating surface, not both"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    // Nor by an edit of a type with a face plate, nor a redefine giving both.
    run(&mut s, "frame.end_plate", json!({"faces": [top], "face_plate": face_plate, "name": "Plates"}));
    let mating = json!({"slot": "0 mm", "hole_top": "0 mm", "hole_bottom": "0 mm"});
    for (cmd, p) in [
        ("timeline.edit", json!({"feature": "Plates", "set": {"mating": mating}})),
        ("timeline.redefine", json!({"feature": "Plates", "command": "frame.end_plate", "params": both})),
    ] {
        let before = s.doc.to_json();
        let e = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(e.contains("a face plate or a mating surface, not both"), "{cmd}: {e}");
        assert_eq!(s.doc.to_json(), before, "{cmd}");
    }
}

/// A face plate with `"mating": null` (what the editor sends once Face Plate unticks the Mating
/// Surface) is taken: a face plate, no Mating Surface.
#[test]
fn end_plate_face_plate_with_mating_null_is_accepted() {
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let face_plate = json!({"x0": -40, "x1": 40, "y0": -40, "y1": 40, "thickness": 8});
    run(&mut s, "frame.end_plate", json!({"faces": [top], "face_plate": face_plate, "mating": null, "name": "Plates"}));
    assert_eq!(mating_of(&s, "Plates"), None);
    assert!(rel(measured(&mut s, "EP-1.1 FP").1, 80.0 * 80.0 * 8.0) < 0.1, "the face plate is built");
}

/// Three ends of `EP-1` (Plates) on two tube posts, 12 thick with an M12 hole, the second plate
/// renamed.
fn three_end_plates() -> Session {
    let mut s = two_posts(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    let top2 = face_pick(&s, "Post2", [218.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let p = json!({"faces": [top, bottom, top2], "name": "Plates", "plate": end_plate_80(12.0), "holes": [{"x": 0, "y": 30}], "bolt": 12});
    run(&mut s, "frame.end_plate", p);
    run(&mut s, "body.rename", json!({"body": "EP-1.2", "name": "Brace plate"}));
    s
}

#[test]
fn end_plate_split_moves_ends_and_renames_in_one_undo() {
    let mut s = three_end_plates();
    let source = s.doc.features.iter().position(|f| f.name == "Plates").unwrap();
    let was = s.doc.features[source].id;
    let r = run(&mut s, "frame.end_plate.split", json!({"feature": "Plates", "ends": [2, 3]}));
    assert_eq!((&r["mark"], &r["would_fail"]), (&json!("EP-2"), &json!([])), "{r}");
    let id = r["feature"].as_u64().unwrap();
    // The new type comes right after the one it was split from, with a copy of every type field.
    assert_eq!(s.doc.feature_index(id), Some(source + 1));
    let type_of = |s: &Session, id: u64| match s.doc.feature(id).unwrap().kind.clone() {
        solidcraft_doc::FeatureKind::FrameEndPlate { mark, ends, plate, holes, bolt, slot, face, mating, direction, variant } => (
            (mark, ends.iter().map(|e| e.number).collect::<Vec<_>>()),
            format!("{variant:?} {plate:?} {holes:?} {bolt:?} {slot:?} {face:?} {mating:?} {direction:?}"),
        ),
        k => panic!("{k:?}"),
    };
    let (old, new) = (type_of(&s, was), type_of(&s, id));
    assert_eq!((old.0, new.0), (("EP-1".to_string(), vec![1]), ("EP-2".to_string(), vec![2, 3])));
    assert_eq!(old.1, new.1);
    // The moved plates take the new mark; a renamed one keeps its name. Each is 12 thick with a
    // Ø14 hole.
    assert_eq!(plate_names(&mut s), ["EP-1.1", "Brace plate", "EP-2.3"]);
    assert!(rel(measured(&mut s, "EP-2.3").1, (80.0 * 80.0 - PI * 7.0 * 7.0) * 12.0) < 1e-6);
    // One undo step puts it back.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(plate_names(&mut s), ["EP-1.1", "Brace plate", "EP-1.3"]);
    assert_eq!(s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::FrameEndPlate { .. })).count(), 1);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(plate_names(&mut s), ["EP-1.1", "Brace plate", "EP-2.3"]);
    // A later feature that used a moved plate's old name is reported, as an edit reports it.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.move", json!({"bodies": ["EP-1.3"], "translate": [0, 0, 10], "name": "Lift"}));
    let r = run(&mut s, "frame.end_plate.split", json!({"feature": "Plates", "ends": [3]}));
    assert_eq!(r["would_fail"], json!(["Lift"]), "{r}");
}

/// #43213: what is set on a plate goes with it to the new type, on its face plate and on a plate with a name of its
/// own too: material, colour, a painted face, a mass given by hand, hidden, selected and a named selection of a
/// face. The plate that stays keeps its own. One undo step takes it all back.
#[test]
fn end_plate_split_carries_what_is_set_on_the_plates() {
    let mut s = two_posts(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bottom = face_pick(&s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]);
    let top2 = face_pick(&s, "Post2", [218.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let p =
        json!({"faces": [top, bottom, top2], "name": "Plates", "plate": end_plate_80(12.0), "face_plate": end_plate_80(8.0), "direction": "outward"});
    run(&mut s, "frame.end_plate", p);
    run(&mut s, "body.rename", json!({"body": "EP-1.2", "name": "Brace plate"}));
    for (body, material) in [("EP-1.1", "Aluminum"), ("Brace plate", "Brass"), ("EP-1.3", "Steel"), ("EP-1.3 FP", "Copper")] {
        run(&mut s, "material.assign", json!({"bodies": [body], "material": material}));
    }
    run(&mut s, "appearance.assign", json!({"bodies": ["EP-1.3"], "color": "#112233"}));
    // The outer side of the third end's plate: 12 above the post, under its face plate; and the second end's.
    let side = face_pick(&s, "EP-1.3", [240.0, 0.0, 306.0], [1.0, 0.0, 0.0]);
    let own = face_pick(&s, "Brace plate", [40.0, 0.0, -6.0], [1.0, 0.0, 0.0]);
    run(&mut s, "appearance.assign", json!({"faces": [side["face"]], "color": "#ff0000"}));
    run(&mut s, "body.mass", json!({"body": "EP-1.3 FP", "mass": 2.5}));
    let item = |pick: &Value| json!({"type": "face", "body": pick["body"], "index": pick["index"], "point": pick["face"]});
    run(&mut s, "named_selection.save", json!({"name": "Sides", "items": [item(&side), item(&own), {"type": "body", "name": "EP-1.3"}]}));
    run(&mut s, "browser.visibility", json!({"items": ["EP-1.3"], "visible": false}));
    run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "EP-1.3"}, {"type": "body", "name": "EP-1.1"}]}));

    let check = |s: &mut Session, plate: &str, when: &str| {
        let fp = format!("{plate} FP");
        for (body, material) in [("EP-1.1", "Aluminum"), ("Brace plate", "Brass"), (plate, "Steel"), (fp.as_str(), "Copper")] {
            assert!(s.model.state().body(body).is_some(), "{when}: {body}");
            assert_eq!(s.doc.body_material(body), material, "{when}: {body}");
        }
        assert_eq!(
            s.doc.appearances.bodies.iter().map(|(body, look)| (body.as_str(), look.hex())).collect::<Vec<_>>(),
            [(plate, "#112233".to_string())],
            "{when}"
        );
        assert_eq!(s.doc.body_masses.iter().map(|(body, mass)| (body.as_str(), *mass)).collect::<Vec<_>>(), [(fp.as_str(), 2.5)], "{when}");
        assert_eq!(s.visibility.hidden_bodies, [plate], "{when}");
        let state = s.model.state();
        let painted = s.doc.face_colors(state.body(plate).unwrap());
        assert_eq!(painted.iter().map(|(_, look)| look.hex()).collect::<Vec<_>>(), ["#ff0000"], "{when}");
        let applied = run(s, "named_selection.apply", json!({"selection": "Sides"}));
        assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(3), Some(0)), "{when}: {applied}");
    };
    check(&mut s, "EP-1.3", "before");
    run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "EP-1.3"}, {"type": "body", "name": "EP-1.1"}]}));
    let undo = s.undo.len();
    let r = run(&mut s, "frame.end_plate.split", json!({"feature": "Plates", "ends": [2, 3]}));
    assert_eq!((&r["mark"], &r["would_fail"]), (&json!("EP-2"), &json!([])), "{r}");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    assert_eq!(s.selection.iter().filter_map(crate::Sel::body_name).collect::<Vec<_>>(), ["EP-2.3", "EP-1.1"]);
    check(&mut s, "EP-2.3", "split");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plates.sc");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    check(&mut opened, "EP-2.3", "opened");
    run(&mut s, "edit.undo", json!({}));
    check(&mut s, "EP-1.3", "undone");
    run(&mut s, "edit.redo", json!({}));
    check(&mut s, "EP-2.3", "redone");
}

/// Three ends of the posts of [`two_posts`], picked: the top and the bottom of one, the top of the other.
fn three_ends(s: &Session) -> [Value; 3] {
    [
        face_pick(s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]),
        face_pick(s, "Post", [18.5, 0.0, 0.0], [0.0, 0.0, -1.0]),
        face_pick(s, "Post2", [218.5, 0.0, 300.0], [0.0, 0.0, 1.0]),
    ]
}

/// An unrelated body is called `EP-2.3`, made before the connector or after it. The type an end moves to gets a mark
/// whose plate names are free, so every plate is built and takes its settings along, and that body stays as it is.
#[test]
fn end_plate_split_takes_a_mark_no_body_is_called_after() {
    for before in [true, false] {
        let mut s = two_posts(tube());
        let ends = three_ends(&s);
        let body = json!({"corner": [600, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "EP-2.3"});
        if before {
            run(&mut s, "solid.box", body.clone());
        }
        run(&mut s, "frame.end_plate", json!({"faces": ends, "name": "Plates", "plate": end_plate_80(12.0)}));
        if !before {
            run(&mut s, "solid.box", body);
        }
        for (body, material) in [("EP-2.3", "Brass"), ("EP-1.3", "Steel"), ("EP-1.2", "Copper")] {
            run(&mut s, "material.assign", json!({"bodies": [body], "material": material}));
        }
        run(&mut s, "body.mass", json!({"body": "EP-2.3", "mass": 1.5}));
        run(&mut s, "body.mass", json!({"body": "EP-1.3", "mass": 2.5}));
        let r = run(&mut s, "frame.end_plate.split", json!({"feature": "Plates", "ends": [2, 3]}));
        assert_eq!((&r["mark"], &r["would_fail"]), (&json!("EP-3"), &json!([])), "{r}");
        let mut made: Vec<(String, String)> =
            s.model.state().bodies.iter().filter(|b| !b.name.starts_with("Post")).map(|b| (b.name.clone(), s.doc.body_material(&b.name))).collect();
        made.sort();
        let want = [("EP-1.1", "Default"), ("EP-2.3", "Brass"), ("EP-3.2", "Copper"), ("EP-3.3", "Steel")];
        assert_eq!(made, want.map(|(name, material)| (name.to_string(), material.to_string())), "box first: {before}");
        assert!((measured(&mut s, "EP-2.3").1 - 1000.0).abs() < 1e-6, "the box");
        let masses: Vec<(&str, f64)> = s.doc.body_masses.iter().map(|(body, mass)| (body.as_str(), *mass)).collect();
        assert_eq!(masses, [("EP-2.3", 1.5), ("EP-3.3", 2.5)]);
    }
}

/// A new connector without a mark of its own steps over the names of bodies too, so no end is left out. A mark the
/// user gives is taken as given: the end whose plate has no free name is skipped and named, as before.
#[test]
fn a_new_end_plate_takes_a_mark_no_body_is_called_after() {
    let mut s = two_posts(tube());
    let ends = three_ends(&s);
    run(&mut s, "solid.box", json!({"corner": [600, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "EP-1.2"}));
    let r = run(&mut s, "frame.end_plate", json!({"faces": ends}));
    assert_eq!((&r["created_bodies"], &r["warning"]), (&json!(["EP-2.1", "EP-2.2", "EP-2.3"]), &Value::Null), "{r}");
    run(&mut s, "edit.undo", json!({}));
    let r = run(&mut s, "frame.end_plate", json!({"faces": ends, "mark": "EP-1"}));
    assert_eq!(r["created_bodies"], json!(["EP-1.1", "EP-1.3"]), "{r}");
    assert!(r["warning"].as_str().unwrap().contains("another body is already named EP-1.2"), "{r}");
}

#[test]
fn end_plate_split_refuses_no_ends_every_end_and_unknown_numbers() {
    let mut s = three_end_plates();
    for (p, why) in [
        (json!({"feature": "Plates", "ends": []}), "name the ends"),
        (json!({"feature": "Plates", "ends": [1, 2, 3]}), "every end"),
        (json!({"feature": "Plates", "ends": [3, 1, 2, 3]}), "every end"),
        (json!({"feature": "Plates", "ends": [7]}), "no end 7"),
        (json!({"feature": "Post member", "ends": [1]}), "not an Endplate Connector"),
    ] {
        let before = s.doc.to_json();
        let e = s.execute("frame.end_plate.split", &p).unwrap_err().to_string();
        assert!(e.contains(why), "{p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
}

#[test]
fn end_plate_mating_hostile_params_never_panic() {
    let mut s = capped_post(tube());
    let top = face_pick(&s, "Post", [18.5, 0.0, 300.0], [0.0, 0.0, 1.0]);
    let bad = [
        json!("yes"),
        json!({"bogus": 1}),
        json!({"hole": "NaN"}),
        json!({"hole": -5}),
        json!({"hole": 0}),
        json!({"hole": "1e308 mm"}),
        json!({"hole": [1]}),
        json!({"slot": -1}),
        json!({"slot": 1e308}),
        json!({"hole_top": "wide"}),
        json!({"hole_top": -1}),
        json!({"hole_bottom": "1e9 mm"}),
    ];
    for m in bad {
        let p = json!({"faces": [top], "mating": m});
        let before = s.doc.to_json();
        match s.execute("frame.end_plate", &p) {
            Err(crate::EngineError::Internal(..)) | Ok(_) => panic!("{p} should be refused, not panic or pass"),
            Err(_) => {}
        }
        assert_eq!(s.doc.to_json(), before, "{p} changed the design");
    }
    // Nothing behind the post's plate: an info line, no holes, no error.
    run(&mut s, "frame.end_plate", json!({"faces": [top], "mating": {"hole": 18}, "name": "Plates"}));
    let r = run(&mut s, "frame.end_plate.inspect", json!({"feature": "Plates"}));
    let nothing = r["checks"].as_array().unwrap().iter().find(|c| c["text"] == "EP-1.1: nothing behind this plate");
    assert_eq!(nothing.map(|c| &c["level"]), Some(&json!("info")), "{r}");
    for p in [
        json!({}),
        json!({"feature": "Plates"}),
        json!({"feature": "Plates", "ends": [-1]}),
        json!({"feature": "Plates", "ends": [1e308]}),
        json!({"feature": "Plates", "ends": "all"}),
        json!({"feature": "Plates", "ends": vec![1; 300]}),
        json!({"feature": "Plates", "ends": [1], "bogus": 1}),
        json!({"feature": 1e308, "ends": [1]}),
    ] {
        let before = s.doc.to_json();
        match s.execute("frame.end_plate.split", &p) {
            Err(crate::EngineError::Internal(..)) | Ok(_) => panic!("{p} should be refused, not panic or pass"),
            Err(_) => {}
        }
        assert_eq!(s.doc.to_json(), before, "{p} changed the design");
    }
}

/// Lines `(id, start, end)` in the sketch `Layout`, and the Frame Member `X` on them, each member named by its
/// line's letter. The member on `a` is Steel and red, the one on `b` Brass.
fn crossing_tubes(lines: &[(&str, [i64; 2], [i64; 2])], corner: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Layout"}));
    for (id, start, end) in lines {
        run(&mut s, "sketch.line", json!({"points": [start, end], "ids": [id], "connect": false}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let mut params = crossing_params(corner);
    params["name"] = json!("X");
    run(&mut s, "frame.member", params);
    run(&mut s, "material.assign", json!({"bodies": ["A"], "material": "Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["A"], "color": "#d01c1c"}));
    if lines.iter().any(|l| l.0 == "b") {
        run(&mut s, "material.assign", json!({"bodies": ["B"], "material": "Brass"}));
    }
    s
}

fn crossing_params(corner: &str) -> Value {
    json!({"sketch": "Layout", "profile": tube(), "corner": corner, "names": {"a": "A", "b": "B", "c": "C", "d": "D"}})
}

/// Every body's material, and whether it is in `A`'s colour.
fn made_of(s: &Session) -> Vec<(String, String, bool)> {
    let looks = &s.doc.appearances.bodies;
    let row = |name: &str| (name.to_string(), s.doc.body_material(name), looks.contains_key(name) && looks.get(name) == looks.get("A"));
    let mut rows: Vec<_> = s.model.state().bodies.iter().map(|b| row(&b.name)).collect();
    rows.sort();
    rows
}

fn made_rows(want: &[(&str, &str, bool)]) -> Vec<(String, String, bool)> {
    want.iter().map(|(name, material, red)| (name.to_string(), material.to_string(), *red)).collect()
}

/// #42976: when an edit makes a crossing cut a tube in two, the new piece is made of what the tube on its line
/// is, in its colour: after a line made longer, a corner type switched on, a post moved in and a line drawn.
#[test]
fn a_piece_a_new_crossing_cuts_off_keeps_its_tubes_material_and_colour() {
    let cross = [("a", [-300, -200], [300, 200]), ("b", [-280, 200], [280, -200])];
    let move_b = |end: &str, to: [i64; 2]| ("sketch.move_point", json!({"sketch": "Layout", "point": format!("b.{end}"), "to": to}));
    let corner = |kind: &str| ("timeline.redefine", json!({"feature": "X", "command": "frame.member", "params": crossing_params(kind)}));
    let b_cut = [("A", "Steel", true), ("B", "Brass", false), ("B · A", "Brass", false)];
    let a_cut = [("A", "Steel", true), ("A · B", "Steel", true), ("B", "Brass", false)];
    let rail = ("a", [-300, 0], [300, 0]);
    let cases: [(Session, Vec<(&str, Value)>, &[(&str, &str, bool)]); 7] = [
        (crossing_tubes(&cross, "none"), vec![corner("mitre")], &b_cut),
        (crossing_tubes(&cross, "none"), vec![corner("butt")], &b_cut),
        (crossing_tubes(&cross, "none"), vec![corner("auto")], &b_cut),
        (crossing_tubes(&cross, "none"), vec![move_b("end", [420, -300]), corner("auto")], &a_cut),
        (crossing_tubes(&[rail, ("b", [400, -100], [400, 100])], "auto"), vec![move_b("start", [50, -100]), move_b("end", [50, 100])], &b_cut),
        (
            crossing_tubes(&[rail], "auto"),
            vec![("sketch.line", json!({"sketch": "Layout", "points": [[0, -400], [0, 400]], "ids": ["b"], "connect": false}))],
            &[("A", "Steel", true), ("A · Rect Tube 40x40x3", "Steel", true), ("Rect Tube 40x40x3", "Default", false)],
        ),
        (
            crossing_tubes(&[("a", [-300, 0], [300, 0]), ("c", [100, -400], [100, 400]), ("d", [0, -400], [0, 400])], "none"),
            vec![corner("auto")],
            &[("A", "Steel", true), ("A · C", "Steel", true), ("A · D", "Steel", true), ("C", "Default", false), ("D", "Default", false)],
        ),
    ];
    for (mut s, edits, want) in cases {
        for (command, params) in edits {
            run(&mut s, command, params);
        }
        assert_eq!(made_of(&s), made_rows(want));
    }
}

/// #42976: the design of the issue, in the window's way too: in the open sketch, with the later features rolled
/// back, by a point moved or dragged, or built after every command. Undo takes the piece's material
/// and colour back, a piece that comes back has what was chosen for it, and all of it is saved.
#[test]
fn a_piece_that_comes_back_keeps_what_was_chosen_for_it() {
    for (edit, drag) in [(None, false), (Some(json!({})), false), (Some(json!({})), true), (Some(json!({"restore_marker": false})), false)] {
        let how = format!("{edit:?}, dragged: {drag}");
        let mut s = crossing_tubes(&[("a", [-300, -200], [300, 200]), ("b", [-280, 200], [280, -200])], "auto");
        let (near, far) = ([280, -200], [420, -300]);
        let move_end = |s: &mut Session, from: [i64; 2], to: [i64; 2]| {
            if let Some(edit) = &edit {
                let mut edit = edit.clone();
                edit["sketch"] = json!("Layout");
                run(s, "sketch.edit", edit);
            }
            if drag {
                let half = [(from[0] + to[0]) / 2, (from[1] + to[1]) / 2];
                run(s, "sketch.drag", json!({"entity": "b.end", "from": from, "to": half, "live": true}));
                run(s, "sketch.drag", json!({"entity": "b.end", "from": half, "to": to, "live": true}));
                run(s, "sketch.drag_end", json!({}));
            } else {
                run(s, "sketch.move_point", json!({"sketch": "Layout", "point": "b.end", "to": to}));
            }
            if edit.is_some() {
                run(s, "sketch.finish", json!({}));
            }
        };
        // Named as drawn, before anything was chosen for it: `b` was cut from the start.
        let start = made_rows(&[("A", "Steel", true), ("B", "Brass", false), ("B · A", "Default", false)]);
        assert_eq!(made_of(&s), start);
        move_end(&mut s, near, far);
        let a_cut = |material: &str| made_rows(&[("A", "Steel", true), ("A · B", material, true), ("B", "Brass", false)]);
        assert_eq!(made_of(&s), a_cut("Steel"), "{how}");
        if edit.as_ref().is_none_or(|edit| edit.get("restore_marker").is_none()) {
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(made_of(&s), start);
            assert!(!s.doc.materials.contains_key("A · B") && !s.doc.appearances.bodies.contains_key("A · B"));
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(made_of(&s), a_cut("Steel"));
        }
        run(&mut s, "material.assign", json!({"bodies": ["A · B"], "material": "Aluminum"}));
        move_end(&mut s, far, near);
        // `b` is cut again, as it was when the design was made.
        assert!(s.model.state().body("A · B").is_none());
        move_end(&mut s, near, far);
        assert_eq!(made_of(&s), a_cut("Aluminum"), "{how}");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frame.sc");
        run(&mut s, "file.save_as", json!({"path": path}));
        run(&mut s, "doc.open", json!({"path": path}));
        assert_eq!(made_of(&s), a_cut("Aluminum"), "reopened");
    }
}

/// #42976: a design whose piece has the Default material, as an earlier version made it, keeps it when it is opened,
/// edited and when the piece is renamed; a tube named by hand gives its material to a piece cut off it.
#[test]
fn a_piece_an_older_design_has_keeps_the_default_material() {
    let mut s = crossing_tubes(&[("a", [-300, -200], [300, 200]), ("b", [-280, 200], [280, -200])], "auto");
    let was = made_rows(&[("A", "Steel", true), ("B", "Brass", false), ("B · A", "Default", false)]);
    assert_eq!(made_of(&s), was);
    run(&mut s, "body.rename", json!({"body": "A", "name": "Brace"}));
    s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let materials = |s: &Session| -> Vec<(String, String)> { made_of(s).into_iter().map(|(name, material, _)| (name, material)).collect() };
    let rows = |want: &[(&str, &str)]| -> Vec<(String, String)> { want.iter().map(|(n, m)| (n.to_string(), m.to_string())).collect() };
    let piece = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "Brace" && n != "B").unwrap();
    for open in [false, true] {
        if open {
            run(&mut s, "sketch.edit", json!({"sketch": "Layout"}));
        }
        run(&mut s, "sketch.move_point", json!({"sketch": "Layout", "point": "b.end", "to": if open { [260, -180] } else { [270, -190] }}));
        if open {
            run(&mut s, "sketch.finish", json!({}));
        }
        assert_eq!(materials(&s), rows(&[("B", "Brass"), (piece.as_str(), "Default"), ("Brace", "Steel")]), "in the open sketch: {open}");
    }
    run(&mut s, "body.rename", json!({"body": piece, "name": "Stub"}));
    assert_eq!(materials(&s), rows(&[("B", "Brass"), ("Brace", "Steel"), ("Stub", "Default")]));
    run(&mut s, "sketch.move_point", json!({"sketch": "Layout", "point": "b.end", "to": [420, -300]}));
    assert_eq!(materials(&s), rows(&[("B", "Brass"), ("Brace", "Steel"), ("Brace · B", "Steel")]));
}

/// #35163: a gap to a surface body of two faces meeting at a sharp corner trims the bar short of the face
/// it meets, instead of failing in the kernel's split.
#[test]
fn a_gap_to_a_sheet_with_a_sharp_corner_trims_short_of_it() {
    let mut s = Session::default();
    let bar = members_3d(&mut s, "Bar", &[([0.0, 0.0, 0.0], [100.0, 0.0, 0.0])]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(&mut s, "sketch.line", json!({"points": [[200, -100], [200, 100], [300, 100]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "L", "distance": 100, "direction": "symmetric", "body_name": "Sheet", "curves": ["l1", "l2"]}));
    run(&mut s, "frame.trim", json!({"members": bar, "to": {"body": "Sheet"}, "gap": 2}));
    // The sheet is a surface with no volume, so read the bar from the measure by itself.
    let m = run(&mut s, "inspect.measure", json!({}));
    let bar = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Bar").unwrap();
    let (end, volume) = (f(&bar["bbox"]["max"][0]), f(&bar["volume_mm3"]));
    assert!((end - 198.0).abs() < 1e-3, "the bar ends at x = {end}");
    assert!((volume - 2025.0 * 198.0).abs() < 1.0, "volume {volume}");
}

/// #35163: on a face at a slant the gap is off the face, as it is on a sheet of one flat face.
#[test]
fn a_gap_to_a_slanted_sheet_with_a_sharp_corner_is_off_the_face() {
    let mut s = Session::default();
    let bar = members_3d(&mut s, "Bar", &[([0.0, 0.0, 0.0], [100.0, 0.0, 0.0])]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(&mut s, "sketch.line", json!({"points": [[100, -100], [300, 100], [400, 100]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "L", "distance": 100, "direction": "symmetric", "body_name": "Sheet", "curves": ["l1", "l2"]}));
    run(&mut s, "frame.trim", json!({"members": bar, "to": {"body": "Sheet"}, "gap": 10}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let bar = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Bar").unwrap();
    let volume = f(&bar["volume_mm3"]);
    assert!((volume - 2025.0 * (200.0 - 10.0 * std::f64::consts::SQRT_2)).abs() < 1.0, "volume {volume}");
}

#[test]
fn frame_member_from_dxf_file_extrudes_selected_enclosed_areas() {
    use solidcraft_io::Geom2;
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
        [
            Geom2::Line(Vec2::new(x0, y0), Vec2::new(x1, y0)),
            Geom2::Line(Vec2::new(x1, y0), Vec2::new(x1, y1)),
            Geom2::Line(Vec2::new(x1, y1), Vec2::new(x0, y1)),
            Geom2::Line(Vec2::new(x0, y1), Vec2::new(x0, y0)),
        ]
    };
    let mut entities: Vec<(&str, Geom2)> = Vec::new();
    for g in rect(-20.0, -15.0, 20.0, 15.0) {
        entities.push(("PROFILE", g));
    }
    for g in rect(-15.0, -10.0, 15.0, 10.0) {
        entities.push(("PROFILE", g));
    }
    for g in rect(50.0, 50.0, 60.0, 60.0) {
        entities.push(("NOTES", g));
    }
    let dxf = solidcraft_io::write_dxf_entities(&entities, 4);

    let mut s = Session::default();
    // Inspect with layer filtering.
    let info = run(&mut s, "frame.profile_file.inspect", json!({"text": dxf, "file_name": "box.dxf", "layers": ["PROFILE"]}));
    assert_eq!(info["format"], "dxf");
    assert_eq!(info["layers"].as_array().unwrap().len(), 2);
    let regions = info["sketches"][0]["regions"].as_array().unwrap();
    assert_eq!(regions.len(), 2, "outer hollow wall + inner cavity: {info}");
    let wall = regions.iter().find(|r| r["depth"] == 0).unwrap();
    let cavity = regions.iter().find(|r| r["depth"] == 1).unwrap();
    assert!((wall["width"].as_f64().unwrap() - 40.0).abs() < 1e-2);
    assert!((wall["height"].as_f64().unwrap() - 30.0).abs() < 1e-2);
    assert!((wall["area"].as_f64().unwrap() - 600.0).abs() < 1.0);
    assert!((cavity["area"].as_f64().unwrap() - 600.0).abs() < 1.0);

    // Build a 200 mm frame path line and extrude ONLY the hollow outer wall (600 * 200 = 120,000 mm³).
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [200, 0]]}));
    run(&mut s, "sketch.finish", json!({}));

    let wall_idx = wall["index"].as_u64().unwrap();
    let cavity_idx = cavity["index"].as_u64().unwrap();
    run(
        &mut s,
        "frame.member",
        json!({
            "sketch": "Path",
            "profile_file": {"text": dxf, "file_name": "box.dxf", "layers": ["PROFILE"], "regions": [wall_idx]},
            "body_name": "HollowBox"
        }),
    );
    let hollow_vol = s.model.state().body("HollowBox").unwrap().body.volume_at(0.1).unwrap();
    assert!((hollow_vol - 120_000.0).abs() < 500.0, "expected 120000 mm³, got {hollow_vol}");

    // Select BOTH wall + cavity so they merge into a solid 40x30 bar (1200 * 200 = 240,000 mm³).
    run(
        &mut s,
        "frame.member",
        json!({
            "sketch": "Path",
            "profile_file": {"text": dxf, "file_name": "box.dxf", "layers": ["PROFILE"], "regions": [wall_idx, cavity_idx]},
            "body_name": "SolidBar"
        }),
    );
    let solid_vol = s.model.state().body("SolidBar").unwrap().body.volume_at(0.1).unwrap();
    assert!((solid_vol - 240_000.0).abs() < 500.0, "expected 240000 mm³, got {solid_vol}");

    // Unit override: 2x1 unit DXF read as inches -> 50.8 x 25.4 mm.
    let inch_ents: Vec<(&str, Geom2)> = rect(0.0, 0.0, 2.0, 1.0).into_iter().map(|g| ("0", g)).collect();
    let unitless_dxf = solidcraft_io::write_dxf_entities(&inch_ents, 0);
    let in_info = run(&mut s, "frame.profile_file.inspect", json!({"text": unitless_dxf, "file_name": "bar.dxf", "units": "in"}));
    let r0 = &in_info["sketches"][0]["regions"][0];
    assert!((r0["width"].as_f64().unwrap() - 50.8).abs() < 0.05);
    assert!((r0["height"].as_f64().unwrap() - 25.4).abs() < 0.05);
}

#[test]
fn frame_member_from_solidcraft_part_file_and_round_trip() {
    // Create an external SolidCraft part file (.scprt) with two profile sketches.
    let mut lib = Session::default();
    run(&mut lib, "sketch.create", json!({"plane": "XY", "name": "Rail Section"}));
    run(&mut lib, "sketch.rectangle.two_point", json!({"p0": [-25, -10], "p1": [25, 10]}));
    run(&mut lib, "sketch.rectangle.two_point", json!({"p0": [-15, -5], "p1": [15, 5]}));
    run(&mut lib, "sketch.finish", json!({}));

    run(&mut lib, "sketch.create", json!({"plane": "XY", "name": "Flat Bar"}));
    run(&mut lib, "sketch.rectangle.two_point", json!({"p0": [-12.5, -5], "p1": [12.5, 5]}));
    run(&mut lib, "sketch.finish", json!({}));

    let bytes = solidcraft_io::write_design(&lib.doc).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let part_path = dir.path().join("rails.scprt");
    std::fs::write(&part_path, &bytes).unwrap();
    let part_str = part_path.to_string_lossy().into_owned();

    let mut s = Session::default();
    let info = run(&mut s, "frame.profile_file.inspect", json!({"path": part_str}));
    assert_eq!(info["format"], "solidcraft");
    let sketches = info["sketches"].as_array().unwrap();
    assert_eq!(sketches.len(), 2, "{info}");
    let rail_sk = sketches.iter().find(|sk| sk["name"] == "Rail Section").unwrap();
    let rail_wall = rail_sk["regions"].as_array().unwrap().iter().find(|r| r["depth"] == 0).unwrap();
    assert!((rail_wall["area"].as_f64().unwrap() - 700.0).abs() < 1.0);

    // Create a 100 mm frame path and extrude the Rail Section from the external .scprt file.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0]]}));
    run(&mut s, "sketch.finish", json!({}));

    let wall_idx = rail_wall["index"].as_u64().unwrap();
    run(
        &mut s,
        "frame.member",
        json!({
            "sketch": "Path",
            "profile_file": {"path": part_str, "sketch": "Rail Section", "regions": [wall_idx]},
            "body_name": "Rail"
        }),
    );
    let vol = s.model.state().body("Rail").unwrap().body.volume_at(0.1).unwrap();
    assert!((vol - 70_000.0).abs() < 500.0, "expected 70000 mm³, got {vol}");

    // Delete the external .scprt file and verify the saved design still reopens and evaluates identically.
    drop(dir);
    let saved = solidcraft_io::write_design(&s.doc).unwrap();
    let reopened = solidcraft_io::read_design(&saved).unwrap();
    let s2 = Session::new(reopened);
    let vol2 = s2.model.state().body("Rail").unwrap().body.volume_at(0.1).unwrap();
    assert!((vol2 - 70_000.0).abs() < 500.0, "reopened custom section volume: {vol2}");
}

#[test]
fn frame_profile_file_hostile_params_never_panic() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0]]}));
    run(&mut s, "sketch.finish", json!({}));

    for p in [
        json!({}),
        json!({"path": ""}),
        json!({"path": "/definitely/does/not/exist/section.dxf"}),
        json!({"text": ""}),
        json!({"text": "not a valid dxf or json"}),
        json!({"text": "0\nEOF\n", "units": "lightyears"}),
        json!({"text": "0\nEOF\n", "layers": [123]}),
    ] {
        match s.execute("frame.profile_file.inspect", &p) {
            Err(crate::EngineError::Internal(..)) | Ok(_) => panic!("inspect {p} should be refused cleanly"),
            Err(_) => {}
        }
    }

    let valid_dxf = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
0\nLINE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n20\n21\n0\n31\n0\n\
0\nLINE\n8\n0\n10\n20\n20\n0\n30\n0\n11\n20\n21\n10\n31\n0\n\
0\nLINE\n8\n0\n10\n20\n20\n10\n30\n0\n11\n0\n21\n10\n31\n0\n\
0\nLINE\n8\n0\n10\n0\n20\n10\n30\n0\n11\n0\n21\n0\n31\n0\n\
0\nENDSEC\n0\nEOF\n";

    // Both `path` and `text` supplied together must be refused.
    let both_err = s.execute("frame.profile_file.inspect", &json!({"path": "/tmp/a.dxf", "text": valid_dxf})).unwrap_err();
    assert!(both_err.to_string().contains("not both"), "expected mutual exclusion error, got: {both_err}");

    for p in [
        json!({"sketch": "Path", "profile_file": {}}),
        json!({"sketch": "Path", "profile_file": {"text": "0\nEOF\n"}}),
        json!({"sketch": "Path", "profile_custom": {"regions": []}}),
        json!({"sketch": "Path", "profile_custom": {"regions": [{"outer": {"segs": []}, "holes": []}]}}),
        // Open loop in profile_custom must be refused during parameter validation.
        json!({"sketch": "Path", "profile_custom": {"regions": [{"outer": {"segs": [
            {"kind": "line", "a": [0.0, 0.0], "b": [20.0, 0.0]},
            {"kind": "line", "a": [20.0, 0.0], "b": [20.0, 10.0]}
        ]}, "holes": []}]}}),
    ] {
        let before = s.doc.to_json();
        match s.execute("frame.member", &p) {
            Err(crate::EngineError::Internal(..)) | Ok(_) => panic!("frame.member {p} should be refused cleanly"),
            Err(_) => {}
        }
        assert_eq!(s.doc.to_json(), before, "{p} modified document on error");
    }

    // Two valid profile sources must fail with the mutual-exclusion error, not a parser error.
    let conflict = s
        .execute(
            "frame.member",
            &json!({"sketch": "Path", "profile": {"kind": "bar", "width": 10, "height": 10}, "profile_file": {"text": valid_dxf}}),
        )
        .unwrap_err();
    assert!(conflict.to_string().contains("one of them"), "expected one-source error, got: {conflict}");

    // Inline SolidCraft JSON text without file_name/format must auto-detect as SolidCraft, not DXF.
    let mut part = Session::default();
    part.execute("sketch.create", &json!({"plane": "XY", "name": "Sec"})).unwrap();
    part.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
    part.execute("sketch.finish", &json!({})).unwrap();
    let sc_json = part.doc.to_json();
    let inspected = s.execute("frame.profile_file.inspect", &json!({"text": sc_json})).unwrap();
    assert_eq!(inspected["format"], "solidcraft");
    assert_eq!(inspected["sketches"].as_array().map(Vec::len), Some(1));
}

/// Each body's name, volume and face names (sorted), by name.
fn faces_and_volumes(s: &Session) -> Vec<(String, f64, Vec<String>)> {
    let st = s.model.state();
    let mut out: Vec<(String, f64, Vec<String>)> = st
        .bodies
        .iter()
        .map(|b| {
            let mut names = solidcraft_doc::naming::face_names(b).to_vec();
            names.sort();
            (b.name.clone(), b.mesh().measure().volume, names)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Opens `fixture`, written by a release CLI (0.66.0 or 0.69.0), and builds its design again from
/// scratch in this build: every body has the volume and the face names the release saved, and the rebuild beside
/// the window says nothing came out differently. The saved and rebuilt bodies, as
/// [`faces_and_volumes`] gives them.
fn reopens_as_the_release_saved_it(fixture: &str) -> Vec<(String, f64, Vec<String>)> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let saved = faces_and_volumes(&opened);
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{fixture}: {said}");
    let rebuilt = faces_and_volumes(&Session::new(solidcraft_doc::Document::from_json(&opened.doc.to_json()).unwrap()));
    assert_eq!(saved.len(), rebuilt.len(), "{fixture}: {saved:?} vs {rebuilt:?}");
    for (s, r) in saved.iter().zip(&rebuilt) {
        assert!(s.0 == r.0 && rel(s.1, r.1) < 1e-9 && s.2 == r.2, "{fixture}: saved {s:?}, rebuilt {r:?}");
    }
    saved
}

/// #33294: `frame-mitred-0.66.0.sc`, a Mitre frame of [`tube`] on [`rectangle_frame`]. Each member
/// is cut at both ends one end at a time, as 0.66.0 did: one boolean of both corner planes is only
/// for a member made by this build (`section_whole_sides`). The members keep their volumes and
/// their `corner_start` and `corner_end` faces' names.
#[test]
fn a_mitred_frame_saved_by_0_66_0_rebuilds_with_the_faces_it_saved() {
    let saved = reopens_as_the_release_saved_it("frame-mitred-0.66.0.sc");
    assert_eq!(saved.len(), 4, "{saved:?}");
    for (name, _, faces) in &saved {
        for role in ["corner_start", "corner_end"] {
            assert!(faces.iter().any(|n| n.contains(role)), "{name}: {role} in {faces:?}");
        }
    }
}

/// #33294: `frame-coped-auto-0.69.0.sc`, an Auto frame of [`tube`] on [`rectangle_frame`] with
/// `coped: true` and 16 Mounting Plates, most on the two coped members. Their copes are cut with the
/// through member as a tool, whose faces are numbered in the kernel's order. A frame saved before
/// `section_whole_sides` keeps its two corner cuts, so the coped members keep the face names the
/// plates stand on and every plate builds again.
#[test]
fn a_coped_auto_frame_saved_by_0_69_0_keeps_its_plates() {
    let saved = reopens_as_the_release_saved_it("frame-coped-auto-0.69.0.sc");
    assert_eq!(saved.len(), 20, "4 members and 16 plates: {saved:?}");
}

/// #33294: `frame-spline-section-0.66.0.sc`, a member along a 400 mm line whose section is one
/// periodic fit-point spline. 0.66.0 made a face of each of its segments. This build makes one wall
/// of each smooth run of them, but only for a Frame Member made by it (`section_whole_sides`), so
/// the saved member keeps a face per segment and the names its later features could pick; the same
/// member made now has fewer faces.
#[test]
fn a_spline_section_frame_saved_by_0_66_0_keeps_a_face_per_segment() {
    let saved = reopens_as_the_release_saved_it("frame-spline-section-0.66.0.sc");
    let [(_, volume, faces)] = saved.as_slice() else { panic!("one member: {saved:?}") };
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Section"}));
    let points = [[30, 0], [18, 14], [0, 20], [-18, 14], [-30, 0], [-18, -14], [0, -20], [18, -14]];
    run(&mut s, "sketch.spline.fit_point", json!({"points": points, "periodic": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Path", "profile_sketch": "Section"}));
    let made = faces_and_volumes(&s);
    let [(_, made_volume, made_faces)] = made.as_slice() else { panic!("one member: {made:?}") };
    // Measured on the display mesh, which follows one smooth wall otherwise than a face per segment.
    assert!(rel(*made_volume, *volume) < 1e-3, "{made_volume} vs {volume}");
    assert!(made_faces.len() < faces.len(), "made now: {made_faces:?}; saved: {faces:?}");
}

#[test]
fn a_section_files_path_is_saved_relative_to_the_design_and_found_again_when_the_folder_moves() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (dir.path().join("old"), dir.path().join("new"));
    std::fs::create_dir(&old).unwrap();
    let dxf = old.join("bar.dxf");
    let line = |a: [f64; 2], b: [f64; 2]| ("0", solidcraft_io::Geom2::Line(Vec2::new(a[0], a[1]), Vec2::new(b[0], b[1])));
    let bar = [line([0.0, 0.0], [20.0, 0.0]), line([20.0, 0.0], [20.0, 10.0]), line([20.0, 10.0], [0.0, 10.0]), line([0.0, 10.0], [0.0, 0.0])];
    std::fs::write(&dxf, solidcraft_io::write_dxf_entities(&bar, 4)).unwrap();
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Path", "body_name": "Bar", "profile_file": {"path": dxf}}));
    let design = old.join("frame.sc");
    run(&mut s, "file.save_as", json!({"path": design}));
    let source = |doc: &solidcraft_doc::Document| {
        doc.features.iter().find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::FrameMember { profile: solidcraft_doc::frame::MemberProfile::Custom { origin: Some(o), .. }, .. } => {
                o.file_path.clone()
            }
            _ => None,
        })
    };
    let kept = solidcraft_io::read_design(&std::fs::read(&design).unwrap()).unwrap();
    assert_eq!(source(&kept).as_deref(), Some("bar.dxf"));
    std::fs::rename(&old, &new).unwrap();
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": new.join("frame.sc")}));
    let found = source(&opened.doc).unwrap();
    assert_eq!(std::path::Path::new(&found).canonicalize().unwrap(), new.join("bar.dxf").canonicalize().unwrap());
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    let v = opened.model.state().body("Bar").unwrap().body.volume_at(0.1).unwrap();
    assert!((v - 20_000.0).abs() < 1.0, "{v}");
}
