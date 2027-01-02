use cad_geom::det::DetMath;
use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;

use super::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History, Side};
use crate::history::BodyHistory;
use crate::{Body, box_solid, transform};

fn face(operand: usize, face: usize) -> FaceOrigin {
    FaceOrigin::Face { operand, face }
}

fn prov(origins: Vec<FaceOrigin>, change: Change) -> FaceProv {
    FaceProv { origins, change }
}

fn centroids(b: &Body) -> Vec<Vec3> {
    b.faces(1e-3).unwrap().into_iter().map(|f| f.centroid).collect()
}

#[test]
fn a_transform_keeps_every_face_and_edge_in_place() {
    let a = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let t = Vec3::new(5.0, -3.0, 2.0);
    let moved = transform(&a, t, Vec3::ZERO, Vec3::Z, 0.7).unwrap();
    let h = moved.history().unwrap();
    h.check(&moved, &[&a]).unwrap();
    assert!(h.faces.iter().enumerate().all(|(i, f)| f.origins == vec![face(0, i)] && f.change == Change::Kept));
    // Face i of the result is face i of the input, moved.
    let rot = |p: Vec3| {
        let (s, c) = 0.7f64.det_sin_cos();
        Vec3::new(p.x * c - p.y * s, p.x * s + p.y * c, p.z) + t
    };
    for (before, after) in centroids(&a).into_iter().zip(centroids(&moved)) {
        assert!(rot(before).dist(after) < 1e-6, "{before:?} → {after:?}");
    }
    // Each edge separates the same faces it did.
    let (ea, em) = (super::edge_faces(a.record()), super::edge_faces(moved.record()));
    assert_eq!(ea, em);
    assert!(h.edges.iter().all(|e| e.faces.len() == 2 && e.origins.len() == 1));
    // The history's edges are the tessellation's edges, bounding the same faces.
    let mesh = moved.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap();
    let mesh_faces: Vec<Vec<usize>> = mesh.edge_faces.iter().map(|fs| fs.iter().map(|f| *f as usize).collect()).collect();
    assert_eq!(mesh_faces, h.edges.iter().map(|e| e.faces.clone()).collect::<Vec<_>>());
}

/// Joining an extrusion: the tool came from a sketch (no operand bodies), so substituting its
/// history removes it from the operand list and its faces become generated profile faces.
#[test]
fn substitute_a_body_made_from_a_sketch() {
    let extrude = History {
        operands: 0,
        faces: vec![prov(vec![FaceOrigin::Cap { end: false }], Change::Generated), prov(vec![FaceOrigin::Profile { segment: 3 }], Change::Generated)],
        edges: vec![EdgeProv { faces: vec![0, 1], origins: vec![] }],
    };
    let mut join = History {
        operands: 2,
        faces: vec![prov(vec![face(0, 2)], Change::Modified), prov(vec![face(1, 1)], Change::Kept)],
        edges: vec![EdgeProv { faces: vec![0, 1], origins: vec![EdgeOrigin::meet(face(0, 2), face(1, 1))] }],
    };
    join.substitute(1, &extrude).unwrap();
    assert_eq!(join.operands, 1);
    assert_eq!(join.faces[0], prov(vec![face(0, 2)], Change::Modified));
    assert_eq!(join.faces[1], prov(vec![FaceOrigin::Profile { segment: 3 }], Change::Generated));
    assert_eq!(join.edges[0].origins, vec![EdgeOrigin::meet(face(0, 2), FaceOrigin::Profile { segment: 3 })]);
}

#[test]
fn bodies_without_reported_history_have_none() {
    let a = box_solid(Vec3::ZERO, Vec3::new(4.0, 3.0, 1.0)).unwrap();
    let bare = Body::from_record(a.record().clone()).unwrap();
    assert!(bare.history().is_none());
}

/// Items numbered across four operands of 6, 0, 2 and 4 faces and 12, 0, 3 and 9 edges. Faces 0 to 5
/// are operand 0's, 6 and 7 operand 2's, 8 to 11 operand 3's; edges 0 to 11, 12 to 14 and 15 to 23
/// likewise. The operand with none is passed over, and an item past the end names no operand (4).
#[test]
fn a_parts_items_are_found_in_their_operands_by_their_number() {
    let a = box_solid(Vec3::ZERO, Vec3::new(4.0, 3.0, 1.0)).unwrap();
    let mut part = solidcore_record::brep::part::compound(&[a.record(), a.record()]).unwrap();
    part.faces = vec![11, 8, 7, 6, 5, 0, 12];
    part.edges = vec![23, 15, 14, 12, 11, 0, 24];
    let h = super::of_part(&part, &[(6, 12), (0, 0), (2, 3), (4, 9)]);
    let faces: Vec<FaceOrigin> = h.faces.iter().flat_map(|f| f.origins.clone()).collect();
    assert_eq!(faces, [face(3, 3), face(3, 0), face(2, 1), face(2, 0), face(0, 5), face(0, 0), face(4, 0)]);
    let edges: Vec<EdgeOrigin> = h.edges.iter().flat_map(|e| e.origins.clone()).collect();
    let expected = [(3, 8), (3, 0), (2, 2), (2, 0), (0, 11), (0, 0), (4, 0)].map(|(operand, edge)| EdgeOrigin::Edge { operand, edge });
    assert_eq!(edges, expected);
    assert!(h.operands == 4 && h.faces.iter().all(|f| f.change == Change::Kept));
}

#[test]
fn check_refuses_a_history_that_does_not_describe_the_body() {
    let a = box_solid(Vec3::ZERO, Vec3::new(4.0, 3.0, 1.0)).unwrap();
    let mut h = History::identity(&a);
    h.check(&a, &[&a]).unwrap();
    assert!(h.check(&a, &[]).is_err(), "operand count");
    let mut short = h.clone();
    short.faces.pop();
    assert!(short.check(&a, &[&a]).is_err(), "face count");
    let mut reversed = h.clone();
    reversed.edges[0].origins = vec![EdgeOrigin::Meet { a: face(0, 2).into(), b: face(0, 1).into() }];
    assert!(reversed.check(&a, &[&a]).is_err(), "meeting sides out of order");
    reversed.edges[0].origins = vec![EdgeOrigin::meet(face(0, 2), Side::new([face(0, 1), face(0, 6)]).unwrap())];
    assert!(reversed.check(&a, &[&a]).is_err(), "a side's origin beyond the operand's faces");
    reversed.edges[0].origins = vec![EdgeOrigin::meet(face(0, 2), Side::new([face(0, 1), face(0, 5)]).unwrap())];
    reversed.check(&a, &[&a]).unwrap();
    h.faces[0].origins = vec![face(0, 6)];
    assert!(h.check(&a, &[&a]).is_err(), "origin beyond the operand's faces");
    assert!(a.clone().with_history(h, &[&a]).is_err());
}

/// A two-step chain: op1 makes B from (A0, A1); op2 makes C from (X, B, Y). Composing puts
/// A0, A1 in B's place: C's operands become (X, A0, A1, Y).
#[test]
fn substitute_composes_kept_split_merged_and_generated_faces() {
    let op1 = History {
        operands: 2,
        faces: vec![
            prov(vec![face(0, 0)], Change::Kept),                              // B0 = A0.f0
            prov(vec![face(0, 1)], Change::Split),                             // B1, B2 = pieces of A0.f1
            prov(vec![face(0, 1)], Change::Split),                             //
            prov(vec![face(1, 4)], Change::Modified),                          // B3 = A1.f4 trimmed
            prov(vec![FaceOrigin::Profile { segment: 2 }], Change::Generated), // B4 new
        ],
        edges: vec![
            EdgeProv { faces: vec![0, 1], origins: vec![EdgeOrigin::Edge { operand: 0, edge: 7 }] },
            EdgeProv { faces: vec![3, 4], origins: vec![EdgeOrigin::meet(face(1, 4), FaceOrigin::Profile { segment: 2 })] },
        ],
    };
    let mut op2 = History {
        operands: 3,
        faces: vec![
            prov(vec![face(1, 0)], Change::Kept),                                    // kept B0 → kept A0.f0
            prov(vec![face(1, 1), face(1, 2)], Change::Merged),                      // B1 + B2 rejoined → one origin
            prov(vec![face(1, 3)], Change::Kept),                                    // kept B3 → modified A1.f4
            prov(vec![face(1, 4)], Change::Modified),                                // trimmed generated face
            prov(vec![face(0, 5), face(2, 1)], Change::Merged),                      // X and Y faces renumbered
            prov(vec![FaceOrigin::Edge { operand: 1, edge: 0 }], Change::Generated), // blend of B's edge 0
        ],
        edges: vec![
            EdgeProv { faces: vec![0, 1], origins: vec![EdgeOrigin::Edge { operand: 1, edge: 1 }] },
            EdgeProv { faces: vec![2, 4], origins: vec![EdgeOrigin::meet(face(1, 3), face(2, 1))] },
            EdgeProv { faces: vec![4, 5], origins: vec![EdgeOrigin::Edge { operand: 2, edge: 3 }] },
        ],
    };
    op2.substitute(1, &op1).unwrap();
    assert_eq!(op2.operands, 4);
    let f = &op2.faces;
    assert_eq!(f[0], prov(vec![face(1, 0)], Change::Kept));
    // Two pieces of one face, merged back: one origin, so not a merge across faces, and no
    // other face comes from it, so not split.
    assert_eq!(f[1], prov(vec![face(1, 1)], Change::Modified));
    assert_eq!(f[2], prov(vec![face(2, 4)], Change::Modified));
    assert_eq!(f[3], prov(vec![FaceOrigin::Profile { segment: 2 }], Change::Generated));
    assert_eq!(f[4], prov(vec![face(0, 5), face(3, 1)], Change::Merged));
    assert_eq!(f[5], prov(vec![FaceOrigin::Edge { operand: 1, edge: 7 }], Change::Generated));
    let e = &op2.edges;
    assert_eq!(e[0].origins, vec![EdgeOrigin::meet(face(2, 4), FaceOrigin::Profile { segment: 2 })]);
    assert_eq!(e[1].origins, vec![EdgeOrigin::meet(face(2, 4), face(3, 1))]);
    assert_eq!(e[2].origins, vec![EdgeOrigin::Edge { operand: 3, edge: 3 }]);
}

#[test]
fn substitute_refuses_lineage_it_cannot_express_and_leaves_history_unchanged() {
    let inner = History {
        operands: 1,
        faces: vec![prov(vec![FaceOrigin::Profile { segment: 0 }], Change::Generated)],
        edges: vec![EdgeProv { faces: vec![0], origins: vec![] }],
    };
    // An offset of a face the inner operation generated.
    let mut offset = History { operands: 1, faces: vec![prov(vec![FaceOrigin::Offset { operand: 0, face: 0 }], Change::Generated)], edges: vec![] };
    let before = offset.clone();
    assert!(offset.substitute(0, &inner).is_err());
    assert_eq!(offset, before);
    // A blend of an edge the inner operation generated.
    let mut blend = History { operands: 1, faces: vec![prov(vec![FaceOrigin::Edge { operand: 0, edge: 0 }], Change::Generated)], edges: vec![] };
    assert!(blend.substitute(0, &inner).is_err());
    // A meeting with a face the inner operation made from nothing.
    let bare = History { operands: 0, faces: vec![prov(vec![], Change::Generated)], edges: vec![] };
    let mut meet = History {
        operands: 1,
        faces: vec![prov(vec![face(0, 0)], Change::Modified), prov(vec![FaceOrigin::Cap { end: true }], Change::Generated)],
        edges: vec![EdgeProv { faces: vec![0, 1], origins: vec![EdgeOrigin::meet(face(0, 0), FaceOrigin::Cap { end: true })] }],
    };
    let before = meet.clone();
    assert!(meet.substitute(0, &bare).is_err());
    assert_eq!(meet, before);
    // Out-of-range references and operands.
    let mut bad = History { operands: 1, faces: vec![prov(vec![face(0, 9)], Change::Kept)], edges: vec![] };
    assert!(bad.substitute(0, &inner).is_err());
    assert!(bad.substitute(3, &inner).is_err());
}

/// A side is a set: sorted, without repeats, never empty; a meeting puts the lesser side first.
#[test]
fn sides_and_meetings_are_canonical() {
    let side = |o: &[FaceOrigin]| Side::new(o.iter().copied()).unwrap();
    assert_eq!(side(&[face(1, 2), face(0, 5), face(1, 2)]).origins(), [face(0, 5), face(1, 2)]);
    assert!(Side::new([]).is_none());
    assert_eq!(Side::from(face(0, 1)).single(), Some(face(0, 1)));
    assert_eq!(side(&[face(0, 1), face(0, 2)]).single(), None);
    let (x, y) = (side(&[face(1, 0)]), side(&[face(0, 3), face(0, 4)]));
    assert_eq!(EdgeOrigin::meet(x.clone(), y.clone()), EdgeOrigin::meet(y.clone(), x.clone()));
    assert_eq!(EdgeOrigin::meet(x.clone(), y.clone()), EdgeOrigin::Meet { a: y, b: x });
    assert_eq!(EdgeOrigin::meet(face(2, 0), face(1, 0)), EdgeOrigin::meet(face(1, 0), face(2, 0)));
}

/// An edge meeting a face the inner operation merged: that side becomes the merged face's
/// origins, and the other side stays one face.
#[test]
fn substitute_composes_a_meeting_with_a_merged_face() {
    // Heal-like: the inner operation joined faces 1 and 2 of its operand into its face 0.
    let inner = History {
        operands: 1,
        faces: vec![prov(vec![face(0, 1), face(0, 2)], Change::Merged), prov(vec![face(0, 0)], Change::Kept)],
        edges: vec![EdgeProv { faces: vec![0, 1], origins: vec![EdgeOrigin::Edge { operand: 0, edge: 4 }] }],
    };
    // Blend-like: a face in place of the inner edge 0, meeting both inner faces.
    let mut outer = History {
        operands: 1,
        faces: vec![
            prov(vec![face(0, 0)], Change::Modified),
            prov(vec![face(0, 1)], Change::Modified),
            prov(vec![FaceOrigin::Edge { operand: 0, edge: 0 }], Change::Generated),
        ],
        edges: vec![
            EdgeProv { faces: vec![0, 2], origins: vec![EdgeOrigin::meet(face(0, 0), FaceOrigin::Edge { operand: 0, edge: 0 })] },
            EdgeProv { faces: vec![1, 2], origins: vec![EdgeOrigin::meet(face(0, 1), FaceOrigin::Edge { operand: 0, edge: 0 })] },
        ],
    };
    outer.substitute(0, &inner).unwrap();
    let blend = Side::from(FaceOrigin::Edge { operand: 0, edge: 4 });
    let merged = Side::new([face(0, 2), face(0, 1)]).unwrap();
    assert_eq!(outer.faces[0], prov(vec![face(0, 1), face(0, 2)], Change::Merged));
    assert_eq!(outer.edges[0].origins, [EdgeOrigin::meet(blend.clone(), merged)]);
    assert_eq!(outer.edges[1].origins, [EdgeOrigin::meet(blend, face(0, 0))]);
    // Renumbering joins operands within a side, and keeps the meeting canonical.
    let mut two = History {
        operands: 2,
        faces: vec![],
        edges: vec![EdgeProv { faces: vec![], origins: vec![EdgeOrigin::meet(Side::new([face(0, 3), face(1, 3)]).unwrap(), face(1, 0))] }],
    };
    two.renumber(&[Some(1), Some(1)], 2).unwrap();
    assert_eq!(two.edges[0].origins, [EdgeOrigin::meet(face(1, 0), face(1, 3))]);
}

#[test]
fn face_sources_follow_kept_split_and_agreeing_merged_faces() {
    let a = box_solid(Vec3::ZERO, Vec3::new(4.0, 3.0, 1.0)).unwrap().with_box_certificate(7).unwrap();
    let src = |i: usize| a.face_sources().unwrap()[i].clone();
    assert!(src(0).is_some() && src(1).is_some() && src(0) != src(1));
    let h = History {
        operands: 1,
        faces: vec![
            prov(vec![face(0, 0)], Change::Kept),
            prov(vec![face(0, 1)], Change::Split),
            prov(vec![face(0, 0), face(0, 1)], Change::Merged),
            prov(vec![face(0, 2), face(0, 2)], Change::Merged),
            prov(vec![FaceOrigin::Cap { end: true }], Change::Generated),
        ],
        edges: vec![],
    };
    let s = h.face_sources(&[&a]);
    assert_eq!(s, vec![src(0), src(1), None, src(2), None]);
}

/// A side drawn in two collinear pieces (here the bottom edge, split at x = 10) sweeps into one
/// side face over both pieces, not two coplanar faces with an edge between them (#1788).
#[test]
fn collinear_profile_lines_extrude_into_one_side_face() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let pts = [(0.0, 0.0), (10.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)].map(|(x, y)| Vec2::new(x, y));
    let region = Region2 { outer: Loop2::polygon(&pts), holes: vec![] };
    // Plain `extrude` keeps a face per segment (sheet metal's flat pattern relies on it).
    assert_eq!(crate::extrude(&Plane::XY, std::slice::from_ref(&region), 0.0, 5.0).unwrap()[0].face_count(), 7);
    let body = crate::extrude_whole_sides(&Plane::XY, &[region], 0.0, 5.0, &|_, _| false).unwrap().pop().unwrap();
    assert_eq!(body.face_count(), 6, "a box has six faces");
    assert!((crate::measure(&body).unwrap().volume - 1000.0).abs() < 1e-9);
    let h = body.history().unwrap();
    h.check(&body, &[]).unwrap();
    let mut sides: Vec<Vec<FaceOrigin>> =
        h.faces.iter().map(|f| f.origins.clone()).filter(|o| matches!(o.first(), Some(FaceOrigin::Profile { .. }))).collect();
    sides.sort();
    assert_eq!(
        sides,
        vec![
            vec![FaceOrigin::Profile { segment: 0 }, FaceOrigin::Profile { segment: 1 }],
            vec![FaceOrigin::Profile { segment: 2 }],
            vec![FaceOrigin::Profile { segment: 3 }],
            vec![FaceOrigin::Profile { segment: 4 }],
        ],
        "the bottom side is generated by both its pieces"
    );
    // A corner is not a straight run: an L-shaped step keeps its faces.
    let step = [(0.0, 0.0), (10.0, 0.0), (10.0, 5.0), (20.0, 5.0), (20.0, 10.0), (0.0, 10.0)].map(|(x, y)| Vec2::new(x, y));
    let body = crate::extrude_whole_sides(&Plane::XY, &[Region2 { outer: Loop2::polygon(&step), holes: vec![] }], 0.0, 5.0, &|_, _| false)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(body.face_count(), 8);
}

/// Joining arcs before a revolution must retain every original profile segment in its wall's
/// history. A partial turn still has its two separately named caps.
#[test]
fn joined_revolve_arcs_keep_every_profile_origin_and_partial_turn_caps() {
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    let region = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(0.0, 5.0), b: Vec2::new(0.0, -5.0) },
                Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: -FRAC_PI_2, sweep: FRAC_PI_2 },
                Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: 0.0, sweep: FRAC_PI_2 },
            ],
        },
        holes: vec![],
    };
    let wall = vec![FaceOrigin::Profile { segment: 1 }, FaceOrigin::Profile { segment: 2 }];
    for angle in [TAU, PI] {
        let body = crate::revolve_joining_arcs(&Plane::XZ, std::slice::from_ref(&region), Vec2::ZERO, Vec2::Y, angle).unwrap().pop().unwrap();
        let history = body.history().unwrap();
        history.check(&body, &[]).unwrap();
        let walls: Vec<_> =
            history.faces.iter().filter(|face| face.origins.iter().any(|origin| matches!(origin, FaceOrigin::Profile { .. }))).collect();
        assert_eq!(walls.len(), 1, "the joined arcs generate one wall: {:?}", history.faces);
        assert_eq!(walls[0].origins, wall, "both original arcs name the merged wall");
        assert_eq!(walls[0].change, Change::Generated);
        for end in [false, true] {
            let caps: Vec<_> = history.faces.iter().filter(|face| face.origins == vec![FaceOrigin::Cap { end }]).collect();
            assert_eq!(caps.len(), usize::from(angle < TAU), "caps only belong to a partial turn: {:?}", history.faces);
        }
        assert_eq!(history.faces.len(), if angle < TAU { 3 } else { 1 });
    }
}

/// A side another profile's lines meet is held in pieces split where they meet it. The Revolve
/// feature turns each straight run of pieces into one face generated by all of them, as Extrude
/// sweeps it into one side face (#1788), not a face per piece (#44585). The quadrilateral (10, 0),
/// (30, 0), (30, 30), (10, 20) turns about the y axis: its side along the axis is split at y = 5
/// and 15 (a cylinder), its slanted top at x = 25 and 15 (a cone). By Pappus its volume is the
/// angle times the area's moment about the axis, the integral of x (20 + (x - 10) / 2) over x from
/// 10 to 30, which is 8000 + 7000 / 3 = 31000 / 3.
#[test]
fn collinear_profile_lines_revolve_into_one_face() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    use std::f64::consts::{FRAC_PI_2, TAU};
    let pts = [(10.0, 0.0), (30.0, 0.0), (30.0, 5.0), (30.0, 15.0), (30.0, 30.0), (25.0, 27.5), (15.0, 22.5), (10.0, 20.0)];
    let region = Region2 { outer: Loop2::polygon(&pts.map(|(x, y)| Vec2::new(x, y))), holes: vec![] };
    assert!(region.outer.is_ccw());
    let profile = |segments: &[usize]| segments.iter().map(|&segment| FaceOrigin::Profile { segment }).collect::<Vec<_>>();
    for angle in [TAU, FRAC_PI_2] {
        let caps = if angle < TAU { 2 } else { 0 };
        // A plain revolve keeps a face per segment, as a plain extrude does.
        let apart = crate::revolve(&Plane::XY, std::slice::from_ref(&region), Vec2::ZERO, Vec2::Y, angle).unwrap().remove(0);
        assert_eq!(apart.face_count(), 8 + caps);
        let body =
            crate::build::revolve_joining_arcs_and_curves(&Plane::XY, std::slice::from_ref(&region), Vec2::ZERO, Vec2::Y, angle, &|_, _| false)
                .unwrap()
                .remove(0);
        assert!(body.validity().is_empty(), "{angle}: {:?}", body.validity());
        assert_eq!(body.face_count(), 4 + caps, "{angle}: a face per side of the quadrilateral");
        let want = angle * 31000.0 / 3.0;
        for got in [crate::measure(&body).unwrap().volume, crate::measure(&apart).unwrap().volume] {
            assert!((got - want).abs() < 1e-9 * want, "{angle}: {got} instead of {want}");
        }
        let h = body.history().unwrap();
        h.check(&body, &[]).unwrap();
        let mut sides: Vec<Vec<FaceOrigin>> =
            h.faces.iter().map(|f| f.origins.clone()).filter(|o| matches!(o.first(), Some(FaceOrigin::Profile { .. }))).collect();
        sides.sort();
        assert_eq!(sides, vec![profile(&[0]), profile(&[1, 2, 3]), profile(&[4, 5, 6]), profile(&[7])], "{angle}: each side over its pieces");
    }
}

/// The pieces of one ellipse (four conic quarters) or one spline (its cubic spans) that the
/// caller calls one curve sweep into one wall generated by all of them, the same solid as a face
/// per piece: the ellipse's volume is π a b h. Pieces not called one curve keep a face each.
#[test]
fn pieces_of_one_curve_extrude_into_one_wall() {
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    let v = Vec2::new;
    let (c, u, w) = (v(1.0, 2.0), v(10.0, 0.0), v(0.0, 5.0));
    let corners = [c + u, c + w, c - u, c - w];
    let ellipse: Vec<Seg2> = (0..4)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            Seg2::Conic { a, apex: a + b - c, b, w: std::f64::consts::FRAC_1_SQRT_2 }
        })
        .collect();
    // A cubic spline's three spans (C2 at its joints, on unequal knot spans), closed by lines.
    let spline = vec![
        Seg2::Cubic {
            p0: v(0.0, 0.0),
            p1: v(3.478154619431441, -1.9606112245268097),
            p2: v(6.956309238862882, -3.921222449053619),
            p3: v(10.0, -3.0),
        },
        Seg2::Cubic {
            p0: v(10.0, -3.0),
            p1: v(13.55861013478923, -1.9229288384169465),
            p2: v(16.52332013301099, 3.0935296384274267),
            p3: v(20.0, 4.0),
        },
        Seg2::Cubic {
            p0: v(20.0, 4.0),
            p1: v(23.067612954017893, 4.799814860722723),
            p2: v(26.533806477008945, 2.3999074303613614),
            p3: v(30.0, 0.0),
        },
        Seg2::Line { a: v(30.0, 0.0), b: v(30.0, 20.0) },
        Seg2::Line { a: v(30.0, 20.0), b: v(0.0, 20.0) },
        Seg2::Line { a: v(0.0, 20.0), b: v(0.0, 0.0) },
    ];
    for (segs, walls, pieces) in [(ellipse, 1, 4), (spline, 4, 3)] {
        let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
        let apart = crate::extrude_whole_sides(&Plane::XY, std::slice::from_ref(&region), 0.0, 7.0, &|_, _| false).unwrap().remove(0);
        let body = crate::extrude_whole_sides(&Plane::XY, std::slice::from_ref(&region), 0.0, 7.0, &|_, _| true).unwrap().remove(0);
        assert_eq!(apart.face_count(), 2 + walls - 1 + pieces, "a face per piece when they are not one curve");
        assert_eq!(body.face_count(), 2 + walls, "one wall over the curve's pieces");
        let (joined, each) = (crate::measure(&body).unwrap().volume, crate::measure(&apart).unwrap().volume);
        assert!((joined - each).abs() < 1e-9 * each, "{joined} vs {each}");
        let h = body.history().unwrap();
        h.check(&body, &[]).unwrap();
        let curved: Vec<Vec<FaceOrigin>> = h.faces.iter().map(|f| f.origins.clone()).filter(|o| o.len() > 1).collect();
        assert_eq!(curved.len(), 1, "{:?}", h.faces);
        let mut segments: Vec<usize> =
            curved[0].iter().filter_map(|o| if let FaceOrigin::Profile { segment } = o { Some(*segment) } else { None }).collect();
        segments.sort();
        assert_eq!(segments, (0..pieces).collect::<Vec<_>>(), "the wall is generated by every piece of the curve");
        if walls == 1 {
            let exact = std::f64::consts::PI * 10.0 * 5.0 * 7.0;
            assert!((joined - exact).abs() < 1e-6 * exact, "{joined} vs π a b h = {exact}");
        }
    }
}

/// A tapered extrude joins a side drawn in collinear pieces as the straight extrude does
/// (#1788): one sloped face generated by both pieces, and the same solid as a side in one piece.
#[test]
fn collinear_profile_lines_taper_into_one_side_face() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let polygon =
        |pts: &[(f64, f64)]| Region2 { outer: Loop2::polygon(&pts.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>()), holes: vec![] };
    let split = polygon(&[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)]);
    let whole = polygon(&[(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)]);
    let taper = 5f64.to_radians();
    for (from, to, foot) in [(0.0, 5.0, 0.0), (-1.0, 5.0, 1.0)] {
        let body = crate::extrude_tapered_between(&Plane::XY, &split, from, to, foot, 1.0, taper, crate::DraftCorner::default()).unwrap();
        let reference = crate::extrude_tapered_between(&Plane::XY, &whole, from, to, foot, 1.0, taper, crate::DraftCorner::default()).unwrap();
        assert_eq!(body.face_count(), reference.face_count(), "{from}..{to} foot {foot}: as many faces as one piece");
        let (v, w) = (crate::measure(&body).unwrap().volume, crate::measure(&reference).unwrap().volume);
        assert!((v - w).abs() < 1e-9 * w, "{v} vs {w}");
        let h = body.history().unwrap();
        h.check(&body, &[]).unwrap();
        assert!(
            h.faces.iter().any(|f| f.origins == vec![FaceOrigin::Profile { segment: 0 }, FaceOrigin::Profile { segment: 1 }]),
            "the bottom side is generated by both its pieces"
        );
    }
}

/// Loose sheets on their way into a sew are a shell each, and the export that numbers them for the
/// history refused more than twice `MAX_SHELLS` (2,048) of them: the sew was right and its history
/// gone, so a Form of 522 faces with one triangle (a sheet for each quarter of a face) could not
/// finish (#38761). Here 47 x 47 unit squares in a plane, each its own sheet: every face of the one
/// sewn sheet names the one square its middle is in.
#[test]
fn sewing_more_sheets_than_a_file_may_hold_shells_keeps_every_face_s_source() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    const SIDE: usize = 47;
    const { assert!(SIDE * SIDE > 2 * solidcore_record::brep::MAX_SHELLS) };
    let squares: Vec<Body> = (0..SIDE * SIDE)
        .map(|k| {
            let (x, y) = ((k % SIDE) as f64, (k / SIDE) as f64);
            let corners = [Vec2::new(x, y), Vec2::new(x + 1.0, y), Vec2::new(x + 1.0, y + 1.0), Vec2::new(x, y + 1.0)];
            crate::patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap()
        })
        .collect();
    let inputs: Vec<&Body> = squares.iter().collect();
    let sewn = crate::stitch(&inputs, 1e-7).unwrap();
    assert_eq!((sewn.shell_count(), sewn.face_count()), (1, SIDE * SIDE));
    let h = sewn.history().expect("the sew keeps its history");
    h.check(&sewn, &inputs).unwrap();
    for (f, middle) in h.faces.iter().zip(centroids(&sewn)) {
        let square = middle.y.floor() as usize * SIDE + middle.x.floor() as usize;
        assert_eq!(f.origins, vec![face(square, 0)], "the face at {middle:?}");
    }
}
