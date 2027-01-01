//! Faces, edges and corners found again by a point.

use super::*;
use crate::frame::upright;
use crate::picks;

/// Where the body's edge or face is among its own, by the interface's number.
fn edge_ids(body: &dyn HeldBody, points: &[Vec3]) -> Result<Vec<u64>, BackendError> {
    let body = ours(body);
    picks::edges("pick", body, points)?.into_iter().map(|e| body.ids().edge(e)).collect()
}

/// A pick a little off an edge finds it, two on one edge find it once, and one too far off finds none
/// and says where it looked.
#[test]
fn an_edge_is_found_by_a_point_near_it() {
    let body = made(BOX);
    let topology = body.topology().unwrap().unwrap();
    let ends = |id: u64| {
        let edge = topology.edges.iter().find(|e| e.id == id).unwrap();
        let vertices: Vec<_> = ours(&*body).brep().vertices().map(|v| v.point()).collect();
        edge.vertices.map(|v| (vertices[v as usize].x, vertices[v as usize].y))
    };
    let upright = edge_ids(&*body, &[v(1.2, 1.9, 10.0), v(1.0, 2.0, 30.0)]).unwrap();
    assert_eq!(upright.len(), 1);
    assert_eq!(ends(upright[0]), [(1.0, 2.0); 2]);
    let missed = edge_ids(&*body, &[v(1.0, 2.0, 10.0), v(6.0, 12.0, 33.0)]).unwrap_err();
    assert_eq!(missed.places(), [Place { on: PlaceOn::Operand(0), point: Some(v(6.0, 12.0, 33.0)), edge: None, face: None }]);
    assert!(matches!(missed.kind(), BackendError::Invalid(why) if why == "no edge near the pick at (6.000, 12.000, 33.000)"), "{missed}");
    assert!(matches!(edge_ids(&*body, &[v(f64::NAN, 0.0, 0.0)]), Err(BackendError::Invalid(_))));
}

/// What is given with each point stays with its edge or corner, also where two points pick the same.
#[test]
fn each_point_has_an_edge_and_a_corner_of_its_own() {
    let body = made(BOX);
    let body = ours(&*body);
    let points = [v(1.0, 2.0, 10.0), v(1.0, 2.0, 30.0), v(6.0, 2.0, 3.0), v(1.0, 2.0, 12.0)];
    let each = picks::edge_of_each("pick", body, &points).unwrap();
    assert_eq!(each.len(), 4);
    assert_eq!((each[0], each[3]), (each[1], each[0]));
    assert_ne!(each[0], each[2]);
    assert_eq!(picks::edges("pick", body, &points).unwrap(), [each[0], each[2]]);
    let brep = body.brep();
    let given: Vec<_> = brep.vertices().map(|c| (c.id(), c.point())).collect();
    let near: Vec<Vec3> = given.iter().rev().map(|(_, p)| v(p.x + 0.1, p.y, p.z - 0.1)).collect();
    let want: Vec<_> = given.iter().rev().map(|&(id, _)| id).collect();
    assert_eq!(picks::corner_of_each("pick", body, &near).unwrap(), want);
    let none = picks::corner_of_each("pick", body, &[v(-20.0, 0.0, 0.0)]).unwrap_err();
    assert!(matches!(none.kind(), BackendError::Invalid(why) if why == "no corner near the pick at (-20.000, 0.000, 0.000)"), "{none}");
}

/// Where a cylinder's seam ends, the rim is the edge that is meant.
#[test]
fn a_rim_goes_before_the_seam_that_ends_on_it() {
    let body = made(CYLINDER);
    let topology = body.topology().unwrap().unwrap();
    let seam = topology.edges.iter().find(|e| e.vertices[0] != e.vertices[1]).unwrap();
    for end in ours(&*body).brep().vertices().map(|v| v.point()) {
        let found = edge_ids(&*body, &[v(end.x, end.y, end.z)]).unwrap();
        assert_eq!(found.len(), 1);
        assert_ne!(found[0], seam.id, "at {end:?}");
    }
}

/// Both pieces of a wall that a line parts are one wall to a pick that takes the whole: the ends of
/// the rod, joined to it on another surface, stay out.
#[test]
fn a_wall_in_two_pieces_is_found_whole() {
    let rod = made(Primitive::Cylinder { base: Vec3::ZERO, axis: Vec3::Z, radius: 5.0, height: 20.0 });
    let low = Vec3::new(5.0, 0.0, 4.0);
    let wall = picks::whole_faces("pick", ours(&*rod), &[low]).unwrap();
    assert_eq!(wall.len(), 1);
    let across: scx_surface::Surface = scx_surface::Plane::new(upright(v(0.0, 0.0, 10.0)).unwrap()).into();
    let parted = with_cx("split", &Document::default(), |cx| {
        let done = scx_boolean::split_faces(ours(&*rod).brep(), &wall, &[scx_boolean::Tool::Surface(&across)], cx);
        Ok(ScxBody::hold(done.unwrap().body))
    });
    let parted = parted.unwrap();
    assert_eq!(parted.brep().faces().len(), 4);
    let one = picks::faces("pick", &parted, &[low]).unwrap();
    assert_eq!(one.len(), 1);
    let both = picks::whole_faces("pick", &parted, &[low]).unwrap();
    assert_eq!((both.len(), both[0]), (2, one[0]));
    assert_eq!(picks::faces("pick", &parted, &[v(5.0, 0.0, 16.0)]).unwrap(), both[1..]);
    let none = picks::faces("pick", &parted, &[v(0.0, 0.0, 10.0)]).unwrap_err();
    assert!(matches!(none.kind(), BackendError::Invalid(why) if why == "no face near the pick at (0.000, 0.000, 10.000)"), "{none}");
}
