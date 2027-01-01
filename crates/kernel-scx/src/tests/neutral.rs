//! Bodies read from the neutral model.

use std::collections::BTreeSet;

use solidcraft_kernel_api::{DefinitionKind, HeldTopology, Item, NotKept, NotKeptReason};

use super::*;
use crate::samples;

/// scx's own body through the model and back: every face and edge is one of the body read, and the
/// body is the same one.
#[test]
fn a_body_in_the_neutral_model_is_read_face_for_face() {
    for p in [BOX, CYLINDER, SPHERE, TORUS] {
        let b = made(p);
        let given = b.to_neutral().unwrap().unwrap();
        let back = read(&given).unwrap_or_else(|e| panic!("{p:?}: {e}"));
        let t = back.body.topology().unwrap().unwrap();
        let sorted = |mut ids: Vec<u64>| {
            ids.sort_unstable();
            ids
        };
        for (from, to, own, now) in [
            (back.faces.iter().map(|f| f.0).collect(), back.faces.iter().map(|f| f.1).collect(), given.faces.len(), t.faces.len()),
            (back.edges.iter().map(|e| e.0).collect(), back.edges.iter().map(|e| e.1).collect(), given.edges.len(), t.edges.len()),
        ] {
            assert_eq!(sorted(from), (0..own as u64).collect::<Vec<_>>(), "{p:?}");
            assert_eq!(sorted(to), (0..now as u64).collect::<Vec<_>>(), "{p:?}");
        }
        assert!(back.made_faces.is_empty() && back.made_edges.is_empty() && back.not_kept.is_empty(), "{p:?}: {back:?}");
        assert_eq!(t.regions.len(), 2, "{p:?}: the infinite region and the solid");
        for (was, is) in corners(&*b).into_iter().zip(corners(&*back.body)) {
            near("a corner read", is, was);
        }
        // An edge ends where its original does, and a face has the edges its original has.
        let ends = |n: &NeutralBody, id: u64| {
            let name = &n.edges.iter().find(|e| e.0 == id).unwrap().1;
            let edge = n.model.edges.iter().find(|e| e.id == *name).unwrap();
            let mut ends = [&edge.start, &edge.end].map(|end| n.model.vertices.iter().find(|v| v.id == *end).unwrap().point);
            ends.sort_by_key(|p| p.map(|c| (c * 1e3).round() as i64));
            ends
        };
        let edges = |t: &HeldTopology, id: u64| {
            let loops = &t.faces.iter().find(|f| f.id == id).unwrap().loops;
            let of = |l: &HeldLoop| if let HeldLoop::Edges(edges) = l { edges.iter().map(|e| e.0).collect() } else { Vec::new() };
            loops.iter().flat_map(of).collect::<BTreeSet<u64>>()
        };
        let again = back.body.to_neutral().unwrap().unwrap();
        for (own, now) in &back.edges {
            for (was, is) in ends(&given, *own).into_iter().zip(ends(&again, *now)) {
                near("an edge's end", is, was);
            }
        }
        let was = b.topology().unwrap().unwrap();
        for (own, now) in &back.faces {
            let read_as = |edge: u64| back.edges.iter().find(|e| e.0 == edge).unwrap().1;
            assert_eq!(edges(&was, *own).into_iter().map(read_as).collect::<BTreeSet<_>>(), edges(&t, *now), "{p:?}: face {own}");
        }
        // A face lies on the surface its original lay on: of its kind, in its place and of its size.
        let surface = |n: &NeutralBody, id: u64| {
            let name = &n.faces.iter().find(|f| f.0 == id).unwrap().1;
            let surface = &n.model.faces.iter().find(|f| f.id == *name).unwrap().surface;
            let carrier = &n.model.surfaces.iter().find(|s| s.id == *surface).unwrap().carrier;
            let (frame, sizes) = match *carrier {
                SurfaceCarrier::Plane { frame } => (frame, [0.0; 3]),
                SurfaceCarrier::Cylinder { frame, radius } | SurfaceCarrier::Sphere { frame, radius } => (frame, [radius, 0.0, 0.0]),
                SurfaceCarrier::Torus { frame, major, minor } => (frame, [major, minor, 0.0]),
                ref other => panic!("{p:?}: {other:?}"),
            };
            (std::mem::discriminant(carrier), [frame.origin, frame.axis, frame.x, sizes])
        };
        for (own, now) in &back.faces {
            let ((was, its), (is, now_its)) = (surface(&given, *own), surface(&again, *now));
            assert_eq!(was, is, "{p:?}");
            for (want, got) in its.into_iter().zip(now_its) {
                near("a face's surface", got, want);
            }
        }
    }
}

/// A wall the model holds only as a net is named with what it is: one turned as it goes along its
/// axis by its screw motion, one narrowing on the way as a construction. The flat ends cross whole, and
/// so does a wall that scx itself holds as a spline surface: neither is named.
#[test]
fn a_wall_that_crosses_only_as_a_net_is_named() {
    for (what, body, kind, count) in [
        ("a coil", samples::coil(), Some(DefinitionKind::ScrewWall), 4),
        ("a spring", samples::spring(), Some(DefinitionKind::ScrewWall), 1),
        ("a wire along a helix", samples::wire_along_a_helix(), None, 1),
        ("a twisted bar", samples::twisted_bar(), Some(DefinitionKind::ScrewWall), 4),
        ("a narrowing bar", samples::narrowing_bar(), Some(DefinitionKind::Construction), 4),
    ] {
        let given = body.unwrap_or_else(|e| panic!("{what}: {e}")).to_neutral().unwrap().unwrap();
        let mut walls: Vec<u64> = given
            .faces
            .iter()
            .filter(|(_, name)| {
                let surface = &given.model.faces.iter().find(|f| f.id == *name).unwrap().surface;
                let carrier = &given.model.surfaces.iter().find(|s| s.id == *surface).unwrap().carrier;
                !matches!(carrier, SurfaceCarrier::Plane { .. })
            })
            .map(|(id, _)| *id)
            .collect();
        walls.sort_unstable();
        assert_eq!((walls.len(), given.faces.len()), (count, count + 2), "{what}");
        let mut lost = given.not_kept.clone();
        lost.sort_by_key(|l| if let Item::Face(id) = l.item { id } else { panic!("{what}: {l:?}") });
        let named = |id| kind.map(|kind| NotKept { item: Item::Face(id), kind, reason: NotKeptReason::NotCarried });
        assert_eq!(lost, walls.into_iter().filter_map(named).collect::<Vec<_>>(), "{what}");
    }
}

/// What scx would change or leave out is refused with its reason; an open shell is read as a sheet
/// only where a sheet is given.
#[test]
fn a_body_that_would_not_be_read_as_given_is_refused() {
    let sheet = read(&open_box()).unwrap();
    let t = sheet.body.topology().unwrap().unwrap();
    assert_eq!((t.faces.len(), t.regions.len()), (5, 1), "no solid");

    let said = |given: &NeutralBody| read(given).unwrap_err().to_string();
    let whole = made(BOX).to_neutral().unwrap().unwrap();
    let mut open = open_box();
    open.model.bodies[0].kind = BodyKind::Solid;
    assert!(read(&open).is_err(), "a solid with a hole in its shell");
    let mut two = whole.clone();
    two.model.bodies.push(two.model.bodies[0].clone());
    assert!(said(&two).contains("2 bodies"), "{}", said(&two));
    let mut wired = whole.clone();
    wired.model.shells[0].wire_edges.push(wired.model.edges[0].id.clone());
    assert!(said(&wired).contains("wire edge"), "{}", said(&wired));
    let mut stray = whole;
    stray.faces[0].1 = "no such face".into();
    assert!(said(&stray).contains("no such face"), "{}", said(&stray));
}
