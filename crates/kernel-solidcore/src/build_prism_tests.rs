//! Straight prisms of line profiles built directly against the SMLib sweep.
use super::*;

fn region(outer: &[(f64, f64)], holes: &[&[(f64, f64)]]) -> Region2 {
    let lp = |pts: &[(f64, f64)]| Loop2::polygon(&pts.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>());
    Region2 { outer: lp(outer), holes: holes.iter().map(|h| lp(h)).collect() }
}

pub(crate) fn cases() -> Vec<(&'static str, Plane, Vec<Region2>, f64, f64)> {
    let tilted = Plane { origin: Vec3::new(1.0, 2.0, 3.0), x: Vec3::Y, y: Vec3::Z };
    vec![
        ("rect", Plane::XY, vec![region(&[(0.0, 0.0), (10.0, 0.0), (10.0, 5.0), (0.0, 5.0)], &[])], 0.0, 4.0),
        ("rect_moved", Plane::XY, vec![region(&[(3.0, 7.0), (13.0, 7.0), (13.0, 12.0), (3.0, 12.0)], &[])], 1.0, 5.0),
        ("rect_cw", Plane::XY, vec![region(&[(0.0, 0.0), (0.0, 5.0), (10.0, 5.0), (10.0, 0.0)], &[])], 0.0, 4.0),
        ("triangle", Plane::XY, vec![region(&[(0.0, 0.0), (8.0, 1.0), (3.0, 6.0)], &[])], 0.0, 2.0),
        ("ell", Plane::XY, vec![region(&[(0.0, 0.0), (6.0, 0.0), (6.0, 2.0), (2.0, 2.0), (2.0, 5.0), (0.0, 5.0)], &[])], -1.0, 3.0),
        ("holed", Plane::XY, vec![region(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)], &[&[(3.0, 3.0), (3.0, 6.0), (6.0, 6.0), (6.0, 3.0)]])], 0.0, 1.0),
        ("tilted", tilted, vec![region(&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)], &[])], 0.5, 2.5),
        ("split_side", Plane::XY, vec![region(&[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0), (10.0, 5.0), (0.0, 5.0)], &[])], 0.0, 4.0),
    ]
}

#[test]
#[ignore = "dump: the SMLib sweep's records of the cases"]
fn prism_dump() {
    for (name, plane, regions, start, end) in cases() {
        let bodies = extrude_whole_sides(&plane, &regions, start, end, &|_, _| false).unwrap();
        for b in bodies {
            println!("CASE {name} {}", serde_json::to_string(b.record()).unwrap());
            println!("SOURCES {name} {:?}", b.face_sources());
        }
    }
}
