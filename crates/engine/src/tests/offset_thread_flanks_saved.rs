//! Offset Face on modelled threads, in designs saved by SolidCraft 0.74.0.

use super::*;

/// The one body's volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64, within: f64) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{when}: {errors:?}");
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{when}");
    let (v, f) = (bodies[0]["volume_mm3"].as_f64().unwrap(), bodies[0]["faces"].as_u64().unwrap());
    assert!(rel(v, volume) < within && f == faces, "{when}: {v} with {f} faces, not {volume} with {faces}");
}

/// `offset-thread-<name>-0.74.0.sc`, saved by SolidCraft 0.74.0: modelled ISO metric threads moved 0.05
/// into their material. An M10 rod 4.5 long and an M10 hole through a 30 x 30 x 5 block, chamfered at
/// both ends, an M30 x 2 rod 7 long, chamfered at both ends, and that M10 rod with one flank moved.
///
/// The volumes are integrals over ISO 68-1's profile. Every section across the axis is the axial
/// profile turned, so a part's volume is its length times the mean over one pitch of `pi r^2`. A
/// flank `z = f + tan(30°) (r - r0)` moves along the normal of the screw surface it sweeps, crest and
/// root move 0.05 in radius, and a 45 degree chamfer's cone moves `0.05 sqrt(2)`. 0.74.0 fitted
/// splines to some of the flanks and was up to 2e-8 of the volume off.
///
/// Each design opens as saved. Where the lands end at a chamfer's cone, the corners of 0.74.0 lay up
/// to 1.6e-4 along the axis off the exact flank, which is up to 0.007 along the helix. Built again
/// they lie on it, so those two parts came out differently: they are kept as saved, and Undo shows
/// the rebuilt ones. Built again, all four have the exact volume to 1e-8, which is less
/// than 3e-7 mm on average over the moved faces. The M10 rod, moved in place between its plain ends, is 4e-9 off.
#[test]
fn threads_offset_by_0_74_0_open_and_build_again() {
    for (name, want, faces, differs) in [
        ("m10-rod", 282.725_997_9, 6, false),
        ("m10-hole", 4_150.803_318_9, 12, true),
        ("m30x2-rod", 4_458.802_760_4, 8, true),
        ("m10-one-flank", 289.073_612_0, 6, false),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/offset-thread-{name}-0.74.0.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        holds(&mut s, &format!("{name} shown as saved"), want, faces, 3e-8);
        let said = s.settle_recheck(true).join(" ");
        holds(&mut s, &format!("{name} checked again"), want, faces, 3e-8);
        if differs {
            assert!(said.contains("came out differently") && !said.contains("can't be rebuilt"), "{name}: {said}");
            run(&mut s, "edit.undo", json!({}));
            holds(&mut s, &format!("{name} rebuilt"), want, faces, 1e-8);
        } else {
            assert!(said.is_empty(), "{name}: {said}");
            let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            holds(&mut again, &format!("{name} built from nothing"), want, faces, 1e-8);
        }
    }
}
