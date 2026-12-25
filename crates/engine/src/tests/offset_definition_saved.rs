//! Surface Offset's saved `keeps_definition` (#32919): an offset saved before it builds the net it
//! always had, so what was edited on that net still is; a new one keeps its offset as its
//! definition, and is read and edited on the certified net that stands for it.
//!
//! A net depends on the design's "Certify geometry": proved, an offset's net has other knots than
//! sampled, in every release (0.69.2 gives the loft's offset by 2 147 x 45 knots with it off; with
//! it on another count, and there refuses `Edit Side` below as `net_changed`). The fixtures were
//! saved with it off, a design's default, so they are opened as the application opens them: each
//! at its own setting ([`solidcraft_kernel::rigor::following_designs`]).

use solidcraft_kernel::rigor::following_designs;

use super::*;

/// `face`'s kernel info on `body`.
fn info(s: &mut Session, body: &str) -> Value {
    run(s, "inspect.face_kernel_info", json!({"body": body, "face": 0}))
}

/// The control net of `body`'s one face.
fn net(s: &mut Session, body: &str) -> Value {
    run(s, "model.control_net", json!({"body": body, "face": {"index": 0}}))
}

/// The area of `body`.
fn area(s: &mut Session, body: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    bodies.iter().find(|b| b["name"] == json!(body)).unwrap_or_else(|| panic!("{body}: {m}"))["area_mm2"].as_f64().unwrap()
}

/// The design `fixture` opened, shown as it was saved with nothing evaluated.
fn opened(fixture: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    s
}

/// The rebuild of an opened design taken: no feature fails, nothing differs, nothing to save.
fn rebuilt_the_same(s: &mut Session) {
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "the same shapes: {said:?}");
    builds(s);
}

/// The design was saved with Certify geometry off, and is evaluated so.
fn sampled(s: &Session) {
    use solidcraft_kernel::rigor::{Rigor, for_design};
    assert!(!s.doc.certify_geometry && for_design(s.doc.certify_geometry) == Rigor::Fast);
}

/// Every feature of the design builds.
fn builds(s: &Session) {
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(failed.is_empty(), "{failed:?}");
}

/// `body` is a plain spline face on a net with `knots` u and v knots, with no definition.
fn plain_on(s: &mut Session, body: &str, knots: [usize; 2]) {
    let face = info(s, body);
    assert_eq!(face["kind"].as_str(), Some("spline"), "{body}: {face}");
    assert!(face.get("offset").is_none_or(Value::is_null), "{body}: no definition: {face}");
    assert_eq!(face["net"]["knots"], json!(knots), "{body}: the release's net: {face}");
}

/// `body` keeps its offset, `distance` from the loft's own net (that of `skin`, u and v swapped, as
/// the loft's face runs against its surface), its net's bound within the face's tolerance.
fn keeps_offset(s: &mut Session, body: &str, skin: &Value, distance: f64) {
    let face = info(s, body);
    assert_eq!((face["kind"].as_str(), face["blend"].as_str()), (Some("blend"), Some("offset")), "{body}: {face}");
    let d = face["offset"]["distance"].as_f64().unwrap();
    assert!((d.abs() - distance).abs() < 1e-12, "{body}: distance {d} against {distance}");
    let base = &face["offset"]["base"];
    for k in ["degree", "points", "knots"] {
        let swapped: Vec<Value> = skin["net"][k].as_array().unwrap().iter().rev().cloned().collect();
        assert_eq!(base[k].as_array().unwrap(), &swapped, "{body} {k}: the loft's net, u and v swapped");
    }
    let bound = face["bound"].as_f64().unwrap();
    assert!(bound > 0.0 && bound <= face["tolerance"].as_f64().unwrap(), "{body}: {face}");
}

/// `offset-of-a-lofted-face-twice-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): the lofted spline face "Skin" of the surface.offset tests (two fit-point splines in
/// XY and 30 up), offset by 2 (`Offset`, "Off"), and Off offset by -1 (`Offset Again`, "Off2"),
/// back towards the skin. 0.69.0 fitted each offset to a net: Off's net with 147 x 45 knots, Off2's
/// a fit of that fit with 298 x 99, none with its offset as its definition.
///
/// Opened and rebuilt, both are the nets 0.69.0 saved. An offset made in the design now keeps its
/// definition: the skin moved 2 has the loft's own net as its base. That one moved -1 composes from
/// the first base: the offset of an offset along the same normals is the base moved by the sum,
/// S + 2n - 1n = S + 1n, so its base is the loft's net too and its distance 1. Each lies within the
/// bodies' tolerance of the face 0.69.0 fitted, so the areas agree.
#[test]
fn offsets_0_69_0_saved_keep_their_nets_and_new_ones_keep_their_definition() {
    following_designs(|| {
        let mut s = opened("offset-of-a-lofted-face-twice-0.69.0.sc");
        sampled(&s);
        let saved = [area(&mut s, "Off"), area(&mut s, "Off2")];
        for _ in 0..2 {
            plain_on(&mut s, "Off", [147, 45]);
            plain_on(&mut s, "Off2", [298, 99]);
            rebuilt_the_same(&mut s);
        }
        for (body, was) in ["Off", "Off2"].into_iter().zip(saved) {
            let now = area(&mut s, body);
            assert!(rel(now, was) < 1e-9, "{body}: {was} saved, {now} rebuilt");
        }

        run(&mut s, "surface.offset", json!({"body": "Skin", "faces": [[15, 1, 15]], "distance": 2, "body_name": "New"}));
        let on_new = [11.399493083101898, 2.3072633405031193, 0.37346494647922795];
        run(&mut s, "surface.offset", json!({"body": "New", "faces": [on_new], "distance": -1, "body_name": "New2"}));
        let skin = info(&mut s, "Skin");
        for (body, distance, was) in [("New", 2.0, saved[0]), ("New2", 1.0, saved[1])] {
            keeps_offset(&mut s, body, &skin, distance);
            let now = area(&mut s, body);
            assert!(rel(now, was) < 1e-5, "{body}: {was} fitted by 0.69.0, {now} kept");
        }
    });
}

/// `offset-edit-face-0.69.2.sc`, saved by SolidCraft 0.69.2 (`solidcraft-cli run --save`): the skin
/// offset by 2 twice, "Off" and "Off2", each a 143 x 41 net, and one Edit Face of each. `Edit
/// Inside` moves a block of Off's inner points by 1.5 with every side held to g1; `Edit Side`
/// moves the whole of Off2's first row by -2, which an Edit Face does only on the very net it was
/// made on (else `net_changed`).
///
/// Opened and rebuilt, both edits are made on the nets they were made on: no error, the shapes
/// 0.69.2 saved. `Offset Two` redefined as it was keeps its net, so `Edit Side` still builds.
/// `Offset` changed to 1.9 gives another net, and `Edit Inside` follows it: the area is 0.69.2's
/// for the same change (1063.8311716913802).
#[test]
fn an_edit_face_0_69_2_saved_on_an_offset_still_edits_its_net() {
    following_designs(|| {
        let mut s = opened("offset-edit-face-0.69.2.sc");
        sampled(&s);
        let saved = [area(&mut s, "Off"), area(&mut s, "Off2")];
        let same = |s: &mut Session| {
            for (body, was) in ["Off", "Off2"].into_iter().zip(saved) {
                plain_on(s, body, [147, 45]);
                let now = area(s, body);
                assert!(rel(now, was) < 1e-9, "{body}: {was} saved, {now} now");
            }
        };
        same(&mut s);
        rebuilt_the_same(&mut s);
        same(&mut s);

        let again = json!({"body": "Skin", "faces": [[15, 1, 15]], "distance": 2, "body_name": "Off2"});
        run(&mut s, "timeline.redefine", json!({"feature": "Offset Two", "command": "surface.offset", "params": again}));
        builds(&s);
        same(&mut s);
        assert!(!s.doc.to_json().contains("keeps_definition"), "a redefine keeps what the feature had");
        run(&mut s, "timeline.edit", json!({"feature": "Offset", "set": {"distance": "1.9"}}));
        builds(&s);
        plain_on(&mut s, "Off", [148, 45]);
        let now = area(&mut s, "Off");
        assert!(rel(now, 1063.8311716913802) < 1e-9, "0.69.2's shape at 1.9: {now}");
    });
}

/// `offset-rebuild-0.69.2.sc`, saved by SolidCraft 0.69.2 (`solidcraft-cli run --save`): the skin
/// offset by 2 ("Off") and refitted by a Rebuild Surface to degree 3 with 12 x 4 spans within 0.2:
/// 15 x 7 points. Opened and rebuilt, it is the shape 0.69.2 saved, on 19 x 11 knots.
#[test]
fn a_rebuild_surface_0_69_2_saved_on_an_offset_still_rebuilds_it() {
    following_designs(|| {
        let mut s = opened("offset-rebuild-0.69.2.sc");
        sampled(&s);
        let was = area(&mut s, "Off");
        plain_on(&mut s, "Off", [19, 11]);
        rebuilt_the_same(&mut s);
        plain_on(&mut s, "Off", [19, 11]);
        let now = area(&mut s, "Off");
        assert!(rel(now, was) < 1e-9, "{was} saved, {now} rebuilt");
    });
}

/// The skin offset now, by 2 ("Off"), and what edits its net. Its net reads, said to stand for an
/// offset, untrimmed and open to an edit, and given back as it prints makes a plain sheet, said to
/// be that net and no more. An Edit Face takes it without Convert to freeform, as every release
/// took an offset, and says the face is a spline of its own now; with that choice it makes the same
/// shape and says nothing. Form mode gets to the net either way, too large for its mesh budget, as
/// 0.69.2's fitted net of this offset is. A Rebuild Surface needs no such choice, and gives the 15 x 7 points it gives the
/// net 0.69.2 fitted. Saved, opened and rebuilt, the offset before the edit gives bit for bit the
/// same net, which the saved edit counts on, so the shape is the same. All of it with Certify
/// geometry off, a new design's default, as with it on.
#[test]
fn a_new_offset_is_read_and_edited_on_its_certified_net() {
    following_designs(|| new_offset_read_and_edited(false));
    new_offset_read_and_edited(true);
}

/// [`a_new_offset_is_read_and_edited_on_its_certified_net`] with the design's Certify geometry
/// `certify`.
fn new_offset_read_and_edited(certify: bool) {
    // the fixture's features, all built here: nothing of 0.69.0's saved model
    let design = opened("offset-of-a-lofted-face-twice-0.69.0.sc").doc.to_json();
    let mut s = Session::new(solidcraft_doc::Document::from_json(&design).unwrap());
    if certify {
        run(&mut s, "document.certify_geometry", json!({"on": true}));
    }
    let make = |s: &mut Session, body: &str| {
        run(s, "surface.offset", json!({"body": "Skin", "faces": [[15, 1, 15]], "distance": 2, "body_name": body}));
        let read = net(s, body);
        assert_eq!((read["surface"].as_str(), read["trimmed"].as_bool()), (Some("offset"), Some(false)), "{body}");
        assert_eq!(read["editable"]["ok"], json!(true), "{body}: {}", read["editable"]);
        read
    };
    let first = make(&mut s, "Edited");
    let second = make(&mut s, "Untouched");
    assert!(first["control_points"] == second["control_points"], "the same offset gives the same net");
    make(&mut s, "Chosen");
    make(&mut s, "Refitted");
    // the read as it prints makes a sheet on that very net, a plain spline (Surface from Net)
    let copied = run(&mut s, "surface.from_net", json!({"net": first, "body_name": "Copied"}));
    assert_eq!(copied["surface"].as_str(), Some("spline"), "{copied}");
    let said = copied["param_warnings"].to_string();
    assert!(said.contains("on the net as given") && !said.contains("bound"), "no bound is claimed for it: {said}");
    let (kept, copy) = (area(&mut s, "Untouched"), area(&mut s, "Copied"));
    assert!(rel(copy, kept) < 1e-6, "{kept} kept, {copy} on its net");

    // the whole first row moved: an edit that is made only on the very net it was made on
    let points = &first["control_points"];
    let (at, cols) = (&points[0][0], points[0].as_array().unwrap().len());
    let moves: Vec<Value> = (0..cols).map(|j| json!({"at": [0, j], "by": [-2, 0, 0]})).collect();
    let edit = json!({"face": at, "body": "Edited", "moves": moves, "name": "Edit Side"});
    let mut asked = json!({"face": at, "body": "Edited"});
    for freeform in [false, true] {
        asked["freeform"] = json!(freeform);
        let why = s.execute("form.edit_face", &asked).unwrap_err().to_string();
        assert!(why.contains("mesh budget"), "freeform {freeform}, past the choice, to the net's size: {why}");
    }
    let mut chosen = edit.clone();
    chosen["body"] = json!("Chosen");
    chosen["name"] = json!("Edit Chosen");
    chosen["freeform"] = json!(true);
    let before = area(&mut s, "Edited");
    let made = s.execute("surface.edit_face", &edit).unwrap_or_else(|e| panic!("taken without Convert to freeform: {e}"));
    let said = made["param_warnings"].to_string();
    assert!(said.contains("a spline of its own"), "{made}");
    let quiet = run(&mut s, "surface.edit_face", chosen);
    assert!(!quiet["param_warnings"].to_string().contains("a spline of its own"), "chosen, so not said: {quiet}");
    let edited = area(&mut s, "Edited");
    assert!(edited == area(&mut s, "Chosen"), "the same edit either way");
    assert!(edited > before + 1.0, "a side 30 long moved out by 2: {before} before, {edited} after");
    assert_eq!(net(&mut s, "Edited")["surface"].as_str(), Some("spline"), "no longer the offset");
    let picked = json!([at]);
    let refit = json!({"faces": picked, "body": "Refitted", "degree": {"u": 3, "v": 3}, "spans": {"u": 12, "v": 4}, "tolerance": 0.2});
    let counts = run(&mut s, "surface.rebuild", refit)["faces"][0]["after"]["count"].clone();
    assert!(counts == json!({"u": 15, "v": 7}) || counts == json!({"u": 7, "v": 15}), "{counts}");
    builds(&s);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("offsets.sc");
    let shapes = |s: &mut Session| ["Edited", "Untouched", "Refitted"].map(|b| (area(s, b), net(s, b)["control_points"].clone()));
    let was = shapes(&mut s);
    run(&mut s, "file.save_as", json!({"path": path.to_string_lossy()}));
    // every feature evaluated again from the saved design alone, no saved model read
    let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    builds(&fresh);
    assert!(shapes(&mut fresh) == was, "built again from its features");
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": path.to_string_lossy()}));
    back.settle_recheck(true);
    builds(&back);
    assert!(shapes(&mut back) == was, "saved and opened");
    assert!(back.doc.to_json().contains("keeps_definition"));
}
