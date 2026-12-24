//! What a surface body needs to be a sheet's masters, and which panels are one piece of metal.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec3;
use solidcraft_feature_sheet_masters::{Joint, Masters, MastersRefused};
use solidcraft_kernel::query::Query;
use solidcraft_kernel::{Body, BoolOp};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The skin of two balls of radius 60, 70 apart: two faces curved both ways that meet along a circle.
fn two_balls() -> Body {
    let (a, b) = (solidcraft_kernel::sphere(v(0.0, 0.0, 0.0), 60.0).unwrap(), solidcraft_kernel::sphere(v(70.0, 0.0, 0.0), 60.0).unwrap());
    solidcraft_kernel::boolean(&a, &b, BoolOp::Union).unwrap().unwrap().as_closed_surface().unwrap()
}

/// The skin of a box 60 x 40 x 20 with no top: a floor and four walls.
fn tray() -> Body {
    let solid = solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(60.0, 40.0, 20.0)).unwrap();
    let top = solid.faces(1e-3).unwrap().iter().find(|f| f.centroid.z > 19.0).unwrap().index;
    solidcraft_kernel::remove_faces(&solid, &[top]).unwrap()
}

/// The edges of `body` that two of its faces share, with the faces.
fn shared(body: &Body) -> BTreeMap<usize, Vec<usize>> {
    let q = Query::of(body);
    (0..body.edge_count())
        .map(|e| (e, q.edge_faces(e).into_iter().collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>()))
        .filter(|(_, f)| f.len() == 2)
        .collect()
}

fn names(body: &Body) -> Vec<String> {
    (0..body.face_count()).map(|f| format!("P{f}")).collect()
}

fn all(body: &Body, joint: Joint) -> BTreeMap<usize, Joint> {
    shared(body).into_keys().map(|e| (e, joint)).collect()
}

#[test]
fn a_rip_parts_panels_of_any_shape_and_a_bend_holds_them() {
    let balls = two_balls();
    // The balls meet in one circle, 35 mm from each middle; it is in pieces where a ball's own seam crosses it.
    let edges = balls.edges(1e-3).unwrap();
    let circle: f64 = shared(&balls).into_keys().map(|e| edges[e].length).sum();
    assert_eq!(balls.face_count(), 2, "two panels");
    let want = std::f64::consts::TAU * (60.0f64.powi(2) - 35.0f64.powi(2)).sqrt();
    assert!((circle - want).abs() < 1e-2, "the circle they share, once: {circle}, not {want}");
    let made = |joint| Masters::new(balls.clone(), 2.0, names(&balls), &all(&balls, joint)).unwrap();
    assert_eq!(made(Joint::Rip { gap: 1.0 }).pieces(), [vec![0], vec![1]]);
    assert_eq!(made(Joint::Bend { radius: 3.0 }).pieces(), [vec![0, 1]]);
}

#[test]
fn a_tray_with_ripped_corners_is_one_piece_and_a_wall_ripped_all_round_is_another() {
    let tray = tray();
    let edges = shared(&tray);
    assert_eq!((tray.face_count(), edges.len()), (5, 8), "a floor and four walls: four bends and four corners");
    let floor = tray.faces(1e-3).unwrap().iter().find(|f| f.centroid.z < 1.0).unwrap().index;
    let rip = Joint::Rip { gap: 1.0 };
    let mut joints: BTreeMap<usize, Joint> =
        edges.iter().map(|(e, f)| (*e, if f.contains(&floor) { Joint::Bend { radius: 3.0 } } else { rip })).collect();
    let masters = Masters::new(tray.clone(), 2.0, names(&tray), &joints).unwrap();
    assert_eq!(masters.pieces(), [vec![0, 1, 2, 3, 4]]);
    assert_eq!(masters.edges().len(), 8);

    let wall = (0..5).find(|f| *f != floor).unwrap();
    for (e, f) in &edges {
        if f.contains(&wall) {
            joints.insert(*e, rip);
        }
    }
    let pieces = Masters::new(tray.clone(), 2.0, names(&tray), &joints).unwrap().pieces();
    assert_eq!(pieces.len(), 2);
    assert!(pieces.contains(&vec![wall]), "{pieces:?}");
}

#[test]
fn a_surface_that_is_not_a_sheet_is_refused_and_says_why() {
    let balls = two_balls();
    let joints = all(&balls, Joint::Rip { gap: 1.0 });
    let edge = *joints.keys().next().unwrap();
    let new =
        |t: f64, n: &[&str], j: &BTreeMap<usize, Joint>| Masters::new(balls.clone(), t, n.iter().map(ToString::to_string).collect(), j).unwrap_err();
    let ab = || ("A".to_owned(), "B".to_owned());

    let solid = solidcraft_kernel::sphere(v(0.0, 0.0, 0.0), 60.0).unwrap();
    assert_eq!(Masters::new(solid, 2.0, vec!["A".into()], &BTreeMap::new()).unwrap_err(), MastersRefused::Solid);
    assert_eq!(new(0.0, &["A", "B"], &joints), MastersRefused::Thickness(0.0));
    assert_eq!(new(2.0, &["A"], &joints), MastersRefused::Names { faces: 2, names: 1 });
    assert_eq!(new(2.0, &["A", "A"], &joints), MastersRefused::SameName("A".into()));
    assert_eq!(new(2.0, &["A", "B"], &BTreeMap::new()), MastersRefused::Unmarked(ab().0, ab().1));
    let one = |joint| BTreeMap::from([(edge, joint)]);
    assert_eq!(new(2.0, &["A", "B"], &one(Joint::Seam)), MastersRefused::SeamTurns(ab().0, ab().1), "the balls meet at a corner");
    assert_eq!(new(2.0, &["A", "B"], &one(Joint::Bend { radius: -1.0 })), MastersRefused::Radius(ab().0, ab().1, -1.0));
    assert_eq!(new(2.0, &["A", "B"], &one(Joint::Rip { gap: -1.0 })), MastersRefused::Gap(ab().0, ab().1, -1.0));
    let mut stray = joints;
    stray.insert(99, Joint::Seam);
    assert_eq!(new(2.0, &["A", "B"], &stray), MastersRefused::NotShared(99));
}
