//! What a builder told of beads that are now carried with their parts (W661): the places in it go with them, for the
//! symbol's arrow, which lands on a bead told of, and for the Weld panel's From/To arrows and corners.

use solidcraft_doc::weld_build::WeldNotice;
use solidcraft_doc::weld_edge::EdgeNotice;
use solidcraft_doc::weld_fillet::FilletNotice;
use solidcraft_doc::weld_stud::StudNotice;
use solidcraft_doc::{Mat, apply_point, apply_vector};

/// `told` with every place in it moved by `m`.
pub(super) fn moved(told: &WeldNotice, m: &Mat) -> WeldNotice {
    let go = |p: &mut [f64; 3]| *p = apply_point(m, (*p).into()).into();
    let mut now = told.clone();
    match &mut now {
        WeldNotice::PathRun { ends } => ends.iter_mut().for_each(go),
        WeldNotice::PathCourse { points } => points.iter_mut().for_each(|(_, p)| go(p)),
        WeldNotice::Sections { run, sections } => run.iter_mut().chain(sections.iter_mut().flat_map(|s| s.ends.iter_mut())).for_each(go),
        WeldNotice::Corner { at, .. }
        | WeldNotice::Edge(EdgeNotice::Corner { at, .. } | EdgeNotice::Sharp { at, .. })
        | WeldNotice::Fillet(FilletNotice::ThroatThinner { at, .. } | FilletNotice::ThroatAcrossGap { at, .. }) => go(at),
        WeldNotice::Stud(StudNotice::Foot { at, down, .. }) => {
            go(at);
            *down = apply_vector(m, (*down).into()).into();
        }
        // (each run's symbol is found from its picks)
        WeldNotice::RunSizes { runs } => runs.iter_mut().flat_map(|(picks, _)| picks).filter_map(|pick| pick.face.as_mut()).for_each(go),
        WeldNotice::SideSizes { arrow, other } => arrow.iter_mut().chain(other).for_each(|told| *told = moved(told, m)),
        _ => {}
    }
    now
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use solidcraft_doc::weld_edge::EdgeCorner;
    use solidcraft_doc::weld_fillet::PlacedSection;
    use solidcraft_kernel::api::record::Vec3;

    /// A plug weld in the hole of 12 at x -30, picked on the plate at x -16, with the size 20 set on its symbol alone; the
    /// plate's other hole, of 14, is at x 30. Moved by -100 the holes are at -130 and -70: the place clicked, still at -16
    /// in the saved pick, is nearer the wrong one. What is told of the symbol is as before, with the 12.
    #[test]
    fn what_a_symbol_set_by_hand_says_goes_with_the_moved_parts_w661() {
        let mut s = crate::Session::default();
        let plate =
            |name: &str, z: f64| json!({"length": 100, "width": 40, "height": 8, "corner": [-50, -20, z], "operation": "new", "body_name": name});
        s.execute("solid.box", &plate("Plate", 0.0)).unwrap();
        for (x, d) in [(-30, 12), (30, 14)] {
            s.execute("solid.hole", &json!({"position": [x, 0, 8], "direction": [0, 0, -1], "diameter": d, "targets": ["Plate"]})).unwrap();
        }
        s.execute("solid.box", &plate("Under", -8.0)).unwrap();
        let state = s.model.state();
        let top = state.body("Plate").unwrap().body.face_hits_by_ray([-16.0, 0.0, 50.0], [0.0, 0.0, -1.0]).unwrap();
        let top = top.into_iter().find(|hit| (hit.point[2] - 8.0).abs() < 1e-6).unwrap();
        let picks = json!({"hole": [{"face": top.point, "body": "Plate", "index": top.face}]});
        let symbol = json!({"by_hand": {"arrow_side": {"size": {"kind": "nominal", "mm": 20}}}});
        let id = s.execute("weld.create", &json!({"weld_type": "plug", "picks": picks, "symbol": symbol})).unwrap()["id"].as_u64().unwrap();
        let told = s.weld_symbol_told(id).unwrap();
        assert!(told.contains("12"), "{told}");
        s.execute("solid.move", &json!({"bodies": ["Plate", "Under"], "translate": [-100, 0, 0]})).unwrap();
        assert_eq!(s.weld_symbol_told(id), Some(told));
    }

    /// A weld-on part's foot (W207) goes along and turns: a quarter turn about x takes (1, 2, 3) to (1, -3, 2), and the way
    /// down, -z, to y.
    #[test]
    fn a_weld_on_foot_goes_with_its_parts_w909() {
        let by = solidcraft_doc::rigid(Vec3::new(500.0, 0.0, 0.0), Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), std::f64::consts::FRAC_PI_2);
        let foot = WeldNotice::Stud(StudNotice::Foot { at: [1.0, 2.0, 3.0], down: [0.0, 0.0, -1.0], inner: 7.0, outer: 8.0, melted: 10.0 });
        let now = moved(&foot, &by);
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-9);
        let goes = |n: &WeldNotice| match n {
            WeldNotice::Stud(StudNotice::Foot { at, down, .. }) => near(*at, [501.0, -3.0, 2.0]) && near(*down, [0.0, 1.0, 0.0]),
            _ => false,
        };
        assert!(goes(&now) && now.melted_under() == 10.0, "{now:?}");
    }

    /// A quarter turn about z through the origin, then 500 along x: (x, y, z) goes to (500 - y, x, z). Lengths along the
    /// path, slopes and notices of no place are as they were.
    #[test]
    fn what_was_told_of_a_weld_goes_with_its_carried_beads_w661() {
        let by = solidcraft_doc::rigid(Vec3::new(500.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2);
        let told = |[a, b, c]: [[f64; 3]; 3]| {
            let section = PlacedSection { number: 1, ends: [a, b], skip: false, other_side: false, along: [0.0, 10.0] };
            [
                WeldNotice::PathRun { ends: [a, b] },
                WeldNotice::PathCourse { points: vec![(0.0, a), (10.0, b)] },
                WeldNotice::Sections { run: [a, c], sections: vec![section] },
                WeldNotice::Edge(EdgeNotice::Corner { at: c, rounds: true, corner: EdgeCorner::Wrap }),
                WeldNotice::SideSizes { arrow: vec![WeldNotice::Edge(EdgeNotice::Sharp { at: b, slope: 3.0 })], other: Vec::new() },
                WeldNotice::AllAround,
            ]
        };
        let was = told([[0.0, 0.0, 8.0], [10.0, 0.0, 8.0], [40.0, 5.0, 8.0]]);
        let want = told([[500.0, 0.0, 8.0], [500.0, 10.0, 8.0], [495.0, 40.0, 8.0]]);
        // (the turn's cosine is 6e-17, not 0: both sides to a millionth)
        let read = |n: &WeldNotice| {
            let mut v = serde_json::to_value(n).unwrap();
            rounded(&mut v);
            v
        };
        for (n, w) in was.iter().zip(&want) {
            assert_eq!(read(&moved(n, &by)), read(w));
        }
    }

    fn rounded(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Array(list) => list.iter_mut().for_each(rounded),
            serde_json::Value::Object(fields) => fields.values_mut().for_each(rounded),
            // (plus 0: no -0)
            other => {
                if let Some(n) = other.as_f64() {
                    *other = ((n * 1e6).round() / 1e6 + 0.0).into();
                }
            }
        }
    }
}
