//! solidcore#3772 (T-7802): the reporter's part (shared as a test case) with the fillet behind
//! solidcore#3767's face 115 suppressed, shelled 2 mm inward with no face open. Many of its faces
//! are narrower than that wall: its 0.006 in (0.1524 mm) rounds, which collapse, and plane
//! ledges about 0.8 mm wide at z = 5.08, whose insets close up between their neighbours. The
//! extended offset takes them out and mates the faces beside them, but a run of them in a row
//! it cannot yet close across, and the shell is refused at plane face 63 (the ledge from
//! (81.40065, 53.975, 5.08) to (80.6069, 54.1877, 5.08)). A plane has no radius of curvature:
//! the refusal says the face is narrower than the wall, not that its offset "collapses (a
//! radius of curvature 2)", the wall given as a radius it never had.
//!
//! And a cone with a variable round on its rim (solidcraft#29727), 0.04 at its narrowest once it is
//! moved in, whose two ends meet in a loose edge.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

use solidcore::math::det;
use solidcore_ops::offset::shell;
use solidcore_ops::sweep::{revolve, Curve};
use solidcore_ops::{session, Body, CheckLevel, Contract, Error, OffsetRefusal, Order, PointClass};
use solidcore_record::brep::Brep as Record;
use std::f64::consts::{PI, TAU};
use std::io::Read as _;

fn all_fixes() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
}

/// The shell's operand: the part's body record, as the 0.68.0 app exports it with feature 25
/// suppressed.
fn operand() -> Record {
    let gz = std::fs::File::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/t7802_shell_operand.record.json.gz"
    ))
    .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(gz)
        .read_to_string(&mut text)
        .unwrap();
    let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
    serde_json::from_value(file["body"].take()).unwrap()
}

#[test]
fn a_ledge_narrower_than_the_wall_is_refused_as_narrower_not_by_a_radius() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let (body, order) = Body::from_record(&operand(), true).unwrap();
    let e =
        solidcore_ops::offset::shell_with(&body, &order, &[], -2.0, Contract::Closed).unwrap_err();
    let Error::OffsetRefused { face, why } = &e else {
        panic!("not an offset refusal: {e:?}");
    };
    assert_eq!(*face, Some(63), "{e}");
    assert!(
        matches!(why, OffsetRefusal::NarrowerThanWall { .. }),
        "{e:?}"
    );
    let said = e.to_string();
    assert!(said.contains("narrower than the wall"), "{said}");
    assert!(!said.contains("radius"), "{said}");
}

/// solidcraft#29727: SolidCraft's cone, 2 to 1 across and 3 tall, its top rim rounded 0.14 at
/// (1, 0, 3) and 0.28 opposite. The round closes on itself there with an edge of tolerance 0.0072.
#[allow(clippy::disallowed_methods)] // the test's operand, not ops computing geometry
fn cone_with_a_variable_rim_round() -> (Body, Order) {
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let section = [
        line([0.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
        line([2.0, 0.0, 0.0], [1.0, 0.0, 3.0]),
        line([1.0, 0.0, 3.0], [0.0, 0.0, 3.0]),
        line([0.0, 0.0, 3.0], [0.0, 0.0, 0.0]),
    ];
    let round_trip = |b: &Body| Body::from_record(&b.to_record().unwrap().0, true).unwrap();
    // turned about -z, as SolidCraft turns it
    let turned = revolve(&section, [0.0; 3], [0.0, 0.0, -1.0], TAU, true).unwrap();
    let (cone, _) = round_trip(&turned);
    let rim = solidcore_ops::pick::edges(&cone, &[[0.0, -1.0, 3.0]], 1e-6);
    solidcore_ops::fillet_variable_from(
        &cone,
        rim.unwrap().unwrap()[0],
        [1.0, 0.0, 3.0],
        1,
        &[0.0, 0.0, 0.5, 1.0, 1.0],
        &[0.14, 0.28, 0.14],
    )
    .unwrap();
    round_trip(&cone)
}

/// The volume of a frustum with radius `low` at its base and `high` at its top, `tall` high, its
/// top rim rounded `r`: the frustum less the corner the round cuts off, turned about the axis at
/// its centroid (Pappus). The corner is the kite of the rim, the arc's two ends and its centre,
/// less the arc's sector.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn rounded_frustum(low: f64, high: f64, tall: f64, r: f64) -> f64 {
    let frustum = PI * tall * (low * low + low * high + high * high) / 3.0;
    // half the angle of the material at the rim, and the way from the rim to the arc's centre
    let slope = det::atan2(tall, low - high);
    let half = 0.5 * (PI - slope);
    let toward = -det::cos(half);
    let centre = high + toward * r / det::sin(half);
    let reach = r / det::tan(half);
    let ends = high - reach + (high + reach * det::cos(slope));
    // the kite is two triangles, each with the rim, the centre and one end
    let kite = r * reach;
    let kite_moment = 0.5 * kite * (2.0 * (high + centre) + ends) / 3.0;
    let turn = PI - 2.0 * half;
    let sector = 0.5 * r * r * turn;
    let sector_moment = sector * (centre - toward * 4.0 * r * det::sin(0.5 * turn) / (3.0 * turn));
    frustum - TAU * (kite_moment - sector_moment)
}

/// solidcraft#29727: every point here is inside the cone, near the plane y = 0 its seam and the
/// loose edge of its round lie in. The ray along +x from it passed between the faces of that
/// edge, within the edge's tolerance, met nothing, and the point counted as outside.
#[test]
fn points_whose_ray_passes_a_loose_edge_are_inside() {
    all_fixes();
    let (cone, _) = cone_with_a_variable_rim_round();
    let mut wrong = Vec::new();
    for z in [2.91, 2.93, 2.95, 2.97, 2.99] {
        for x in [-0.6, -0.3, 0.0, 0.3, 0.5] {
            for y in [0.0, 1e-9, -1e-9, 1e-6, -1e-6, 1e-3] {
                let class = cone.classify_point([x, y, z]).unwrap();
                if class != PointClass::Inside {
                    wrong.push(format!("({x}, {y}, {z}): {class:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// solidcraft#29727: the cone hollowed with a wall of 0.1. The loose edge that closes the round
/// was raised to twice its tolerance on the hollow's side, past what the check accepts, and the
/// result was refused.
///
/// The wall is a cone's with a constant round of 0.14 less that of its hollow, and of 0.28 less
/// that, or between: the hollow is a frustum `wall` in from each face, its round smaller by
/// `wall`.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_cone_with_a_variable_rim_round_is_hollowed() {
    all_fixes();
    let wall = 0.1;
    let (cone, order) = cone_with_a_variable_rim_round();
    shell(&cone, &order, &[], -wall).unwrap();
    let report = cone.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // the base, the side, the top and the round's two pieces, outside and inside
    assert_eq!(cone.counts().unwrap()[0], 10);
    assert_eq!(cone.solid_count().unwrap(), 1);
    let hollowed = |r: f64| {
        let radius = |z: f64| 2.0 - (z + wall * 10.0_f64.sqrt()) / 3.0;
        let inside = rounded_frustum(radius(wall), radius(3.0 - wall), 3.0 - 2.0 * wall, r - wall);
        rounded_frustum(2.0, 1.0, 3.0, r) - inside
    };
    let (small, large) = (hollowed(0.14), hollowed(0.28));
    let got = cone.volume(1e-8).unwrap();
    assert!(large < got && got < small, "{got} not in {large}..{small}");
}
