#![allow(clippy::unwrap_used, clippy::panic)]

use std::f64::consts::{FRAC_PI_2, PI};

use cad_values::Vec3;
use solidcraft_kernel::api::record::{Loop2, Plane, Region2, Seg2, Vec2};
use solidcraft_kernel::{BoolOp, api, boolean, box_solid, cylinder, extrude, transform_matrix};
use solidcraft_math::prelude::*;

use super::hole_stacks;

/// #11615: the entry rise of a hole tilted along (3, 0, 4) / 5 on the top of a plate with twelve bores
/// looks only at the faces whose boxes hold the position, here the top face, and
/// still finds that face's rise, reach x 0.6 / 0.8. The old loop looked at every face.
#[test]
fn the_entry_rise_looks_only_at_faces_whose_boxes_hold_the_position() {
    let mut plate = box_solid(Vec3::ZERO, Vec3::new(80., 60., 10.)).unwrap();
    for i in 0..4 {
        for j in 0..3 {
            let bore = cylinder(Vec3::new(10. + 20. * f64::from(i), 10. + 20. * f64::from(j), -5.), Vec3::Z, 3.0, 20.0).unwrap();
            plate = boolean(&plate, &bore, BoolOp::Cut).unwrap().unwrap();
        }
    }
    let (s, c) = (0.6, 0.8);
    let at = Vec3::new(20., 30., 10.);
    let reach = 2.0;
    crate::entry_rise_body::FACES_LOOKED_AT.with(|n| n.set(0));
    let rise = crate::entry_rise_body::body_entry_rise(&plate, at, Vec3::new(s, 0., c), reach, 1e-6);
    let looked = crate::entry_rise_body::FACES_LOOKED_AT.with(core::cell::Cell::get);
    let faces = plate.face_count();
    assert!(faces >= 18, "{faces} faces");
    assert!((rise - reach * s / c).abs() < 1e-9, "rise {rise}, expected {}", reach * s / c);
    assert!(looked <= 3, "{looked} of {faces} faces looked at");
}

/// A hole of a body mirrored in SMLib is still a bore, where the mirror puts it: its wall's NURBS
/// form runs against its cylinder, and the shell's side is read as the cylinder's.
#[test]
fn a_mirrored_hole_is_still_a_bore() {
    let plate = box_solid(Vec3::ZERO, Vec3::new(30., 40., 20.)).unwrap();
    let hole = cylinder(Vec3::new(20., 20., -5.), Vec3::Z, 5.0, 30.0).unwrap();
    let holed = boolean(&plate, &hole, BoolOp::Cut).unwrap().unwrap();
    // The mirror in x = 0.
    let mirror = [[-1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    let mirrored = transform_matrix(&holed, mirror).unwrap();
    let o = crate::hole_stacks_data::Options { touching: 0.05, axis_tolerance: 0.1, slots: false, diameters: Vec::new() };
    for (what, body, x) in [("source", &holed, 20.0), ("mirrored", &mirrored, -20.0)] {
        let Ok(read) = hole_stacks(&[body], &o) else { panic!("{what}: hole stacks refused") };
        assert_eq!(read.lone.len(), 1, "{what}: {:?}", read.lone);
        let h = &read.lone[0];
        assert!((h.at.x - x).abs() < 1e-6 && (h.at.y - 20.).abs() < 1e-6, "{what}: {h:?}");
        assert!((h.d - 10.).abs() < 1e-9 && (h.depth - 20.).abs() < 1e-6, "{what}: {h:?}");
        // From one face of the plate to the other, either way along z.
        let end = h.at.z + h.axis.z * h.depth;
        assert!(h.axis.z.abs() > 1. - 1e-9, "{what}: {h:?}");
        assert!([h.at.z, end].iter().all(|z| z.abs() < 1e-6 || (z - 20.).abs() < 1e-6) && (end - h.at.z).abs() > 19., "{what}: {h:?}");
    }
}

/// A body whose kernel gives its topology and its exact faces and edges, the answers of the body
/// within, and points along its edges and its record only where it says so.
#[derive(Debug)]
struct Given {
    body: solidcraft_kernel::Body,
    points: bool,
    record: bool,
}

impl Given {
    fn held(self) -> solidcraft_kernel::Body {
        solidcraft_kernel::Body::held(std::sync::Arc::new(self))
    }
}

#[derive(Debug)]
struct ExactCurve(solidcraft_kernel::EdgeExact);

impl api::HeldCurve for ExactCurve {
    fn interval(&self) -> [f64; 2] {
        self.0.interval
    }
    fn point(&self, _: f64) -> Option<[f64; 3]> {
        None
    }
    fn tangent(&self, _: f64) -> Option<[f64; 3]> {
        None
    }
    fn exact(&self) -> Option<solidcraft_kernel::EdgeExact> {
        Some(self.0.clone())
    }
}

impl api::HeldBody for Given {
    fn backend(&self) -> api::BackendId {
        api::BackendId("no record")
    }
    fn export(&self) -> Result<api::Exported, api::BackendError> {
        if self.record {
            Ok(api::Exported { record: self.body.record().clone(), history: None })
        } else {
            Err(api::BackendError::Unsupported("no record".into()))
        }
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn topology(&self) -> Option<Result<api::HeldTopology, api::BackendError>> {
        Some(Ok(api::topology::of_record(self.body.record())))
    }
    fn vertex_point(&self, vertex: u64) -> Option<Result<[f64; 3], api::BackendError>> {
        self.body.vertex_point(vertex as usize).map(|p| Ok([p.x, p.y, p.z]))
    }
    fn edge_curve(&self, edge: u64) -> Option<Result<Box<dyn api::HeldCurve>, api::BackendError>> {
        self.body.edge_exact(edge as usize).map(|e| Ok(Box::new(ExactCurve(e)) as Box<dyn api::HeldCurve>))
    }
    fn face_exact(&self, face: u64) -> Option<Result<solidcraft_kernel::FaceExact, api::BackendError>> {
        self.body.face_exact(face as usize).map(Ok)
    }
    fn face_sense(&self, face: u64) -> Option<Result<bool, api::BackendError>> {
        self.body.face_sense(face as usize).map(Ok)
    }
    fn queries(&self) -> Option<Result<Box<dyn api::HeldQueries + '_>, api::BackendError>> {
        Some(Ok(Box::new(EdgePoints(solidcraft_kernel::query::Query::of(&self.body), self.points))))
    }
}

/// Points along edges, where the second part says so, and nothing else.
struct EdgePoints<'a>(solidcraft_kernel::query::Query<'a>, bool);

impl api::HeldQueries for EdgePoints<'_> {
    fn edge_points(&self, edge: u64, sag: f64) -> Option<Vec<(f64, [f64; 3])>> {
        if !self.1 {
            return None;
        }
        Some(self.0.edge_points(edge as usize, sag)?.into_iter().map(|(t, p)| (t, [p.x, p.y, p.z])).collect())
    }
    fn edge_at(&self, _: u64, _: f64) -> Option<([f64; 3], [f64; 3])> {
        None
    }
    fn edge_interval(&self, _: u64) -> Option<[f64; 2]> {
        None
    }
    fn edge_faces(&self, _: u64) -> Vec<u64> {
        Vec::new()
    }
    fn edge_is_line(&self, _: u64) -> bool {
        false
    }
    fn outline_stretches(&self, _: [f64; 3], _: f64) -> Result<Vec<api::query::OutlineStretch>, api::query::QueryRefused> {
        Ok(Vec::new())
    }
    fn edge_distance(&self, _: u64, _: [f64; 3], _: f64) -> Option<f64> {
        None
    }
    fn face_uv(&self, _: u64, _: [f64; 3], _: f64) -> Option<[f64; 2]> {
        None
    }
    fn face_normal(&self, _: u64, _: [f64; 2]) -> Option<[f64; 3]> {
        None
    }
    fn face_point(&self, _: u64, _: [f64; 2]) -> Option<[f64; 3]> {
        None
    }
    fn face_contains(&self, _: u64, _: [f64; 3], _: f64) -> bool {
        false
    }
    fn faces_at(&self, _: [f64; 3], _: f64) -> Vec<(f64, u64)> {
        Vec::new()
    }
    fn faces_against(&self, _: [f64; 3], _: &[([f64; 3], [f64; 3])], _: f64) -> Vec<u64> {
        Vec::new()
    }
    fn ray(&self, _: [f64; 3], _: [f64; 3], _: f64, _: f64) -> Result<Vec<(f64, u64, [f64; 3])>, u64> {
        Ok(Vec::new())
    }
    fn ray_known(&self, _: [f64; 3], _: [f64; 3], _: f64, _: f64) -> (Vec<(f64, u64, [f64; 3])>, Option<u64>) {
        (Vec::new(), None)
    }
    fn cylinder_angle_in_v(&self, _: u64) -> Option<bool> {
        None
    }
    fn cylinder_axial_extent(&self, _: u64, _: f64) -> Option<api::query::AxialExtent> {
        None
    }
    fn closest_in_ball_known(&self, _: [f64; 3], _: f64, _: f64) -> (Option<(f64, u64, [f64; 3])>, Vec<u64>) {
        (None, Vec::new())
    }
    fn sharp_edge_side(&self, _: u64, _: f64, _: f64) -> Option<bool> {
        None
    }
    fn sharp_convex_edges(&self, _: f64, _: f64) -> Vec<(u64, [f64; 2])> {
        Vec::new()
    }
    fn point_near_edges(&self, _: &[(u64, [f64; 2])], _: [f64; 3], _: f64) -> bool {
        false
    }
}

/// The holes of a body another kernel holds are found from what that kernel gives, its record not
/// made, and are solidcore's own of the same body. By hand, in a 60 x 40 x 20 plate: a Ø10 bore
/// through it is 20 deep; one with a 2 mm chamfer at its top is 20 deep with the chamfer; a Ø6 slot
/// 10 between its ends' axes is one bore; a bore with a keyway beside it is one bore of its arc; and
/// a Ø8 bore leaning by the angle whose tangent is 3/4 reaches 20 / 0.8 = 25 along its axis between
/// the points where the axis meets the faces, and 8/2 * 3/4 = 3 further at each end.
#[test]
fn the_bores_of_a_held_body_are_read_with_no_record() {
    let plate = || box_solid(Vec3::ZERO, Vec3::new(60., 40., 20.)).unwrap();
    let cut = |body: solidcraft_kernel::Body, tool: solidcraft_kernel::Body| boolean(&body, &tool, BoolOp::Cut).unwrap().unwrap();
    let rod = |x: f64, y: f64, r: f64| cylinder(Vec3::new(x, y, -5.), Vec3::Z, r, 30.0).unwrap();
    let block = |min: [f64; 3], max: [f64; 3]| box_solid(Vec3::from(min), Vec3::from(max)).unwrap();
    let through = cut(plate(), rod(20., 20., 5.));
    let chamfered = solidcraft_kernel::chamfer(&through, &[Vec3::new(25., 20., 20.)], 2.0).unwrap();
    let end = |x: f64, start: f64| Seg2::Arc { center: Vec2::new(x, 20.), radius: 3., start, sweep: -PI };
    let side = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let round_ended = Loop2 { segs: vec![side([20., 23.], [30., 23.]), end(30., FRAC_PI_2), side([30., 17.], [20., 17.]), end(20., -FRAC_PI_2)] };
    let outline = Loop2::polygon(&[Vec2::new(0., 0.), Vec2::new(60., 0.), Vec2::new(60., 40.), Vec2::new(0., 40.)]);
    let slot = extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![round_ended] }], 0., 20.).unwrap().remove(0);
    let keyway = cut(through.clone(), block([20., 18., -5.], [28., 22., 25.]));
    let lean = Vec3::new(0.6, 0., 0.8);
    let leaning = cut(plate(), cylinder(Vec3::new(30., 20., 10.) - lean * 40., lean, 4.0, 80.0).unwrap());
    let two = cut(chamfered.clone(), rod(45., 20., 2.));
    for (what, body, depths) in [
        ("through", through, &[20.0][..]),
        ("chamfered", chamfered, &[20.0]),
        ("slot", slot, &[20.0]),
        ("keyway", keyway, &[20.0]),
        ("leaning", leaning, &[31.0]),
        ("two", two, &[20.0, 20.0]),
        ("plain", plate(), &[]),
    ] {
        let held = Given { body: body.clone(), points: true, record: false }.held();
        let (own, found) = (super::hole_bores(&body).unwrap(), super::hole_bores(&held).unwrap());
        assert_eq!(own.len(), depths.len(), "{what}: {own:?}");
        assert_eq!(found.len(), depths.len(), "{what}: {found:?}");
        for ((a, b), depth) in own.iter().zip(&found).zip(depths) {
            assert!((b.t[1] - b.t[0] - depth).abs() < 2e-5, "{what}: {b:?}, {depth} deep");
            assert_eq!((&a.faces, &a.rims, a.slot, a.d), (&b.faces, &b.rims, b.slot, b.d), "{what}");
            assert!((a.point - b.point).len() < 1e-9 && (a.axis - b.axis).len() < 1e-12, "{what}: {a:?} {b:?}");
            assert!(a.t.iter().zip(b.t).all(|(x, y)| (x - y).abs() < 2e-5), "{what}: {a:?} {b:?}");
        }
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{what}: no record is made");
    }
}

/// Where a kernel gives no points along a wall's edges, a wall whose edges need them (a bore leaning
/// by the angle whose tangent is 3/4, 31 mm deep as above) is read from the record, and refused where
/// there is none; it is not left out. A straight bore's circles need no points, nor a record.
#[test]
fn a_wall_whose_edges_a_kernel_does_not_place_is_read_from_the_record_or_refused() {
    let bored = |axis: Vec3| {
        let plate = box_solid(Vec3::ZERO, Vec3::new(60., 40., 20.)).unwrap();
        boolean(&plate, &cylinder(Vec3::new(30., 20., 10.) - axis * 40., axis, 4.0, 80.0).unwrap(), BoolOp::Cut).unwrap().unwrap()
    };
    let o = crate::hole_stacks_data::Options { touching: 0.05, axis_tolerance: 0.1, slots: false, diameters: Vec::new() };
    let (straight, leaning) = (bored(Vec3::Z), bored(Vec3::new(0.6, 0., 0.8)));
    let depth = |bores: &[crate::hole_stacks::Bore]| bores.iter().map(|b| b.t[1] - b.t[0]).collect::<Vec<_>>();
    for (body, record, want) in [(&straight, false, 20.0), (&leaning, true, 31.0)] {
        let held = Given { body: body.clone(), points: false, record }.held();
        let found = depth(&super::hole_bores(&held).unwrap());
        assert!(found.len() == 1 && (found[0] - want).abs() < 2e-5, "{want}: {found:?}");
        assert_eq!(hole_stacks(&[&held], &o).unwrap().lone.len(), 1, "{want}");
    }
    let held = Given { body: leaning, points: false, record: false }.held();
    assert!(super::hole_bores(&held).is_err());
    assert!(hole_stacks(&[&held], &o).is_err());
}

/// A mesh body has no faces to read: it is a body without holes, alone and beside a plate.
#[test]
fn a_mesh_body_is_one_without_holes() {
    let corners = [Vec3::new(100., 0., 0.), Vec3::new(101., 0., 0.), Vec3::new(100., 1., 0.), Vec3::new(100., 0., 1.)];
    let mesh = solidcraft_kernel::mesh_body(&corners, &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]]).unwrap();
    assert!(mesh.is_mesh() && super::hole_bores(&mesh).unwrap().is_empty());
    let plate = box_solid(Vec3::ZERO, Vec3::new(30., 40., 20.)).unwrap();
    let holed = boolean(&plate, &cylinder(Vec3::new(20., 20., -5.), Vec3::Z, 5.0, 30.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let o = crate::hole_stacks_data::Options { touching: 0.05, axis_tolerance: 0.1, slots: false, diameters: Vec::new() };
    let read = hole_stacks(&[&mesh, &holed], &o).unwrap();
    assert!(read.stacks.is_empty() && read.lone.len() == 1 && read.lone[0].body == 1, "{read:?}");
}

/// A body of a kernel that gives neither its topology nor a record is refused, not taken for one
/// without holes.
#[test]
fn a_held_body_that_answers_nothing_has_no_hole_answer() {
    #[derive(Debug)]
    struct Mute;
    impl api::HeldBody for Mute {
        fn backend(&self) -> api::BackendId {
            api::BackendId("mute")
        }
        fn export(&self) -> Result<api::Exported, api::BackendError> {
            Err(api::BackendError::Invalid("no record".into()))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }
    let body = solidcraft_kernel::Body::held(std::sync::Arc::new(Mute));
    assert!(super::hole_bores(&body).is_err());
    let o = crate::hole_stacks_data::Options { touching: 0.05, axis_tolerance: 0.1, slots: false, diameters: Vec::new() };
    assert!(hole_stacks(&[&body], &o).is_err());
}
