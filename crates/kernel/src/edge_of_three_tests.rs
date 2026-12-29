//! Three sheets joined on one edge (scx PF6623): what Fillet, Extend and Thicken do there.

use solidcraft_values::{Plane, Seg2, Vec2, Vec3};

use crate::{Body, ExtendLimit, ExtendMode, ExtendOptions, FilletTurn};

fn at(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// A T of sheets on the x axis, 0..100: the floor's halves 40 to each side, the rib 22 up.
fn tee() -> Body {
    let plane = Plane { origin: at(0., 0., 0.), x: Vec3::Y, y: Vec3::Z };
    let wall = |y: f64, z: f64| {
        let line = Seg2::Line { a: Vec2::new(0., 0.), b: Vec2::new(y, z) };
        crate::surfaces::extrude_sheet(&plane, &[vec![line]], 0.0, 100.0).unwrap()
    };
    let (l, r, rib) = (wall(-40., 0.), wall(40., 0.), wall(0., 22.));
    crate::stitch(&[&l, &r, &rib], 0.0).unwrap()
}

/// The refusal's words, of an operation asked for on the edge the three sheets share.
fn why(what: &str, r: crate::Result<Body>) -> String {
    match r {
        Ok(b) => panic!("{what} built {} faces", b.face_count()),
        Err(e) => e.to_string(),
    }
}

#[test]
fn fillet_and_chamfer_say_the_edge_joins_three_faces() {
    let (t, mid) = (tee(), at(50., 0., 0.));
    for (what, r) in [
        ("fillet", crate::fillet(&t, &[mid], 2.0)),
        ("fillet", crate::blend::fillet_removing(&t, &[mid], 2.0, FilletTurn::Mitre).map(|x| x.0)),
        ("G2 fillet", crate::blend::fillet_g2(&t, &[mid], 2.0)),
        ("chamfer", crate::chamfer(&t, &[mid], 2.0)),
    ] {
        let why = why(what, r);
        assert!(why.contains("This edge joins three faces."), "{what}: {why}");
        assert!(!why.contains("one face") && !why.contains("reselect"), "{what}: {why}");
    }
}

/// The edge itself is not on the sheet's boundary; the rib's free top is, and extends 5 up:
/// 100 x 80 + 100 x 27.
#[test]
fn extend_says_the_edge_joins_three_faces_and_still_extends_the_ribs_top() {
    let t = tee();
    let natural = ExtendOptions { mode: ExtendMode::Natural, limit: ExtendLimit::Distance(5.0), neighbours: false, angle: 0.0 };
    for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature, ExtendMode::Law] {
        let why = why("extend", crate::extend_surface(&t, &[at(50., 0., 0.)], &ExtendOptions { mode, ..natural }));
        assert!(why.contains("this edge joins three faces and can't be extended"), "{why}");
    }
    let taller = crate::extend_surface(&t, &[at(50., 0., 22.)], &natural).unwrap();
    let area = crate::measure(&taller).unwrap().area;
    assert!((area - 10700.0).abs() < 1e-6, "{area}");
}

/// Half to each side a T has one wall (scx PF7243): the floor 80 x 100 x 2, and the rib 2 thick from the
/// floor's top at 1 up to 22: 16000 + 4200. To one side it isn't said which side the rib grows to: refused.
#[test]
fn a_tee_is_thickened_half_to_each_side_only() {
    let t = tee();
    let both = crate::thicken(&t, 2.0, true).unwrap();
    let volume = crate::measure(&both).unwrap().volume;
    assert!((volume - 20200.0).abs() < 1e-6, "{volume}");
    for thickness in [2.0, -2.0] {
        let why = why("thicken", crate::thicken(&t, thickness, false));
        assert!(why.contains("three or more faces meet in an edge") && why.contains("Unstitch"), "{why}");
    }
}
