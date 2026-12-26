use super::*;
use solidcraft_derive::json;
use std::f64::consts::PI;

/// `tube-rims-joined-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`): two
/// joins where a ring's surface meets the cylinder of its own tube along a circle, each with later
/// steps that pick faces and an edge of the result.
/// - Pipe: a quarter ring of radii 10 and 3, straight ends 8 and 5 long joined on, hollowed 1 thick
///   open at both ends, its outer rim at the first end chamfered 0.4:
///   π (3² − 2²) (8 + 5 + 10 π/2) − π 0.4² (3 − 0.4/3).
/// - Plate: two 30 x 20 x 8 plates with corners rounded 5 and the top rim rounded 2, the second 12
///   along from the first, joined and hollowed 1 thick from below. The join is the 42 x 20 x 8 plate
///   with the same rounds and the hollow the 40 x 18 x 7 one with rounds 4 and 1. Such a plate holds
///   h (a b − (4 − π) R²) less, along the rim, the round's (1 − π/4) r² over the straight sides
///   and, by Pappus, 2π ((R − r) (1 − π/4) r² + r³/6) round the corners.
///
/// The circle comes in closed form, where 0.69.0 marched it. Both bodies open as saved, and the check that rebuilds them
/// says nothing: the same volumes and the same number of faces.
#[test]
fn pipes_and_plates_0_69_0_joined_along_a_tubes_circle_rebuild_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tube-rims-joined-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let plate = |a: f64, b: f64, h: f64, corner: f64, r: f64| {
        let round = (1.0 - PI / 4.0) * r * r;
        let straight = 2.0 * (a - 2.0 * corner) + 2.0 * (b - 2.0 * corner);
        h * (a * b - (4.0 - PI) * corner * corner) - round * straight - 2.0 * PI * ((corner - r) * round + r * r * r / 6.0)
    };
    let want = [
        ("Pipe", PI * 5.0 * (13.0 + 5.0 * PI) - PI * 0.16 * (3.0 - 0.4 / 3.0), 9),
        ("Plate", plate(42.0, 20.0, 8.0, 5.0, 2.0) - plate(40.0, 18.0, 7.0, 4.0, 1.0), 35),
    ];
    let holds = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), want.len(), "{when}: {bodies:?}");
        for (name, volume, faces) in want {
            let body = bodies.iter().find(|b| b["name"] == name).unwrap();
            assert!(rel(body["volume_mm3"].as_f64().unwrap(), volume) < 1e-9, "{when}: {body:?} against {volume}");
            assert_eq!(body["faces"].as_u64(), Some(faces), "{when}: {name}");
        }
    };
    holds(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty() && !s.is_dirty(), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt");
}

/// `tube-rim-edges-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`): a quarter
/// ring of radii 12 and 3 twice, each with a part tube of its radius that meets it at the ring's
/// first end, and a 0.3 round on an edge made there.
/// - Fin: the part of a tube of length `h` = 20 beyond x = 13, a segment of the circle, joined on;
///   the round is in the corner between its flat side and the ring's end.
/// - Half cut: the upper half of such a tube cut away, which takes nothing as it only touches the
///   ring's end; the round goes all round that end.
///
/// The edges beside the circle come in another order than 0.70.0 gave them, and the rounds stay on
/// theirs. A quarter ring holds π² 12 · 3² / 2 and the segment (9 acos(1/3) − √8) h. The round of the
/// Fin adds (1 − π/4) 0.3² along 2 √8, to 1 % (its ends run out on the pipe); the other takes the
/// same section off along 2π (3 − 0.067), the section's centroid being 0.2234 · 0.3 inside, to 1 %.
#[test]
fn rounds_0_70_0_put_beside_a_tubes_circle_stay_on_their_edges() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tube-rim-edges-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (ring, segment) = (PI * PI * 54.0, 8.250_207_631_3);
    let section = (1.0 - PI / 4.0) * 0.09;
    let (fill, off) = (section * 2.0 * 8.0_f64.sqrt(), section * 2.0 * PI * (3.0 - 0.067));
    let holds = |s: &mut Session, h: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 2, "{when}: {bodies:?}");
        for (name, plain, round, saved, faces) in
            [("Fin", ring + segment * h, fill, 698.072_905_075_323_7 + segment * (h - 20.0), 7), ("Half cut", ring, -off, 532.604_208_277_158, 5)]
        {
            let body = bodies.iter().find(|b| b["name"] == name).unwrap();
            let volume = body["volume_mm3"].as_f64().unwrap();
            assert!((volume - plain - round).abs() < 0.01 * round.abs(), "{when}: {name}: {volume} against {plain} and {round}");
            assert!(rel(volume, saved) < 1e-9, "{when}: {name}: {volume} against 0.70.0's {saved}");
            assert_eq!(body["faces"].as_u64(), Some(faces), "{when}: {name}");
        }
    };
    holds(&mut s, 20.0, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty() && !s.is_dirty(), "{said}");
    holds(&mut s, 20.0, "rebuilt");
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "21 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, 21.0, "a longer tube");
}
