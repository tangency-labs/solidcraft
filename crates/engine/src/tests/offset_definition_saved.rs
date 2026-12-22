use super::*;

/// `face`'s kernel info on `body`.
fn info(s: &mut Session, body: &str) -> Value {
    run(s, "inspect.face_kernel_info", json!({"body": body, "face": 0}))
}

/// Each body's area, by name.
fn areas(s: &mut Session) -> Vec<(String, f64)> {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().to_string(), b["area_mm2"].as_f64().unwrap())).collect()
}

/// `offset-of-a-lofted-face-twice-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): the lofted spline face "Skin" of the surface.offset tests (two fit-point splines in
/// XY and 30 up), offset by 2 (`Offset`, "Off"), and Off offset by -1 (`Offset Again`, "Off2"),
/// back towards the skin. 0.69.0 fitted each offset to a net: Off's net with 147 x 45 knots, Off2's
/// a fit of that fit with 298 x 99, none with its offset as its definition.
///
/// Opened, both are shown as 0.69.0 saved them, plain splines. Rebuilt (the offset family's
/// `offset-keeps-its-definition.txt`), Off keeps its offset as its definition: the loft's own
/// net (u and v swapped, as the loft's face runs against its surface) moved 2. Off2 composes from
/// that first base: the offset of an offset along the same normals is the base moved by the sum,
/// S + 2n - 1n = S + 1n, so its base is the loft's net too and its distance 1. Each rebuilt face
/// lies within the bodies' tolerance of the face 0.69.0 fitted, so the areas agree.
#[test]
fn offsets_of_a_lofted_face_0_69_0_fitted_keep_their_definition_composed_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-of-a-lofted-face-twice-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    let saved = areas(&mut s);
    for (body, knots) in [("Off", [147, 45]), ("Off2", [298, 99])] {
        let face = info(&mut s, body);
        eprintln!("saved {body}: kind {} blend {} offset {} knots {}", face["kind"], face["blend"], face["offset"], face["net"]["knots"]);
        assert_eq!(face["kind"].as_str(), Some("spline"), "{body}: the fitted net 0.69.0 saved: {face}");
        assert!(face.get("offset").is_none_or(Value::is_null), "{body}: no definition saved: {face}");
        assert_eq!(face["net"]["knots"], json!(knots), "{body}: 0.69.0's net: {face}");
    }
    let said = s.settle_recheck(true);
    eprintln!("said: {said:?}, dirty {}", s.is_dirty());
    let skin = info(&mut s, "Skin");
    let net = &skin["net"];
    for (body, distance) in [("Off", 2.0), ("Off2", 1.0)] {
        let face = info(&mut s, body);
        eprintln!(
            "rebuilt {body}: kind {} blend {} distance {} bound {} proved {}",
            face["kind"], face["blend"], face["offset"]["distance"], face["bound"], face["proved"]
        );
        assert_eq!((face["kind"].as_str(), face["blend"].as_str()), (Some("blend"), Some("offset")), "{body}: {face}");
        let d = face["offset"]["distance"].as_f64().unwrap();
        assert!((d.abs() - distance).abs() < 1e-12, "{body}: distance {d} against {distance}");
        let base = &face["offset"]["base"];
        for k in ["degree", "points", "knots"] {
            let swapped: Vec<Value> = net[k].as_array().unwrap().iter().rev().cloned().collect();
            assert_eq!(base[k].as_array().unwrap(), &swapped, "{body} {k}: the loft's net, u and v swapped");
        }
        let bound = face["bound"].as_f64().unwrap();
        assert!(bound > 0.0 && bound <= face["tolerance"].as_f64().unwrap(), "{body}: {face}");
    }
    let rebuilt = areas(&mut s);
    for ((name, a), (_, b)) in saved.iter().zip(&rebuilt) {
        assert!(rel(*a, *b) < 1e-5, "{name}: {a} saved, {b} rebuilt");
    }
    assert!(said.is_empty() && !s.is_dirty(), "the same faces within tolerance: {said:?}");
}
