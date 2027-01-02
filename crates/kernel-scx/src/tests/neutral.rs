//! Bodies read from the neutral model.

use std::collections::{BTreeSet, HashSet};

use solidcraft_kernel_api::neutral::definition::{Against, BallPatch, Claim, ClaimBasis, CurveForm, Defined, Offset};
use solidcraft_kernel_api::neutral::{Curve, CurveCarrier, Kind, LengthUnit, NurbsCurve, NurbsSurface, Sense, SurfaceDefinition, key};
use solidcraft_kernel_api::{DefinitionKind, HeldTopology, Item, Moved, MovedWhat, NotKept, NotKeptReason};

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

/// The box with its far side in x, the plane x = 11, given as a net from corner to corner that is
/// `definition`, and the giver's id of that face.
fn box_with_a_side_defined_as(definition: impl FnOnce(&Model) -> SurfaceDefinition) -> (NeutralBody, u64) {
    let mut given = made(BOX).to_neutral().unwrap().unwrap();
    let definition = definition(&given.model);
    let m = &mut given.model;
    let at =
        m.surfaces.iter().position(|s| matches!(s.carrier, SurfaceCarrier::Plane { frame } if frame.axis[0].abs() > 0.5 && frame.origin[0] > 10.5));
    let side = &mut m.surfaces[at.unwrap()];
    let SurfaceCarrier::Plane { frame } = side.carrier else { panic!("a plane") };
    // The net's normal is the plane's: y then z where that is +x, else z then y.
    let point = |u: f64, v: f64| if frame.axis[0] > 0.0 { [11.0, 2.0 + 20.0 * u, 3.0 + 30.0 * v] } else { [11.0, 2.0 + 20.0 * v, 3.0 + 30.0 * u] };
    let net = NurbsSurface {
        u_degree: 1,
        v_degree: 1,
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: [0.0, 1.0].map(|u| [0.0, 1.0].map(|v| point(u, v)).to_vec()).to_vec(),
        weights: None,
        u_periodic: false,
        v_periodic: false,
    };
    let claim = Claim { bound: None, basis: ClaimBasis::Estimated, against: Against::Definition, aim: None };
    side.carrier = SurfaceCarrier::Defined(Box::new(Defined { net, weighted: false, definition, source: None, placement: None, map: None, claim }));
    let surface = side.id.clone();
    let face = m.faces.iter().find(|f| f.surface == surface).unwrap().id.clone();
    // A coedge's own curve there ran in the plane's parameters.
    let loops: BTreeSet<&str> = m.loops.iter().filter(|l| l.face == face).map(|l| l.id.as_str()).collect();
    m.coedges.iter_mut().filter(|c| loops.contains(c.owner_loop.as_str())).for_each(|c| c.pcurve = None);
    let id = given.faces.iter().find(|f| f.1 == face).unwrap().0;
    (given, id)
}

/// A face given by its definition is read from its net: the body is the box it was, and the face is
/// named with what it was made as and why scx didn't keep that. By the giver's id where it has one,
/// else by the id in the body read; and not at all where the giver has said it itself.
#[test]
fn a_face_read_only_from_its_net_is_named_with_what_it_was() {
    let moved_from_the_other_side = |m: &Model| {
        let other =
            m.surfaces.iter().find(|s| matches!(s.carrier, SurfaceCarrier::Plane { frame } if frame.axis[0].abs() > 0.5 && frame.origin[0] < 1.5));
        let other = other.unwrap();
        let SurfaceCarrier::Plane { frame } = other.carrier else { panic!("a plane") };
        SurfaceDefinition::Offset(Offset { base: other.id.clone(), distance: 10.0 * frame.axis[0] })
    };
    // No flat net is a piece of a ball.
    let a_ball = |_: &Model| SurfaceDefinition::BallPatch(BallPatch { centre: [0.0; 3], radius: 4.0 });
    for ((given, side), kind, says) in [
        (box_with_a_side_defined_as(moved_from_the_other_side), DefinitionKind::Offset, "only its net"),
        (box_with_a_side_defined_as(a_ball), DefinitionKind::BallPatch, "isn't shown"),
    ] {
        let back = read(&given).unwrap();
        assert_eq!((back.faces.len(), back.edges.len()), (6, 12), "{kind:?}");
        assert!(back.made_faces.is_empty() && back.made_edges.is_empty(), "{kind:?}: {back:?}");
        let whole = made(BOX);
        for (was, is) in corners(&*whole).into_iter().zip(corners(&*back.body)) {
            near("a corner read", is, was);
        }
        let [NotKept { item, kind: lost, reason: NotKeptReason::Other(why) }] = back.not_kept.as_slice() else { panic!("{:?}", back.not_kept) };
        assert_eq!((*item, *lost), (Item::Face(side), kind));
        assert!(why.contains(says), "{why}");

        let mut unnamed = given.clone();
        unnamed.faces.retain(|f| f.0 != side);
        let back = read(&unnamed).unwrap();
        let [now] = back.made_faces.as_slice() else { panic!("{:?}", back.made_faces) };
        assert_eq!(back.not_kept.iter().map(|lost| (lost.item, lost.kind)).collect::<Vec<_>>(), [(Item::MadeFace(*now), kind)]);

        let mut said = given;
        said.not_kept.push(NotKept { item: Item::Face(side), kind, reason: NotKeptReason::NotCarried });
        assert_eq!(read(&said).unwrap().not_kept, [], "{kind:?}");
    }
}

/// An edge given as the net of a line is that net, and is named as the line it was.
#[test]
fn an_edge_read_only_from_its_net_is_named_with_what_it_was() {
    let mut given = made(BOX).to_neutral().unwrap().unwrap();
    let m = &mut given.model;
    let edge = m.edges[0].id.clone();
    let end = |name: &str| m.vertices.iter().find(|v| v.id == name).unwrap().point;
    let net = NurbsCurve {
        degree: 1,
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![end(&m.edges[0].start), end(&m.edges[0].end)],
        weights: None,
        periodic: false,
    };
    let (EdgeCarrier::Curve(line) | EdgeCarrier::Bounded { curve: line, .. }) = m.edges[0].carrier.clone() else { panic!("{:?}", m.edges[0]) };
    m.curves
        .push(Curve { id: "its net".into(), carrier: CurveCarrier::Form(Box::new(CurveForm { exact: line, net, weighted: false, within: None })) });
    m.edges[0].carrier = EdgeCarrier::Curve("its net".into());
    // The coedges' own curves ran in the line's parameter.
    m.coedges.iter_mut().filter(|c| c.edge == edge).for_each(|c| c.pcurve = None);
    let id = given.edges.iter().find(|e| e.1 == edge).unwrap().0;
    let back = read(&given).unwrap();
    assert_eq!((back.faces.len(), back.edges.len()), (6, 12));
    assert_eq!(back.not_kept.iter().map(|lost| (lost.item, lost.kind)).collect::<Vec<_>>(), [(Item::Edge(id), DefinitionKind::Line)]);
}

/// What scx would change or leave out of the shape is refused with its reason; an open shell is read as a sheet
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

/// The box with its far side in x, the plane x = 11, given as the net of degree 2 whose points stand
/// `rows` off that plane: three across, and three along or, as two patches with a break between them,
/// six. `knots` are the net's along; `middle` is how far across the points between the two ends stand.
/// The model states no tolerance. With it the giver's id of the side and the place of its face.
fn box_with_a_net_for_a_side(rows: &[(f64, [f64; 3])], knots: Vec<f64>, middle: f64) -> (NeutralBody, u64, usize) {
    let mut given = made(BOX).to_neutral().unwrap().unwrap();
    let m = &mut given.model;
    m.tolerance = None;
    m.faces.iter_mut().for_each(|f| f.tolerance = None);
    m.edges.iter_mut().for_each(|e| e.tolerance = None);
    let far = |s: &&mut solidcraft_kernel_api::neutral::Surface| matches!(s.carrier, SurfaceCarrier::Plane { frame } if frame.axis[0].abs() > 0.5 && frame.origin[0] > 10.5);
    let side = m.surfaces.iter_mut().find(far).unwrap();
    let SurfaceCarrier::Plane { frame } = side.carrier else { panic!("a plane") };
    // The net's normal is the plane's: y then z where that is +x, else z then y.
    let point = |u: f64, v: f64, off: f64| {
        let (y, z) = if frame.axis[0] > 0.0 { (u, v) } else { (v, u) };
        [11.0 + off, 2.0 + 20.0 * y, 3.0 + 30.0 * z]
    };
    side.carrier = SurfaceCarrier::Nurbs(NurbsSurface {
        u_degree: 2,
        v_degree: 2,
        u_knots: knots,
        v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        points: rows.iter().map(|(u, off)| [0.0, middle, 1.0].into_iter().zip(off).map(|(v, off)| point(*u, v, *off)).collect()).collect(),
        weights: None,
        u_periodic: false,
        v_periodic: false,
    });
    let surface = side.id.clone();
    let place = m.faces.iter().position(|f| f.surface == surface).unwrap();
    let face = m.faces[place].id.clone();
    // A coedge's own curve there ran in the plane's parameters.
    let loops: BTreeSet<&str> = m.loops.iter().filter(|l| l.face == face).map(|l| l.id.as_str()).collect();
    m.coedges.iter_mut().filter(|c| loops.contains(c.owner_loop.as_str())).for_each(|c| c.pcurve = None);
    let id = given.faces.iter().find(|f| f.1 == face).unwrap().0;
    (given, id, place)
}

const ONE_PATCH: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

/// The side as a net whose middle point stands `out` off the plane: the net's own middle is a quarter of
/// that off it, and its edges are the box's.
fn box_with_a_side_nearly_flat(out: f64) -> (NeutralBody, u64, usize) {
    box_with_a_net_for_a_side(&[(0.0, [0.0; 3]), (0.5, [0.0, out, 0.0]), (1.0, [0.0; 3])], ONE_PATCH.to_vec(), 0.5)
}

/// What was read a little off of `item`.
fn moved_of(back: &HandedOver, item: Item) -> Moved {
    let all: Vec<&Moved> = back.moved.iter().filter(|m| m.item == item).collect();
    let [one] = all.as_slice() else { panic!("{item}: {:?}", back.moved) };
    **one
}

/// A net within scx's resolution of a plane is read as that plane where the model states as much for the
/// face, or states nothing for it and as much for itself; it is refused just past that. The face is named
/// with how far off it is.
#[test]
fn a_face_read_as_a_simpler_surface_is_taken_within_the_stated_tolerance() {
    let out = 9e-6;
    let (mut given, side, place) = box_with_a_side_nearly_flat(out);
    given.model.faces[place].tolerance = Some(1e-5);
    let back = read(&given).unwrap();
    let moved = moved_of(&back, Item::Face(side));
    assert_eq!(moved.what, MovedWhat::Surface);
    // The net bends by a quarter of `out`, so no plane is nearer all of it than half that.
    assert!((out / 8.0..=out).contains(&moved.distance), "{moved}");
    assert!(back.not_kept.is_empty(), "{:?}", back.not_kept);

    let (on, past) = (moved.distance, moved.distance * (1.0 - 1e-9));
    for (of_the_face, of_the_model, taken) in
        [(Some(on), None, true), (Some(past), Some(1e-3), false), (None, Some(on), true), (None, Some(past), false)]
    {
        given.model.faces[place].tolerance = of_the_face;
        given.model.tolerance = of_the_model;
        match read(&given) {
            Ok(back) => assert!(taken && moved_of(&back, Item::Face(side)) == moved, "{of_the_face:?} {of_the_model:?}: {:?}", back.moved),
            Err(e) => assert!(!taken && e.to_string().contains("Recognized"), "{of_the_face:?} {of_the_model:?}: {e}"),
        }
    }

    // One the giver has no name for is named by its id in the body read.
    given.model.tolerance = Some(on);
    given.faces.retain(|f| f.0 != side);
    let back = read(&given).unwrap();
    let [now] = back.made_faces.as_slice() else { panic!("{:?}", back.made_faces) };
    assert_eq!(moved_of(&back, Item::MadeFace(*now)).distance, on);
}

/// The design's own tolerance, 1e-6 mm, is always allowed: of a model that states a finer one, and of one
/// that states none.
#[test]
fn a_finer_stated_tolerance_than_the_designs_own_refuses_nothing_within_that() {
    let out = 9e-7;
    for (out, stated, taken) in [(out, Some(1e-7), true), (out, None, true), (10.0 * out, Some(1e-7), false), (10.0 * out, None, false)] {
        let (mut given, side, _) = box_with_a_side_nearly_flat(out);
        given.model.tolerance = stated;
        match read(&given) {
            Ok(back) => {
                let moved = moved_of(&back, Item::Face(side));
                assert!(taken && (out / 8.0..=out).contains(&moved.distance), "{out} {stated:?}: {moved}");
                assert!(moved.distance > 1e-7, "{moved} is between the two");
            }
            Err(e) => assert!(!taken && e.to_string().contains("Recognized"), "{out} {stated:?}: {e}"),
        }
    }
}

/// A net in two patches whose middles stand `gap` apart where they meet, on a side that bulges by more
/// than any plane or ball is near.
fn box_with_a_broken_side(gap: f64) -> (NeutralBody, u64, usize) {
    let knots = vec![0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0];
    let row = |u: f64, off: f64| (u, [0.0, off, 0.0]);
    box_with_a_net_for_a_side(&[row(0.0, 0.0), row(0.25, 1.0), row(0.5, 1.0), row(0.5, 1.0 + gap), row(0.75, 1.0), row(1.0, 0.0)], knots, 0.5)
}

/// A net joined within the stated tolerance is still a net, and is named as one; never with more than a
/// thousandth of a millimetre between, whatever the model states.
#[test]
fn a_net_that_was_joined_is_named_as_a_net_and_never_taken_past_the_most() {
    let gap = 8e-6;
    let (mut given, side, place) = box_with_a_broken_side(gap);
    given.model.faces[place].tolerance = Some(1e-5);
    let moved = moved_of(&read(&given).unwrap(), Item::Face(side));
    assert_eq!(moved.what, MovedWhat::Net);
    // The patches' middles are a quarter of `gap` apart on the net itself (half across), so one moves by an eighth at least.
    assert!((gap / 8.0..=gap).contains(&moved.distance), "{moved}");

    let (mut given, _, place) = box_with_a_broken_side(9e-3);
    given.model.faces[place].tolerance = Some(1e-2);
    let why = read(&given).unwrap_err().to_string();
    assert!(why.contains("Recognized"), "{why}");
}

/// An edge that lies a little off its face's net has its trim line fitted: taken within what the model
/// states for the edge, refused just past it. The edge itself is where it was.
#[test]
fn a_fitted_trim_line_is_taken_within_the_edges_stated_tolerance() {
    // The net's first row bows by half of this off the box's straight edge.
    let off = 6e-6;
    let (mut given, _, place) =
        box_with_a_net_for_a_side(&[(0.0, [0.0, off, 0.0]), (0.5, [0.0, 2.0, 0.0]), (1.0, [0.0; 3])], ONE_PATCH.to_vec(), 0.3);
    given.model.faces[place].tolerance = Some(1e-5);
    given.model.edges.iter_mut().for_each(|e| e.tolerance = Some(1e-5));
    let back = read(&given).unwrap();
    let most = back.moved.iter().filter(|m| m.what == MovedWhat::TrimFitted).max_by(|a, b| a.distance.total_cmp(&b.distance));
    let moved = *most.unwrap_or_else(|| panic!("{:?}", back.moved));
    // The net leans by a fifth there at most, which shortens the way to it by less than a tenth.
    assert!((0.9 * off / 2.0..=1e-5).contains(&moved.distance), "{moved}");
    let Item::Edge(id) = moved.item else { panic!("{moved}") };
    for (was, is) in corners(&*made(BOX)).into_iter().zip(corners(&*back.body)) {
        near("a corner read", is, was);
    }

    let name = given.edges.iter().find(|e| e.0 == id).unwrap().1.clone();
    for (stated, taken) in [(moved.distance, true), (moved.distance * (1.0 - 1e-9), false)] {
        given.model.edges.iter_mut().find(|e| e.id == name).unwrap().tolerance = Some(stated);
        match read(&given) {
            Ok(back) => assert!(taken && back.moved.contains(&moved), "{stated}: {:?}", back.moved),
            Err(e) => assert!(!taken && e.to_string().contains("Fitted"), "{stated}: {e}"),
        }
    }
}

/// An edge that lies beside its face's plane has its trim line laid there by projection: taken within
/// what the model states for the edge, refused just past it. The edge itself is where it was.
#[test]
fn a_projected_trim_line_is_taken_within_the_edges_stated_tolerance() {
    // The plane of the far side in x is moved out by this, and its four edges are not.
    let off = 8e-6;
    let mut given = made(BOX).to_neutral().unwrap().unwrap();
    let m = &mut given.model;
    m.tolerance = None;
    m.faces.iter_mut().for_each(|f| f.tolerance = None);
    m.edges.iter_mut().for_each(|e| e.tolerance = Some(1e-5));
    // A coedge's own curve would be taken for the edge's.
    m.coedges.iter_mut().for_each(|c| c.pcurve = None);
    let mut moved_out = 0;
    for side in &mut m.surfaces {
        if let SurfaceCarrier::Plane { frame } = &mut side.carrier
            && frame.axis[0].abs() > 0.5
            && frame.origin[0] > 10.5
        {
            frame.origin[0] += off;
            moved_out += 1;
        }
    }
    assert_eq!(moved_out, 1);
    let back = read(&given).unwrap();
    assert_eq!(back.moved.len(), 4, "{:?}", back.moved);
    for moved in &back.moved {
        assert_eq!(moved.what, MovedWhat::TrimProjected);
        // Every point of the edge is `off` from the plane; scx's bound is a little above that.
        assert!((off * (1.0 - 1e-9)..=1e-5).contains(&moved.distance), "{moved}");
    }
    for (was, is) in corners(&*made(BOX)).into_iter().zip(corners(&*back.body)) {
        near("a corner read", is, was);
    }

    let moved = back.moved[0];
    let Item::Edge(id) = moved.item else { panic!("{moved}") };
    let name = given.edges.iter().find(|e| e.0 == id).unwrap().1.clone();
    for (stated, taken) in [(moved.distance, true), (moved.distance * (1.0 - 1e-9), false)] {
        given.model.edges.iter_mut().find(|e| e.id == name).unwrap().tolerance = Some(stated);
        match read(&given) {
            Ok(back) => assert!(taken && back.moved.contains(&moved), "{stated}: {:?}", back.moved),
            Err(e) => assert!(!taken && e.to_string().contains("Projected"), "{stated}: {e}"),
        }
    }
}

/// Every note is looked at: a face turned over refuses the body though the note before it is one that is
/// taken.
#[test]
fn a_second_note_of_another_kind_still_refuses() {
    let (mut given, _, place) = box_with_a_side_nearly_flat(8e-6);
    given.model.tolerance = Some(1e-5);
    assert!(read(&given).is_ok());
    let turned = &mut given.model.faces[(place + 1) % 6];
    turned.sense = if turned.sense == Sense::Forward { Sense::Reversed } else { Sense::Forward };
    let why = read(&given).unwrap_err().to_string();
    assert!(why.contains("TurnedFace"), "{why}");
}

/// What a note must say to be taken, and what the limit is in a model of another unit.
#[test]
fn an_unproved_fit_and_an_unknown_edge_are_refused_and_the_limit_is_in_millimetres() {
    let mut model = model(&*made(BOX));
    model.tolerance = Some(1e-4);
    let (edge, face) = (key::key(Kind::Edge, 0), key::key(Kind::Face, 0));
    let moves = |notes: &[scx_step::Note]| crate::read::moves(notes, &model, &HashSet::new()).map(|m| m.len()).map_err(|e| e.to_string());
    let fitted = |edge, proved| scx_step::Note::Fitted { face, edge, bound: 1e-9, proved };
    assert_eq!(moves(&[fitted(edge, true)]), Ok(1));
    assert!(moves(&[fitted(edge, true), fitted(edge, false)]).unwrap_err().contains("proved: false"));
    for unknown in [0, key::key(Kind::Edge, model.edges.len())] {
        assert!(moves(&[fitted(unknown, true)]).is_err(), "{unknown}");
        assert!(moves(&[scx_step::Note::Projected { face, edge: unknown, bound: 1e-9 }]).is_err(), "{unknown}");
    }

    model.units = LengthUnit::Inch;
    for (stated, limit) in [(Some(1e-5), 2.54e-4), (None, 1e-3), (Some(1e-9), 1e-6)] {
        let got = crate::read::allowed(stated, &model);
        assert!((got - limit).abs() <= 1e-12 * limit, "{stated:?}: {got}");
    }
    model.tolerance = None;
    assert_eq!(crate::read::allowed(None, &model), 1e-6);
}
