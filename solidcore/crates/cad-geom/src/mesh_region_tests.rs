use super::*;
use crate::mesh_holes::holes;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The box from `lo` to `hi`.
fn sides(lo: Vec3, hi: Vec3) -> Vec<Side> {
    vec![
        (lo, v(-1.0, 0.0, 0.0)),
        (lo, v(0.0, -1.0, 0.0)),
        (lo, v(0.0, 0.0, -1.0)),
        (hi, v(1.0, 0.0, 0.0)),
        (hi, v(0.0, 1.0, 0.0)),
        (hi, v(0.0, 0.0, 1.0)),
    ]
}

const FINE: f64 = 1e-6;

#[test]
fn a_triangle_goes_when_some_of_it_is_inside() {
    let block = sides(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0));
    let reaches = |a, b, c| reaches_into([a, b, c], &block, FINE);
    assert!(
        reaches(v(1.0, 1.0, 1.0), v(2.0, 1.0, 1.0), v(1.0, 2.0, 1.0)),
        "inside"
    );
    assert!(
        reaches(v(5.0, 5.0, 5.0), v(50.0, 5.0, 5.0), v(50.0, 9.0, 5.0)),
        "one corner inside"
    );
    assert!(
        reaches(v(-90.0, -90.0, 5.0), v(90.0, -90.0, 5.0), v(0.0, 90.0, 5.0)),
        "right round the box"
    );
    assert!(
        reaches(v(-5.0, 5.0, 5.0), v(15.0, 5.0, 5.0), v(5.0, 5.0, 40.0)),
        "through it with no corner inside"
    );
    assert!(
        !reaches(v(20.0, 0.0, 0.0), v(30.0, 0.0, 0.0), v(20.0, 9.0, 0.0)),
        "beside it"
    );
    assert!(
        !reaches(v(12.0, 9.0, 5.0), v(9.0, 12.0, 5.0), v(30.0, 30.0, 5.0)),
        "past an upright edge, though in no one side's shade"
    );
}

#[test]
fn a_triangle_that_only_touches_the_region_stays() {
    let block = sides(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0));
    let flat = |z| [v(-20.0, -20.0, z), v(40.0, -20.0, z), v(0.0, 40.0, z)];
    assert!(
        !reaches_into(flat(0.0), &block, FINE),
        "in the plane of a side"
    );
    assert!(
        !reaches_into(flat(0.5 * FINE), &block, FINE),
        "in it within the tolerance"
    );
    assert!(
        reaches_into(flat(0.001), &block, FINE),
        "deeper than the tolerance"
    );
    let above = [v(5.0, 5.0, 10.0), v(6.0, 5.0, 20.0), v(5.0, 6.0, 20.0)];
    assert!(
        !reaches_into(above, &block, FINE),
        "standing on it by a corner"
    );
}

#[test]
fn no_region_and_bad_corners_take_nothing() {
    let inside = [v(1.0, 1.0, 1.0), v(2.0, 1.0, 1.0), v(1.0, 2.0, 1.0)];
    assert!(!reaches_into(inside, &[], FINE));
    let block = sides(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0));
    assert!(!reaches_into(
        [v(f64::NAN, 1.0, 1.0), inside[1], inside[2]],
        &block,
        FINE
    ));
}

#[test]
fn the_sides_of_a_convex_solid_point_outward_whichever_way_its_faces_are_given() {
    let block = sides(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0));
    let mixed: Vec<Side> = block
        .iter()
        .enumerate()
        .map(|(i, &(on, out))| (on, if i % 2 == 0 { out } else { -out }))
        .collect();
    let mut corners = vec![v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0), v(10.0, 0.0, 10.0)];
    assert_eq!(convex_sides(&mixed, &corners, FINE), Some(block));
    assert_eq!(
        convex_sides(&mixed[..3], &corners, FINE),
        None,
        "three planes close nothing"
    );
    corners.push(v(10.0, 0.0, 14.0));
    assert_eq!(
        convex_sides(&mixed, &corners, FINE),
        None,
        "a corner sticks out of the top"
    );
    corners.pop();
    corners.push(v(f64::NAN, 0.0, 0.0));
    assert_eq!(convex_sides(&mixed, &corners, FINE), None);
}

#[test]
fn compacting_leaves_the_corners_in_use() {
    let points = [
        v(0.0, 0.0, 0.0),
        v(9.0, 9.0, 9.0),
        v(1.0, 0.0, 0.0),
        v(0.0, 1.0, 0.0),
    ];
    let (used, over) = compact(&points, &[[0, 2, 3]]);
    assert_eq!(used, [points[0], points[2], points[3]]);
    assert_eq!(over, [[0, 1, 2]]);
}

/// A row of squares with one open from the start and one taken out: only the second is new.
#[test]
fn a_hole_that_was_there_is_not_taken_for_a_new_one() {
    let at = |i: u32, j: u32| j * 11 + i;
    let points: Vec<Vec3> = (0..6)
        .flat_map(|j| (0..11).map(move |i| v(f64::from(i), f64::from(j), 0.0)))
        .collect();
    let mut kept = Vec::new();
    let mut removed = Vec::new();
    for j in 0..5 {
        for i in 0..10 {
            let two = [
                [at(i, j), at(i + 1, j), at(i + 1, j + 1)],
                [at(i, j), at(i + 1, j + 1), at(i, j + 1)],
            ];
            match (i, j) {
                (2, 2) => {}
                (6, 2) => removed.extend(two),
                _ => kept.extend(two),
            }
        }
    }
    let found = holes(&points, &kept, || false).unwrap();
    assert_eq!(found.len(), 3, "the border and two squares");
    let new = opened(&found, &removed);
    assert_eq!(new.len(), 1);
    assert_eq!(found[new[0]].center, v(6.5, 2.5, 0.0));
}
