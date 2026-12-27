use super::*;

/// The design of `drafted-off-xy-filleted-0.67.1.sc`, as SolidCraft 0.67.1 built and saved it:
/// a slot 40 long and 20 wide (two lines, two half circles of radius 10) drafted 3 deg outward
/// over 15, twice, each with its top rim filleted 2:
/// - Housing: sketched on XZ (Drafted, then Rim).
/// - Lid: sketched on a plane 0.00005 deg (8.7e-7 rad) off XY about X, 60 to 100 along x
///   (Drafted Flat, then Lid Rim). That is within the 1.7e-6 rad that 0.67.1's taper extrusion
///   snapped to ±Z: it gave the Lid spline walls where its slot's ends are cones, its far end
///   1e-6 off the height along the plane's normal.
///
/// Its section `t` along the normal is the slot grown by `s = t tan 3°`, so the area is
/// `2c(R + s) + π(R + s)²` with `c = 20` between the centres, and the volume of each drafted
/// slot is `2c(Rh + g h²/2) + π(R²h + R g h² + g² h³/3)`, `g = tan 3°`.
fn drafted_slot_volume() -> f64 {
    let (r, c, h) = (10.0_f64, 20.0_f64, 15.0_f64);
    let g = 3f64.to_radians().det_tan();
    2.0 * c * (r * h + g * h * h / 2.0) + PI * (r * r * h + r * g * h * h + g * g * h * h * h / 3.0)
}

/// The faces of `body` of the kind `kind` (plane, cone, spline, torus...).
fn faces_of(s: &mut Session, body: &str, kind: &str) -> usize {
    run(s, "model.select", json!({"kind": "face", "body": body, "type": kind}))["matches"].as_array().map_or(0, Vec::len)
}

/// Each body's volume, by name.
fn body_volumes(s: &mut Session) -> Vec<(String, f64)> {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().to_string(), b["volume_mm3"].as_f64().unwrap())).collect()
}

/// #30493: a drafted extrusion whose sketch plane is off ±Z is built square to +Z and moved
/// back (the make family's pending result version, `make-drafted-extrusion-off-xy.txt`).
/// 0.67.1 already built the Housing on XZ with plane and cone walls. The Lid, within 0.67.1's
/// snap to ±Z, had spline walls. Opened at this build, the design shows as 0.67.1 saved it,
/// the Lid's spline walls included. The rebuild is the same shape within the bodies'
/// tolerances (0.67.1's splines lie on the cones, its far end 1e-6 off), so the open says
/// nothing, leaves nothing unsaved and shows the rebuild: both bodies have planes and two cones
/// for the slot's ends, each Rim still finds its rim and rounds it, and each drafted slot has
/// the closed-form volume.
#[test]
fn a_drafted_extrude_off_xy_saved_by_0_67_1_is_rebuilt_with_plane_and_cone_walls() {
    let saved = [("Housing", 11227.009726866327), ("Lid", 11227.009726861528)];
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/drafted-off-xy-filleted-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let as_saved = |s: &mut Session, what: &str| {
        let now = body_volumes(s);
        for (name, v) in saved {
            let got = now.iter().find(|(n, _)| n == name).map(|(_, v)| *v);
            assert!(got.is_some_and(|g| (g - v).abs() < 1e-6), "{what}: {name} {got:?} against {v} saved");
        }
    };
    as_saved(&mut opened, "shown as 0.67.1 saved it at first");
    assert_eq!(faces_of(&mut opened, "Lid", "spline"), 2, "the Lid's saved spline walls");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same shape within tolerance: {said:?}");
    as_saved(&mut opened, "rebuilt");
    for body in ["Housing", "Lid"] {
        let kinds: Vec<usize> = ["plane", "cone", "spline", "other"].iter().map(|k| faces_of(&mut opened, body, k)).collect();
        assert_eq!(kinds, [4, 2, 0, 0], "{body}: planes, cones, splines, others after the rebuild");
        // The Rim found its rim again: the top's two straight edges are cylinders, its two
        // curved ones tori.
        assert_eq!((faces_of(&mut opened, body, "cylinder"), faces_of(&mut opened, body, "torus")), (2, 2), "{body}: the Rim");
    }
    // Rolled to before each Rim, each drafted slot has the closed-form volume.
    let exact = drafted_slot_volume();
    let feature = |s: &Session, name: &str| s.doc.features.iter().position(|f| f.name == name).unwrap();
    for (rim, body) in [("Rim", "Housing"), ("Lid Rim", "Lid")] {
        let at = feature(&opened, rim);
        run(&mut opened, "timeline.roll_to", json!({"position": at}));
        let v = body_volumes(&mut opened).into_iter().find(|(n, _)| n == body).map(|(_, v)| v).unwrap();
        assert!(rel(v, exact) < 1e-9, "{body}: {v} against the closed form {exact}");
    }
}
