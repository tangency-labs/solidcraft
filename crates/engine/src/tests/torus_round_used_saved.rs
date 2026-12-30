//! A round stored as a torus (Tickets #8049) is still the face the features after it were given.

use super::*;

/// `torus-rounds-used-0.69.0.sc`, saved by SolidCraft 0.69.0: a 40 x 20 x 4 plate with a boss of
/// radius 4 and a hole of radius 3, the boss's foot and the hole's top rim rounded 1, and then
/// features that use those rounds: a sketch of the rim's round projected, the foot's round moved
/// out 0.25 with Offset Face, the plate mirrored, and a pin joined to the edge between the plate's
/// top and the rim's round.
///
/// 0.69.0 stored the rounds as revolved arcs; this build stores them as tori. Opened, the rebuild
/// is taken with nothing said, every feature finds its face, and each face keeps its name,
/// area and torus: only the kind the kernel stores the plate's rounds as is new (a mirror
/// stores a round as its NURBS form, then as now). The foot's torus is
/// 5.25 / 1.25 (the ball of radius 1 about the ring of 4 + 1, both grown by the 0.25 it moved,
/// away from the boss's axis and up from the plate), the rim's 4 / 1.
#[test]
fn features_on_rounds_saved_by_0_69_0_find_them_as_tori() {
    // by name: which face comes first in the list is the kernel's own
    let faces = |s: &mut Session, body: &str| {
        let mut faces = run(s, "model.faces", json!({"body": body}))["faces"].as_array().unwrap().clone();
        faces.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        faces
    };
    let kinds = |s: &mut Session, body: &str, faces: &[Value]| -> Vec<String> {
        let rounds = faces.iter().filter(|f| f["surface_type"] == "torus").map(|f| f["index"].clone()).collect::<Vec<_>>();
        rounds
            .into_iter()
            .map(|i| run(s, "inspect.face_kernel_info", json!({"body": body, "face": i}))["kind"].as_str().unwrap().to_owned())
            .collect()
    };
    let near = |a: &Value, b: &Value, what: &str| {
        let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
        assert!((a - b).abs() < 1e-6, "{what}: {a} != {b}");
    };

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/torus-rounds-used-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let bodies = ["Plate", "Plate (2)"];
    let before = bodies.map(|b| faces(&mut s, b));
    for (body, faces) in bodies.iter().zip(&before) {
        assert_eq!(kinds(&mut s, body, faces).len(), 2, "{body} as 0.69.0 saved it");
    }
    let joint = run(&mut s, "joint.list", json!({}))["joints"].clone();

    assert!(s.rechecking(), "the saved bodies are compared with a rebuild");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "the same shape: nothing to say: {said:?}");
    assert!(s.undo.is_empty(), "nothing kept as saved, nothing to undo");
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "every feature finds its face: {errors:?}");
    for ((body, kind), was) in bodies.iter().zip(["torus", "nurbs"]).zip(&before) {
        let now = faces(&mut s, body);
        assert_eq!(now.len(), was.len(), "{body}");
        for (a, b) in now.iter().zip(was) {
            assert_eq!((&a["name"], &a["surface_type"]), (&b["name"], &b["surface_type"]), "{body}");
            near(&a["area"], &b["area"], &format!("{body} {} area", a["name"]));
        }
        assert_eq!(kinds(&mut s, body, &now), [kind; 2], "{body} rebuilt");
        let mut radii: Vec<_> = now.iter().filter(|f| f["surface_type"] == "torus").map(|f| f["torus"].clone()).collect();
        radii.sort_by(|a, b| a["major"].as_f64().unwrap().total_cmp(&b["major"].as_f64().unwrap()));
        for (torus, (major, minor)) in radii.iter().zip([(4.0, 1.0), (5.25, 1.25)]) {
            near(&torus["major"], &json!(major), body);
            near(&torus["minor"], &json!(minor), body);
        }
    }
    let rejoined = run(&mut s, "joint.list", json!({}))["joints"].clone();
    for frame in ["frame_a", "frame_b"] {
        for part in ["origin", "z"] {
            for i in 0..3 {
                near(&rejoined[0][frame][part][i], &joint[0][frame][part][i], &format!("joint {frame} {part}"));
            }
        }
    }
}
