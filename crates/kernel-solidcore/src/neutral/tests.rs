//! Bodies written into the neutral model and read back: valid, of the volume and area their
//! dimensions give, each face and edge against its original one to one, each on the kind of surface
//! or curve it was on, and what the model does not hold named.

use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, PI};
use std::mem::discriminant;

use cad_geom::det::DetMath;
use solidcore_record::brep::{Curve, Edge, Frame, Shell, Surface, Vertex};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::{DefinitionKind, HandedOver, Item, NeutralBody, NotKept, NotKeptReason, neutral as model};
use solidcraft_kernel_services::brep::form;

use super::{from_neutral, to_neutral};
use crate::{Body, BoolOp, boolean, box_solid, cylinder, measure_mass};

/// The product's linear tolerance, mm.
const LINEAR: f64 = 1e-6;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// A volume or area whose boundary is off by the linear tolerance is off by no more than that
/// times the measure of the boundary: `reach`.
fn close(what: &str, got: f64, want: f64, reach: f64) {
    assert!((got - want).abs() <= LINEAR * reach, "{what}: {got} against {want}, {} apart", (got - want).abs());
}

/// `body` through the model and back.
fn crossed(what: &str, body: &Body) -> (NeutralBody, HandedOver<Body>) {
    let given = to_neutral(body).unwrap_or_else(|e| panic!("{what}: written: {e}"));
    owners(what, &given.model);
    let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: read: {e}"));
    (given, back)
}

/// `body` without its wire edges and free vertices, which the kernel cannot measure a body with.
/// They have no area and enclose nothing; [`wires_crossed`] checks them on their own.
fn faces_alone(body: &Body) -> Body {
    let mut b = body.record().clone();
    let loose = |s: &Shell| !matches!(s, Shell::Faces { wires, .. } if wires.is_empty());
    if !b.shells.iter().any(loose) {
        return body.clone();
    }
    for region in &mut b.regions {
        region.shells.retain(|&s| matches!(b.shells[s as usize], Shell::Faces { .. }));
    }
    for shell in &mut b.shells {
        if let Shell::Faces { wires, .. } = shell {
            wires.clear();
        }
    }
    let part = b.canonical().unwrap();
    assert_eq!(part.faces, (0..b.faces.len() as u32).collect::<Vec<_>>(), "the faces keep their places");
    Body::from_record(part.brep).unwrap()
}

/// `body` through the model and back, with everything the module docs promise checked. `volume`
/// and `area` are the ones its dimensions give, where there is a closed form.
fn round_trip(what: &str, body: &Body, volume: Option<f64>, area: Option<f64>) -> (NeutralBody, HandedOver<Body>) {
    let (given, back) = crossed(what, body);
    assert_eq!(body.is_surface(), back.body.is_surface(), "{what}: solid or sheet");
    let (original, read) = (faces_alone(body), faces_alone(&back.body));
    if !body.is_surface() {
        assert!(read.validity().is_empty(), "{what}: {:?}", read.validity());
    }
    let (was, is) = (body.record(), back.body.record());
    for (kind, pairs, n, m) in [("faces", &back.faces, was.faces.len(), is.faces.len()), ("edges", &back.edges, was.edges.len(), is.edges.len())] {
        let (mut from, mut to): (Vec<u64>, Vec<u64>) = pairs.iter().copied().unzip();
        from.sort_unstable();
        to.sort_unstable();
        assert_eq!(from, (0..n as u64).collect::<Vec<_>>(), "{what}: each original of the {kind} once");
        assert_eq!(to, (0..m as u64).collect::<Vec<_>>(), "{what}: each of the {kind} read once");
    }
    assert!(back.made_faces.is_empty() && back.made_edges.is_empty(), "{what}: made {:?} {:?}", back.made_faces, back.made_edges);
    let lost: Vec<Item> = definitions(&given).map(|n| n.item).collect();
    for &(from, to) in &back.faces {
        let (a, b) = (&was.faces[from as usize], &is.faces[to as usize]);
        if lost.contains(&Item::Face(from)) {
            assert!(matches!(b.surface, Surface::Spline { .. } | Surface::RationalSpline { .. }), "{what}: face {from}'s net");
        } else {
            assert_eq!(discriminant(&a.surface), discriminant(&b.surface), "{what}: face {from}: {:?} back as {:?}", a.surface, b.surface);
        }
        // The same piece of it: its area.
        let (x, y) = (original.face_area(from as usize).unwrap().unwrap(), read.face_area(to as usize).unwrap().unwrap());
        close(&format!("{what}: face {from}'s area"), y, x, 1.0 + x);
    }
    for &(from, to) in &back.edges {
        let (a, b) = (&was.edges[from as usize], &is.edges[to as usize]);
        // An edge named for its form's parameters alone is still the curve it was.
        let form = |n: &NotKept| n.item == Item::Edge(from) && n.reason == NotKeptReason::FormParameters;
        assert_eq!(given.not_kept.iter().any(form), a.nurbs.is_some() && !lost.contains(&Item::Edge(from)), "{what}: edge {from}'s form");
        if !lost.contains(&Item::Edge(from)) {
            assert_eq!(discriminant(&a.curve), discriminant(&b.curve), "{what}: edge {from}: {:?} back as {:?}", a.curve, b.curve);
        }
        assert!(b.tolerance >= a.tolerance, "{what}: edge {from} held to {} came back held to {}", a.tolerance, b.tolerance);
    }
    let (a, b) = (measure_mass(&original).unwrap(), measure_mass(&read).unwrap());
    let reach = 1.0 + a.area;
    close(&format!("{what}: area as it was"), b.area, a.area, reach);
    if let Some(want) = area {
        close(&format!("{what}: area"), b.area, want, reach);
    }
    if !body.is_surface() {
        close(&format!("{what}: volume as it was"), b.volume, a.volume, reach);
    }
    if let Some(want) = volume {
        close(&format!("{what}: volume"), b.volume, want, reach);
    }
    (given, back)
}

/// Every reference of `m` names one thing, whose owner is the one that lists it.
fn owners(what: &str, m: &model::Model) {
    let shells: HashMap<_, _> = m.shells.iter().map(|x| (&x.id, x)).collect();
    let faces: HashMap<_, _> = m.faces.iter().map(|x| (&x.id, x)).collect();
    let loops: HashMap<_, _> = m.loops.iter().map(|x| (&x.id, x)).collect();
    let coedges: HashMap<_, _> = m.coedges.iter().map(|x| (&x.id, x)).collect();
    assert_eq!((shells.len(), faces.len()), (m.shells.len(), m.faces.len()), "{what}: ids once");
    let mut seen = 0;
    for r in &m.regions {
        assert!(m.bodies.iter().any(|b| b.id == r.body && b.regions.contains(&r.id)), "{what}: region {}", r.id);
        for s in &r.shells {
            assert_eq!(shells[s].region, r.id, "{what}: shell {s}");
            for f in &shells[s].faces {
                seen += 1;
                assert_eq!(&faces[f].shell, s, "{what}: face {f}");
                for l in super::read::loops_of(faces[f]).0 {
                    assert_eq!(&loops[l].face, f, "{what}: loop {l}");
                    if let model::Boundary::Ring(ring) = &loops[l].boundary {
                        // Each coedge starts where the one before ends.
                        let ends: Vec<_> = ring
                            .iter()
                            .map(|c| {
                                assert_eq!(&coedges[c].owner_loop, l, "{what}: coedge {c}");
                                let e = m.edges.iter().find(|e| e.id == coedges[c].edge).unwrap();
                                if coedges[c].sense == model::Sense::Forward { (&e.start, &e.end) } else { (&e.end, &e.start) }
                            })
                            .collect();
                        for k in 0..ends.len() {
                            assert_eq!(ends[k].1, ends[(k + 1) % ends.len()].0, "{what}: loop {l} at {k}");
                        }
                    }
                }
            }
        }
    }
    assert_eq!(seen, m.faces.len(), "{what}: every face listed");
}

/// What did not cross as what it is: all but the edges named for their form's parameters.
fn definitions(given: &NeutralBody) -> impl Iterator<Item = &NotKept> {
    given.not_kept.iter().filter(|n| n.reason != NotKeptReason::FormParameters)
}

fn cube(half: f64) -> Body {
    box_solid(v(-half, -half, -half), v(half, half, half)).unwrap()
}

fn block() -> Body {
    box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 4.0)).unwrap()
}

fn cone() -> Body {
    let tri = Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(0.0, 3.0)]), holes: Vec::new() };
    crate::revolve(&Plane::XY, &[tri], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap()
}

/// A rectangle 6 wide and 4 high from `x`, with a parabola on top: its area is 24 + 12, evenly
/// about the middle of its width.
fn arched(x: f64) -> Region2 {
    let p = |u: f64, w: f64| Vec2::new(x + u, w);
    let outer = Loop2 {
        segs: vec![
            Seg2::Line { a: p(0.0, 0.0), b: p(6.0, 0.0) },
            Seg2::Line { a: p(6.0, 0.0), b: p(6.0, 4.0) },
            Seg2::Cubic { p0: p(6.0, 4.0), p1: p(4.0, 8.0), p2: p(2.0, 8.0), p3: p(0.0, 4.0) },
            Seg2::Line { a: p(0.0, 4.0), b: p(0.0, 0.0) },
        ],
    };
    Region2 { outer, holes: Vec::new() }
}

/// `arched` turned about an axis 3 beside it: 36 of area carried round at radius 6 (Pappus).
fn turned() -> (Body, f64) {
    let body = crate::revolve(&Plane::XY, &[arched(3.0)], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap();
    (body, 2.0 * PI * 6.0 * 36.0)
}

/// The arch of [`turned`] and its volume, its wall held as a revolution. The kernel's own turning
/// makes a net, so the wall is stated as a revolution of the curve its seam runs on, as another
/// kernel would state it, and read.
fn turned_by_definition() -> (Body, f64) {
    let (body, volume) = turned();
    let mut given = to_neutral(&body).unwrap();
    let wall = given.model.surfaces.iter().position(|s| matches!(s.carrier, model::SurfaceCarrier::Nurbs(_))).expect("the arch's wall");
    let seam = body.record().edges.iter().position(|e| matches!(e.curve, Curve::Spline { .. })).expect("the wall's seam");
    let start = body.record().vertices[body.record().edges[seam].vertices[0] as usize].point;
    given.model.surfaces[wall].carrier = model::SurfaceCarrier::Revolution { profile: format!("k{seam}"), origin: [0.0; 3], axis: [0.0, 1.0, 0.0] };
    let id = given.model.surfaces[wall].id.clone();
    for f in given.model.faces.iter_mut().filter(|f| f.surface == id) {
        // ∂angle × ∂profile is up, out of the body, for a profile that runs inward from radius 9.
        f.sense = if (start[0] * start[0] + start[2] * start[2]).sqrt() > 6.0 { model::Sense::Forward } else { model::Sense::Reversed };
    }
    given.model.coedges.iter_mut().for_each(|c| c.pcurve = None);
    let read = from_neutral(&given).unwrap().body;
    assert!(read.record().faces.iter().any(|f| matches!(f.surface, Surface::PlacedRevolution { .. })), "the record holds the revolution");
    (read, volume)
}

/// A turn of 0.7 about (1, 2, 2)/3 and a move, by columns.
fn motion() -> [[f64; 4]; 4] {
    let (k, (s, c)) = ([1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0], (0.7_f64.det_sin(), 0.7_f64.det_cos()));
    let skew = [[0.0, -k[2], k[1]], [k[2], 0.0, -k[0]], [-k[1], k[0], 0.0]];
    let r = |i: usize, j: usize| (if i == j { c } else { 0.0 }) + s * skew[i][j] + (1.0 - c) * k[i] * k[j];
    let column = |j: usize| [r(0, j), r(1, j), r(2, j), 0.0];
    [column(0), column(1), column(2), [5.0, -3.0, 2.0, 1.0]]
}

#[test]
fn primitives_come_back_as_they_were() {
    let whole = |what: &str, body: &Body, volume: f64, area: f64| {
        let (given, _) = round_trip(what, body, Some(volume), Some(area));
        assert_eq!(definitions(&given).count(), 0, "{what}: {:?}", given.not_kept);
    };
    whole("a box", &box_solid(v(0.0, 0.0, 0.0), v(4.0, 3.0, 2.0)).unwrap(), 24.0, 52.0);
    whole("a cylinder", &cylinder(v(1.0, 2.0, 3.0), v(0.0, 0.0, 1.0), 2.0, 5.0).unwrap(), 20.0 * PI, 28.0 * PI);
    whole("a tilted cylinder", &cylinder(v(0.0, 0.0, 0.0), v(1.0, 1.0, 0.5), 1.5, 4.0).unwrap(), 9.0 * PI, 16.5 * PI);
    whole("a cone", &cone(), 4.0 * PI, PI * 2.0 * 13.0_f64.sqrt() + 4.0 * PI);
    whole("a sphere", &crate::sphere(v(1.0, -1.0, 2.0), 3.0).unwrap(), 36.0 * PI, 36.0 * PI);
    whole("a torus", &crate::torus(v(0.0, 0.0, 0.0), 5.0, 1.0).unwrap(), 10.0 * PI * PI, 20.0 * PI * PI);
}

#[test]
fn a_hole_and_a_dent_come_back_on_their_surfaces() {
    let hole = cylinder(v(5.0, 5.0, -1.0), v(0.0, 0.0, 1.0), 2.0, 6.0).unwrap();
    let drilled = boolean(&block(), &hole, BoolOp::Cut).unwrap().unwrap();
    // Two discs of area off the block's faces, the wall on.
    round_trip("a block with a hole", &drilled, Some(400.0 - 16.0 * PI), Some(360.0 - 8.0 * PI + 16.0 * PI));
    let ball = crate::sphere(v(10.0, 10.0, 4.0), 3.0).unwrap();
    let dented = boolean(&block(), &ball, BoolOp::Cut).unwrap().unwrap();
    // An eighth of the ball: three quarter discs off the faces, an eighth of its skin on.
    round_trip("a block with a dent", &dented, Some(400.0 - 4.5 * PI), Some(360.0 - 0.75 * 9.0 * PI + 4.5 * PI));
}

#[test]
fn voids_and_several_solids_cross() {
    let hollow = boolean(&cube(5.0), &cube(2.0), BoolOp::Cut).unwrap().unwrap();
    let (given, back) = round_trip("a box with a void", &hollow, Some(1000.0 - 64.0), Some(600.0 + 96.0));
    assert_eq!((given.model.bodies.len(), given.model.regions[0].shells.len()), (1, 2), "one solid of an outer shell and a void");
    assert_eq!(back.body.shell_count(), 2);
    let far = box_solid(v(20.0, 0.0, 0.0), v(21.0, 2.0, 3.0)).unwrap();
    let rod = cylinder(v(30.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1.0, 2.0).unwrap();
    let three = crate::ops::join_apart(&[hollow, far, rod]).unwrap().unwrap();
    let (given, back) = round_trip("three solids", &three, Some(936.0 + 6.0 + 2.0 * PI), Some(696.0 + 22.0 + 6.0 * PI));
    assert_eq!(given.model.bodies.len(), 3);
    assert_eq!(back.body.lumps().unwrap().len(), 3);
}

#[test]
fn an_island_in_a_void_stays_material() {
    let hollow = boolean(&cube(5.0), &cube(4.0), BoolOp::Cut).unwrap().unwrap();
    let nested = boolean(&cube(2.0), &hollow, BoolOp::Union).unwrap().unwrap();
    let (_, back) = round_trip("a box in a box's void", &nested, Some(1000.0 - 512.0 + 64.0), Some(600.0 + 384.0 + 96.0));
    let mesh = back.body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
    for (x, material) in [(0.0, true), (3.0, false), (4.5, true), (6.0, false)] {
        assert_eq!(mesh.contains(v(x, 0.1, 0.2)), material, "material at {x}");
    }
}

#[test]
fn a_sheet_stays_a_sheet() {
    let (given, _) = round_trip("a flat sheet", &flat_sheet(), None, Some(100.0));
    assert!(given.model.bodies.iter().all(|b| b.kind == model::BodyKind::Sheet));
}

/// The places and tolerances of [`with_wires`]: the wire on the faces rises 3 from a corner of
/// them; a quarter circle of radius 2 about (20, 0, 0), held to `HELD`, runs on into a line 7
/// long; a point stands alone, held to `POINT_HELD`.
const HELD: f64 = 1e-3;
const POINT_HELD: f64 = 2e-4;
const ALONE: [f64; 3] = [30.0, 1.0, 2.0];

/// `body` with a wire edge on its first face shell, a wire shell of two edges and a free vertex,
/// both in region `region`.
fn with_wires(body: &Body, region: usize) -> Body {
    let mut b = body.record().clone();
    let line = |a: [f64; 3], c: [f64; 3], vertices, tolerance| Edge {
        curve: Curve::Line { start: a, end: c },
        nurbs: None,
        interval: [0.0, 1.0],
        vertices,
        tolerance,
        uses: Vec::new(),
    };
    let (t, corner) = (b.tolerance, b.vertices[0].point);
    let up = [corner[0], corner[1], corner[2] + 3.0];
    let n = b.vertices.len() as u32;
    let places = [(up, t), ([22.0, 0.0, 0.0], HELD), ([20.0, 2.0, 0.0], HELD), ([20.0, 2.0, 7.0], t), (ALONE, POINT_HELD)];
    b.vertices.extend(places.map(|(point, tolerance)| Vertex { point, tolerance }));
    let frame = Frame { origin: [20.0, 0.0, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let (curve, _, form) = form::edge(&Curve::Circle { frame, radius: 2.0 }, [0.0, FRAC_PI_2], std::iter::empty(), t).unwrap();
    let (nurbs, interval) = form.expect("a circle's form");
    let e = b.edges.len() as u32;
    b.edges.push(line(corner, up, [0, n], t));
    b.edges.push(Edge { curve, nurbs: Some(nurbs.into()), interval, vertices: [n + 1, n + 2], tolerance: HELD, uses: Vec::new() });
    b.edges.push(line([20.0, 2.0, 0.0], [20.0, 2.0, 7.0], [n + 2, n + 3], t));
    let Some(Shell::Faces { wires, .. }) = b.shells.first_mut() else { panic!("a shell of faces") };
    wires.push(e);
    let s = b.shells.len() as u32;
    b.shells.push(Shell::Wire { edges: vec![e + 1, e + 2] });
    b.shells.push(Shell::Vertex { vertex: n + 4 });
    b.regions[region].shells.extend([s, s + 1]);
    Body::from_record(b.canonical().unwrap().brep).unwrap()
}

/// `back` holds what [`with_wires`] added to `body`, against its originals.
fn wires_crossed(what: &str, body: &Body, back: &HandedOver<Body>) {
    let (was, is) = (body.record(), back.body.record());
    let [on_faces, arc, line]: [usize; 3] =
        (0..was.edges.len()).filter(|&e| was.edges[e].uses.is_empty()).collect::<Vec<_>>().try_into().expect("three wire edges");
    let to = |e: usize| back.edges.iter().find(|(from, _)| *from == e as u64).expect("the wire edge's own").1 as u32;
    let (on_faces, arc, line) = (to(on_faces), to(arc), to(line));
    let at = |v: u32| is.vertices[v as usize].point;
    let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= LINEAR);

    let embedded: Vec<u32> = is.shells.iter().flat_map(|s| if let Shell::Faces { wires, .. } = s { wires.clone() } else { Vec::new() }).collect();
    assert_eq!(embedded, [on_faces], "{what}: the wire on the faces");
    let [foot, top] = is.edges[on_faces as usize].vertices;
    assert!(is.edges.iter().any(|e| !e.uses.is_empty() && e.vertices.contains(&foot)), "{what}: it ends at a vertex of the faces");
    assert!(near(at(top), [at(foot)[0], at(foot)[1], at(foot)[2] + 3.0]), "{what}: 3 up from it");

    let alone: Vec<&Vec<u32>> = is.shells.iter().filter_map(|s| if let Shell::Wire { edges } = s { Some(edges) } else { None }).collect();
    assert_eq!(alone, [&vec![arc, line]], "{what}: one wire shell");
    let [from, joint] = is.edges[arc as usize].vertices;
    assert!(near(at(from), [22.0, 0.0, 0.0]) && near(at(joint), [20.0, 2.0, 0.0]), "{what}: the arc's ends");
    assert!(matches!(&is.edges[arc as usize].curve, Curve::Circle { radius, .. } if (radius - 2.0).abs() <= LINEAR), "{what}: a circle");
    assert_eq!(is.edges[line as usize].vertices[0], joint, "{what}: the line starts where the arc ends");
    assert!(near(at(is.edges[line as usize].vertices[1]), [20.0, 2.0, 7.0]), "{what}: the line's end");
    assert_eq!(is.edges[arc as usize].tolerance, HELD, "{what}: the arc's tolerance");
    assert!([from, joint].iter().all(|&v| is.vertices[v as usize].tolerance >= HELD), "{what}: its ends'");

    let free: Vec<u32> = is.shells.iter().filter_map(|s| if let Shell::Vertex { vertex } = s { Some(*vertex) } else { None }).collect();
    assert_eq!(free.len(), 1, "{what}: one free vertex");
    assert!(near(at(free[0]), ALONE), "{what}: where it stands");
    assert_eq!(is.vertices[free[0] as usize].tolerance, POINT_HELD, "{what}: its tolerance");
}

fn flat_sheet() -> Body {
    // The block's top moved up by 1: a square of 10.
    let b = block();
    let top = (0..b.face_count()).find(|&f| b.face_centroid(f).unwrap().is_some_and(|(_, c)| c.z > 3.9)).expect("a top face");
    crate::offset_surface(&b, &[top], 1.0, 1e-3).unwrap()
}

#[test]
fn wires_and_a_free_vertex_beside_a_sheet_cross() {
    let body = with_wires(&flat_sheet(), 0);
    let (given, back) = round_trip("a sheet with wires", &body, None, Some(100.0));
    let kinds: Vec<_> = given.model.bodies.iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [model::BodyKind::Sheet, model::BodyKind::Wire, model::BodyKind::General]);
    wires_crossed("a sheet with wires", &body, &back);
}

#[test]
fn wires_and_a_free_vertex_in_a_solid_stay_in_its_region() {
    let body = with_wires(&block(), 1);
    let (given, back) = round_trip("a solid with wires", &body, Some(400.0), Some(360.0));
    assert_eq!(given.model.bodies.len(), 1);
    wires_crossed("a solid with wires", &body, &back);
    // Its outer shell, the wire's and the point's.
    assert_eq!(back.body.record().regions[1].shells.len(), 3);
}

#[test]
fn a_sheet_beside_a_solid_is_not_left_out() {
    let parts = [block(), flat_sheet()].map(|b| {
        let brep = b.record().clone();
        let (faces, edges) = (vec![None; brep.faces.len()], vec![None; brep.edges.len()]);
        super::read::Read { brep, faces, edges }
    });
    let both = Body::from_record(super::read::side_by_side(parts.into()).unwrap().brep).unwrap();
    assert_eq!(both.face_count(), 7);
    let (given, _) = round_trip("a block under a sheet", &both, None, Some(360.0 + 100.0));
    let kinds: Vec<_> = given.model.bodies.iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [model::BodyKind::Solid, model::BodyKind::Sheet]);
}

#[test]
fn wires_that_cannot_be_read_are_refused_by_name() {
    let given = to_neutral(&with_wires(&flat_sheet(), 0)).unwrap();
    let refusal = |what: &str, spoil: &dyn Fn(&mut model::Model), says: &str| {
        let mut bad = given.clone();
        spoil(&mut bad.model);
        let e = from_neutral(&bad).map(|_| ()).expect_err(what).to_string();
        assert!(e.contains(says), "{what}: {e}");
    };
    let faceless = |m: &mut model::Model, kind| {
        m.bodies.retain(|b| b.kind == kind);
        m.faces.clear();
    };
    refusal("edges alone", &|m| faceless(m, model::BodyKind::Wire), "a body of edges or points alone");
    refusal("a point alone", &|m| faceless(m, model::BodyKind::General), "a body of edges or points alone");
    // The wire shell is the second written, the free vertex's the third.
    let twice = |m: &mut model::Model| {
        let e = m.shells[1].wire_edges[0].clone();
        m.shells[1].wire_edges.push(e);
    };
    refusal("a wire listed twice", &twice, "listed twice");
    let arc_of = |m: &model::Model| {
        let id = &m.shells[1].wire_edges[0];
        m.edges.iter().position(|e| e.id == *id).unwrap()
    };
    let no_interval = |m: &mut model::Model| {
        let e = arc_of(m);
        let model::EdgeCarrier::Bounded { curve, .. } = m.edges[e].carrier.clone() else { panic!("a bounded edge") };
        m.edges[e].carrier = model::EdgeCarrier::Curve(curve);
    };
    refusal("an arc without its parameters", &no_interval, "without its parameters");
    let no_curve = |m: &mut model::Model| {
        let e = arc_of(m);
        m.edges[e].carrier = model::EdgeCarrier::Free;
    };
    refusal("an edge without a curve", &no_curve, "without a curve");
    let far = |m: &mut model::Model| {
        let v = m.edges[arc_of(m)].start.clone();
        m.vertices.iter_mut().find(|x| x.id == v).unwrap().point[0] += 5.0;
    };
    refusal("a vertex far off its edge", &far, "off its end");
    refusal("an empty shell", &|m| m.shells[2].free_vertices.clear(), "has nothing in it");
}

#[test]
fn nurbs_walls_and_their_pcurves_cross() {
    let body = crate::extrude(&Plane::XY, &[arched(0.0)], 0.0, 5.0).unwrap().pop().unwrap();
    let (given, back) = round_trip("an arched wall", &body, Some(36.0 * 5.0), None);
    let wall = given.model.surfaces.iter().find(|s| matches!(s.carrier, model::SurfaceCarrier::Nurbs(_))).expect("a NURBS wall");
    let face = given.model.faces.iter().find(|f| f.surface == wall.id).unwrap();
    let on_wall: Vec<_> = given.model.loops.iter().filter(|l| l.face == face.id).map(|l| &l.id).collect();
    let coedges: Vec<_> = given.model.coedges.iter().filter(|c| on_wall.contains(&&c.owner_loop)).collect();
    assert!(coedges.len() == 4 && coedges.iter().all(|c| matches!(c.pcurve, Some(model::Pcurve::Nurbs(_)))), "{coedges:?}");
    // The net comes back point for point.
    let i = given.faces.iter().find(|(_, id)| *id == face.id).unwrap().0;
    let to = back.faces.iter().find(|(from, _)| *from == i).unwrap().1;
    assert_eq!(body.record().faces[i as usize].surface, back.body.record().faces[to as usize].surface);
}

#[test]
fn revolutions_cross_by_their_profile_where_they_are_placed() {
    let (read, volume) = turned_by_definition();
    let placed = crate::transform_matrix(&read, motion()).unwrap();
    for (what, body) in [("a turned arch", &read), ("a turned arch, moved", &placed)] {
        let (given, _) = round_trip(what, body, Some(volume), None);
        assert_eq!(definitions(&given).count(), 0, "{what}: {:?}", given.not_kept);
        assert!(given.model.surfaces.iter().any(|s| matches!(s.carrier, model::SurfaceCarrier::Revolution { .. })), "{what}: a revolution");
    }
}

#[test]
fn conics_and_splines_where_walls_meet_cross() {
    // A plane across a cylinder at 45 degrees meets it in an ellipse of radii 2 and 2 sqrt 2.
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 2.0, 10.0).unwrap();
    let wedge = Region2 { outer: Loop2::polygon(&[Vec2::new(-5.0, 0.0), Vec2::new(5.0, 10.0), Vec2::new(-5.0, 10.0)]), holes: Vec::new() };
    let side = Plane { origin: v(0.0, -5.0, 0.0), x: v(1.0, 0.0, 0.0), y: v(0.0, 0.0, 1.0) };
    let wedge = crate::extrude(&side, &[wedge], -10.0, 10.0).unwrap().pop().unwrap();
    let cut = boolean(&rod, &wedge, BoolOp::Cut).unwrap().unwrap();
    // The cut's mean height is the plane's on the axis, 5.
    let (given, _) = round_trip("a rod cut aslant", &cut, Some(4.0 * PI * 5.0), Some(4.0 * PI + 4.0 * PI * 5.0 + 4.0 * 2.0_f64.sqrt() * PI));
    let ellipse = given.model.curves.iter().find_map(|c| match c.carrier {
        model::CurveCarrier::Ellipse { major, minor, .. } => Some((major, minor)),
        _ => None,
    });
    let (major, minor) = ellipse.expect("an ellipse");
    close("the ellipse's major radius", major, 2.0 * 2.0_f64.sqrt(), 1.0);
    close("the ellipse's minor radius", minor, 2.0, 1.0);
    assert!(given.model.coedges.iter().any(|c| matches!(c.pcurve, Some(model::Pcurve::Ellipse { .. }))), "its image in the plane");
    let bore = cylinder(v(-5.0, 0.0, 5.0), v(1.0, 0.0, 0.0), 1.0, 10.0).unwrap();
    let crossed = boolean(&rod, &bore, BoolOp::Cut).unwrap().unwrap();
    round_trip("a rod bored across", &crossed, None, None);
}

#[test]
fn rounds_and_chamfers_cross_as_their_nets_and_are_named() {
    let edge = [v(10.0, 5.0, 4.0)];
    // A round takes (1 - π/4) r² off along the 10 mm edge.
    let off = |r: f64| 10.0 * (1.0 - PI / 4.0) * r * r;
    let named = |what: &str, body: &Body, volume: Option<f64>| {
        let (given, back) = round_trip(what, body, volume, None);
        let blends: Vec<u64> = (0..).zip(&body.record().faces).filter(|(_, f)| matches!(f.surface, Surface::Blend { .. })).map(|(i, _)| i).collect();
        assert!(!blends.is_empty(), "{what}: a face held by its definition");
        let lost: Vec<u64> = given
            .not_kept
            .iter()
            .filter_map(|n| match n.item {
                Item::Face(f) => Some(f),
                Item::Edge(_) => None,
            })
            .collect();
        assert_eq!(lost, blends, "{what}: each named, and no other face");
        assert!(given.not_kept.iter().filter(|n| matches!(n.item, Item::Face(_))).all(|n| n.reason == NotKeptReason::NotCarried));
        assert!(back.not_kept.is_empty(), "{what}: the reader does not say again what the giver said");
        measure_mass(&back.body).unwrap().volume
    };
    // A constant round of a straight edge is a cylinder, and crosses as one with nothing lost.
    let (given, _) = round_trip("a round", &crate::fillet(&block(), &edge, 1.0).unwrap(), Some(400.0 - off(1.0)), None);
    assert_eq!(definitions(&given).count(), 0, "a round: {:?}", given.not_kept);
    let got = named("a round from 1 to 2", &crate::fillet_variable(&block(), edge[0], v(10.0, 0.0, 4.0), 1.0, 2.0).unwrap(), None);
    assert!(400.0 - off(2.0) < got && got < 400.0 - off(1.0), "between its two sizes: {got}");
    let got = named("a G2 round", &crate::fillet_g2(&block(), &edge, 1.0).unwrap(), None);
    assert!(400.0 - 5.0 < got && got < 400.0, "between the sharp edge and its chamfer: {got}");
    let tall = crate::fillet(&block(), &[v(10.0, 10.0, 2.0)], 2.0).unwrap();
    // Its top edge runs straight, round the first round and straight on: cylinders and a torus.
    let (given, back) = round_trip("a round on a round", &crate::fillet(&tall, &[v(10.0, 5.0, 4.0)], 0.5).unwrap(), None, None);
    assert_eq!(definitions(&given).count(), 0, "a round on a round: {:?}", given.not_kept);
    let got = measure_mass(&back.body).unwrap().volume;
    assert!(got < 400.0 - 4.0 * (1.0 - PI / 4.0) * 4.0, "both rounds take material: {got}");
}

#[test]
fn a_chamfer_crosses() {
    let cut = crate::chamfer(&block(), &[v(10.0, 5.0, 4.0)], 1.0).unwrap();
    // A triangle of half a square along the edge; its two strips of face for the slope.
    round_trip("a chamfer", &cut, Some(400.0 - 5.0), Some(360.0 - 20.0 - 1.0 + 10.0 * 2.0_f64.sqrt()));
}

/// A rod of radius 5 and height 4, its top rim rounded by 1, and the round's face.
fn rounded_rod() -> (Body, usize) {
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 4.0).unwrap();
    let body = crate::fillet(&rod, &[v(5.0, 0.0, 4.0)], 1.0).unwrap();
    let f = body.record().faces.iter().position(|f| matches!(f.surface, Surface::Blend { .. })).expect("a round held by its definition");
    (body, f)
}

#[test]
fn the_round_of_a_rim_crosses() {
    let (round, f) = rounded_rod();
    // The corner taken off is a unit square less a quarter disc, turned about the axis: its
    // first moment about the rim is 5/6 - π/4 (Pappus).
    let taken = 2.0 * PI * (5.0 * (1.0 - PI / 4.0) - (5.0 / 6.0 - PI / 4.0));
    let (given, _) = round_trip("a rim's round", &round, Some(100.0 * PI - taken), None);
    let lost: Vec<_> = definitions(&given).cloned().collect();
    assert_eq!(lost, [NotKept { item: Item::Face(f as u64), kind: DefinitionKind::Blend, reason: NotKeptReason::NotCarried }]);
}

#[test]
fn the_offset_of_a_round_crosses_as_its_net() {
    let (round, f) = rounded_rod();
    let sheet = crate::offset_surface(&round, &[f], 0.5, 1e-3).unwrap();
    // A quarter circle of radius 1.5 about a point 4 from the axis, turned about it (Pappus).
    let area = 2.0 * PI * 1.5 * (4.0 * FRAC_PI_2 + 1.5);
    round_trip("an offset round", &sheet, None, Some(area));
}

#[test]
fn a_thread_crosses_as_its_nets_and_its_walls_are_named() {
    let thread = crate::exact::tests::ridge_thread(6.0, 1.0, 3.0);
    let (given, back) = round_trip("a thread", &thread, None, None);
    let walls = thread.record().faces.iter().filter(|f| matches!(f.surface, Surface::Sweep { .. })).count();
    assert!(walls > 0, "{:?}", given.not_kept);
    assert_eq!(given.not_kept.iter().filter(|n| n.kind == DefinitionKind::ScrewWall).count(), walls);
    // Between its core and its crest, 5 long.
    let got = measure_mass(&back.body).unwrap().volume;
    let core = 3.0 - 5.0 / 8.0 * 3.0_f64.sqrt() / 2.0;
    assert!(PI * core * core * 5.0 < got && got < 45.0 * PI, "{got}");
}

#[test]
fn tolerances_cross_and_only_grow() {
    let mut given = to_neutral(&block()).unwrap();
    let (e, vertex) = (given.model.edges[0].id.clone(), given.model.vertices[7].id.clone());
    given.model.edges[0].tolerance = Some(2e-4);
    given.model.vertices[7].tolerance = Some(3e-4);
    let point = given.model.vertices[7].point;
    let back = from_neutral(&given).unwrap();
    let original = given.edges.iter().find(|(_, id)| *id == e).unwrap().0;
    let to = back.edges.iter().find(|(from, _)| *from == original).unwrap().1;
    let record = back.body.record();
    assert_eq!(record.edges[to as usize].tolerance, 2e-4);
    let at = record.vertices.iter().find(|x| x.point == point).unwrap_or_else(|| panic!("vertex {vertex}"));
    assert!(at.tolerance >= 3e-4);
    let again = to_neutral(&back.body).unwrap();
    assert_eq!(again.model.edges[to as usize].tolerance, Some(2e-4), "and out again");
    // A face's is held by its edges, the record having none of a face's own.
    let mut given = to_neutral(&block()).unwrap();
    given.model.faces[0].tolerance = Some(5e-4);
    let back = from_neutral(&given).unwrap();
    assert_eq!(back.body.record().edges.iter().filter(|e| e.tolerance >= 5e-4).count(), 4);
}

/// The whole model stated in centimetres, its bodies placed and each carrier under a placement:
/// what another writer may give for the same body.
#[test]
fn units_and_placements_are_read() {
    let m = motion();
    let turn = |t: [f64; 3]| model::Placement { rows: [0, 1, 2].map(|i| [m[0][i], m[1][i], m[2][i], t[i]]) };
    let mut given = to_neutral(&cone()).unwrap();
    given.model.units = model::LengthUnit::Centimetre;
    given.model.bodies[0].placement = Some(turn([1.0, 2.0, 3.0]));
    let back = from_neutral(&given).unwrap();
    let mass = measure_mass(&back.body).unwrap();
    close("a cone in centimetres", mass.volume, 4000.0 * PI, 1.0 + mass.area);
    // Its apex, 3 up the y axis.
    let apex = [0, 1, 2].map(|i| 10.0 * (3.0 * m[1][i] + [1.0, 2.0, 3.0][i]));
    let apex = v(apex[0], apex[1], apex[2]);
    assert!(back.body.record().vertices.iter().any(|x| (Vec3::from(x.point) - apex).len() <= LINEAR), "its apex at {apex:?}");

    // Each carrier turned back where it is stated and out again by its placement.
    let body = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 2.0, 5.0).unwrap();
    let mut given = to_neutral(&body).unwrap();
    let shift = model::Placement { rows: [[1.0, 0.0, 0.0, 7.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] };
    for s in &mut given.model.surfaces {
        match &mut s.carrier {
            model::SurfaceCarrier::Plane { frame } | model::SurfaceCarrier::Cylinder { frame, .. } => frame.origin[0] -= 7.0,
            other => panic!("{other:?}"),
        }
    }
    let placed: Vec<_> = given
        .model
        .surfaces
        .iter()
        .map(|s| model::Surface { id: format!("{} placed", s.id), carrier: model::SurfaceCarrier::Placed { basis: s.id.clone(), placement: shift } })
        .collect();
    given.model.surfaces.extend(placed);
    given.model.faces.iter_mut().for_each(|f| f.surface = format!("{} placed", f.surface));
    let back = from_neutral(&given).unwrap();
    close("placed carriers", measure_mass(&back.body).unwrap().volume, 20.0 * PI, 1.0 + 28.0 * PI);
}

/// `m` with each line's direction made `speed` long, given the line's length over its edge, and
/// all that goes by the line's parameter with it: the same lines at the same places.
fn at_speed(m: &mut model::Model, speed: impl Fn(f64) -> f64) {
    let mut lines = 0;
    for edge in &mut m.edges {
        let model::EdgeCarrier::Bounded { curve, interval: [a, b] } = &mut edge.carrier else { continue };
        let on = m.curves.iter_mut().find(|c| c.id == *curve).expect("the edge's curve");
        let model::CurveCarrier::Line { direction, .. } = &mut on.carrier else { continue };
        let s = speed(*b - *a);
        assert!((v(direction[0], direction[1], direction[2]).len() - 1.0).abs() < 1e-12, "written at length 1");
        *direction = direction.map(|x| x * s);
        (*a, *b) = (*a / s, *b / s);
        for coedge in m.coedges.iter_mut().filter(|c| c.edge == edge.id) {
            match &mut coedge.pcurve {
                Some(model::Pcurve::Line { direction, .. }) => *direction = direction.map(|x| x * s),
                Some(model::Pcurve::Nurbs(n)) => n.knots.iter_mut().for_each(|t| *t /= s),
                None => {}
                Some(other) => panic!("{other:?} over a line"),
            }
        }
        lines += 1;
    }
    assert!(lines > 0, "it has straight edges");
}

/// A line's direction carries its speed: another writer may run every straight edge from 0 to 1.
#[test]
fn a_line_is_read_at_the_speed_its_direction_gives() {
    let rod = cylinder(v(1.0, 2.0, 3.0), v(1.0, 1.0, 0.5), 2.0, 5.0).unwrap();
    for (what, body, volume, area) in [("a block", block(), 400.0, 360.0), ("a cylinder", rod, 20.0 * PI, 28.0 * PI)] {
        let written = to_neutral(&body).unwrap();
        // The square of the last two is not finite or nothing.
        let speeds: [(&str, fn(f64) -> f64); 5] =
            [("its edge's length", |length| length), ("a thousandth", |_| 0.001), ("250", |_| 250.0), ("1e200", |_| 1e200), ("1e-200", |_| 1e-200)];
        for (speed, of) in speeds {
            for (unit, mm) in [(model::LengthUnit::Millimetre, 1.0), (model::LengthUnit::Centimetre, 10.0)] {
                let what = format!("{what} in {unit:?}, its lines at {speed}");
                let mut given = written.clone();
                given.model.units = unit;
                at_speed(&mut given.model, of);
                // Half of the lines behind a placement, which turns the direction and keeps its length.
                let m = motion();
                let there = model::Placement { rows: [0, 1, 2].map(|i| [m[0][i], m[1][i], m[2][i], 0.0]) };
                let mut placed = Vec::new();
                for c in given.model.curves.iter_mut().step_by(2) {
                    let model::CurveCarrier::Line { origin, direction } = &mut c.carrier else { continue };
                    let back = |p: [f64; 3]| [0, 1, 2].map(|j| p[0] * m[j][0] + p[1] * m[j][1] + p[2] * m[j][2]);
                    (*origin, *direction) = (back(*origin), back(*direction));
                    let id = c.id.clone();
                    c.id = format!("{id} turned back");
                    placed.push(model::Curve { carrier: model::CurveCarrier::Placed { basis: c.id.clone(), placement: there }, id });
                }
                given.model.curves.extend(placed);
                let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(back.body.validity().is_empty(), "{what}: {:?}", back.body.validity());
                assert_eq!(back.edges.len(), body.record().edges.len(), "{what}: each edge read");
                let mass = measure_mass(&back.body).unwrap();
                let (volume, area) = (volume * mm * mm * mm, area * mm * mm);
                close(&format!("{what}: volume"), mass.volume, volume, 1.0 + area);
                close(&format!("{what}: area"), mass.area, area, 1.0 + area);
            }
        }
    }
}

/// The straight wire edges of [`with_wires`] by their vertices alone: a line's speed says nothing.
#[test]
fn a_wire_on_a_line_without_its_parameters_lies_between_its_vertices() {
    let body = with_wires(&flat_sheet(), 0);
    let written = to_neutral(&body).unwrap();
    for by in [1.0, 250.0, 1e200, 1e-200] {
        let what = format!("wires on lines at {by}");
        let mut given = written.clone();
        let m = &mut given.model;
        let wires: Vec<_> = m.shells.iter().flat_map(|s| s.wire_edges.clone()).collect();
        let mut lines = 0;
        for edge in m.edges.iter_mut().filter(|e| wires.contains(&e.id)) {
            let model::EdgeCarrier::Bounded { curve, .. } = &edge.carrier else { panic!("a bounded edge") };
            let curve = curve.clone();
            let on = m.curves.iter_mut().find(|c| c.id == curve).expect("the edge's curve");
            let model::CurveCarrier::Line { direction, .. } = &mut on.carrier else { continue };
            *direction = direction.map(|x| x * by);
            edge.carrier = model::EdgeCarrier::Curve(curve);
            lines += 1;
        }
        assert_eq!(lines, 2, "{what}: the one on the faces and the one after the arc");
        let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
        wires_crossed(&what, &body, &back);
    }
}

/// A line whose ends or parameter leave the finite numbers is refused, on faces and as a wire.
#[test]
fn a_line_that_is_not_finite_is_refused_by_name() {
    let written = to_neutral(&with_wires(&flat_sheet(), 0)).unwrap();
    let wires: Vec<_> = written.model.shells.iter().flat_map(|s| s.wire_edges.clone()).collect();
    for wire in [false, true] {
        for (what, speed, interval) in [("ends beyond every number", 1e308, None), ("a parameter that hardly runs", 1.0, Some([0.0, 1e-310]))] {
            let mut given = written.clone();
            let m = &mut given.model;
            let (edge, line) = m
                .edges
                .iter_mut()
                .filter(|e| wires.contains(&e.id) == wire)
                .find_map(|e| {
                    let model::EdgeCarrier::Bounded { curve, .. } = &e.carrier else { return None };
                    let line = m.curves.iter().position(|c| c.id == *curve && matches!(c.carrier, model::CurveCarrier::Line { .. }))?;
                    Some((e, line))
                })
                .expect("a straight edge");
            let model::EdgeCarrier::Bounded { interval: on, .. } = &mut edge.carrier else { panic!("a bounded edge") };
            *on = interval.unwrap_or(*on);
            let model::CurveCarrier::Line { direction, .. } = &mut m.curves[line].carrier else { panic!("a line") };
            *direction = direction.map(|x| x * speed);
            let id = edge.id.clone();
            let e = from_neutral(&given).map(|_| ()).expect_err(what).to_string();
            assert!(e.contains(&id) && e.contains("which is not finite"), "{what}, a wire: {wire}: {e}");
        }
    }
}

/// The axes of a frame and the axis of a revolution give a direction alone, and an extrusion's
/// vector runs its surface no further than its face: none of them at length 1 is the same body.
#[test]
fn axes_are_read_at_any_length() {
    let (ring, ring_volume) = turned_by_definition();
    let sphere = crate::sphere(v(1.0, -1.0, 2.0), 3.0).unwrap();
    let torus = crate::torus(v(0.0, 0.0, 0.0), 5.0, 1.0).unwrap();
    let rod = cylinder(v(1.0, 2.0, 3.0), v(1.0, 1.0, 0.5), 2.0, 5.0).unwrap();
    let bodies = [
        ("a block", block(), 400.0),
        ("a cylinder", rod, 20.0 * PI),
        ("a cone", cone(), 4.0 * PI),
        ("a sphere", sphere, 36.0 * PI),
        ("a torus", torus, 10.0 * PI * PI),
        ("an arch turned", ring, ring_volume),
    ];
    let mut met = [0; 3];
    for (what, body, volume) in bodies {
        for by in [0.01, 40.0] {
            let what = format!("{what}, its axes {by} long");
            let mut given = to_neutral(&body).unwrap();
            let long = |d: &mut [f64; 3]| *d = d.map(|x| x * by);
            for s in &mut given.model.surfaces {
                use model::SurfaceCarrier as On;
                match &mut s.carrier {
                    On::Plane { frame }
                    | On::Cylinder { frame, .. }
                    | On::Cone { frame, .. }
                    | On::Sphere { frame, .. }
                    | On::Torus { frame, .. } => {
                        long(&mut frame.axis);
                        long(&mut frame.x);
                        met[0] += 1;
                    }
                    On::Revolution { axis, .. } => {
                        long(axis);
                        met[1] += 1;
                    }
                    _ => {}
                }
            }
            for c in &mut given.model.curves {
                if let model::CurveCarrier::Circle { frame, .. } | model::CurveCarrier::Ellipse { frame, .. } = &mut c.carrier {
                    long(&mut frame.axis);
                    long(&mut frame.x);
                    met[2] += 1;
                }
            }
            let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(back.body.validity().is_empty(), "{what}: {:?}", back.body.validity());
            let mass = measure_mass(&back.body).unwrap();
            close(&what, mass.volume, volume, 1.0 + mass.area);
        }
    }
    assert!(met.iter().all(|n| *n > 0), "surfaces, revolutions and curves: {met:?}");
}

/// Bodies as scx writes them (`scx/`, made by scx from the dimensions below): another kernel's use
/// of the model, not solidcore's own.
#[test]
fn bodies_scx_wrote_are_read() {
    let slant = 13.0_f64.sqrt();
    let bodies = [
        ("a block 10 by 8 by 4", include_str!("scx/block.json"), 320.0, 304.0, [6, 12]),
        ("the block with a hole of radius 2", include_str!("scx/drilled.json"), 320.0 - 16.0 * PI, 304.0 + 8.0 * PI, [7, 15]),
        ("a cylinder of radius 2, 5 high", include_str!("scx/cylinder.json"), 20.0 * PI, 28.0 * PI, [3, 3]),
        ("a cone of radius 2, 3 high", include_str!("scx/cone.json"), 4.0 * PI, PI * (4.0 + 2.0 * slant), [2, 2]),
    ];
    for (what, text, volume, area, count) in bodies {
        let model = model::json::read(text).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let faces: Vec<_> = (0_u64..).zip(&model.faces).map(|(i, f)| (i, f.id.clone())).collect();
        let edges: Vec<_> = (0_u64..).zip(&model.edges).map(|(i, e)| (i, e.id.clone())).collect();
        assert_eq!([faces.len(), edges.len()], count, "{what}: written");
        let given = NeutralBody { model, faces, edges, not_kept: Vec::new() };
        let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(back.body.validity().is_empty(), "{what}: {:?}", back.body.validity());
        assert_eq!([back.faces.len(), back.edges.len()], count, "{what}: each face and edge read");
        assert!(back.made_faces.is_empty() && back.made_edges.is_empty(), "{what}: made {:?} {:?}", back.made_faces, back.made_edges);
        assert!(back.not_kept.is_empty(), "{what}: {:?}", back.not_kept);
        let mass = measure_mass(&back.body).unwrap();
        close(&format!("{what}: volume"), mass.volume, volume, 1.0 + area);
        close(&format!("{what}: area"), mass.area, area, 1.0 + area);
    }
}

/// The spline of a helix of `turns` turns, of radius 5 and pitch 1.5, from height `z` at angle 0:
/// a cubic through its points and slopes, its parameter the angle.
fn helix(turns: u32, z: f64) -> model::NurbsCurve {
    let spans = 160 * turns;
    let step = f64::from(turns) * 2.0 * PI / f64::from(spans);
    let (mut knots, mut points) = (vec![0.0; 4], Vec::new());
    for i in 0..=spans {
        let angle = f64::from(i) * step;
        let (sin, cos) = angle.det_sin_cos();
        let rise = 1.5 / (2.0 * PI);
        let (at, slope) = ([5.0 * cos, 5.0 * sin, z + rise * angle], [-5.0 * sin, 5.0 * cos, rise]);
        let along = |by: f64| std::array::from_fn(|k| at[k] + by * slope[k]);
        match i {
            0 => points.extend([at, along(step / 3.0)]),
            i if i == spans => points.extend([along(-step / 3.0), at]),
            _ => {
                points.extend([along(-step / 3.0), along(step / 3.0)]);
                knots.extend([angle; 2]);
            }
        }
    }
    knots.extend([f64::from(spans) * step; 4]);
    model::NurbsCurve { degree: 3, knots, points, weights: None, periodic: false }
}

/// A band 0.5 high that winds eight times round a cylinder of radius 5, between two helices, with
/// no flat curves given. Each helix takes over 2048 control points there, where a file's edge is
/// cut in two.
#[test]
fn an_edge_that_winds_many_times_round_its_face_is_read_in_one_piece() {
    let mut given = to_neutral(&flat_sheet()).unwrap();
    let m = &mut given.model;
    let (low, high) = (helix(8, 0.0), helix(8, 0.5));
    let run = [0.0, *low.knots.last().unwrap()];
    let corners = [[5.0, 0.0, 0.0], [5.0, 0.0, 12.0], [5.0, 0.0, 12.5], [5.0, 0.0, 0.5]];
    m.surfaces[0].carrier =
        model::SurfaceCarrier::Cylinder { frame: model::Frame { origin: [0.0; 3], axis: [0.0, 0.0, 1.0], x: [1.0, 0.0, 0.0] }, radius: 5.0 };
    m.faces[0].sense = model::Sense::Forward;
    let model::Boundary::Ring(ring) = m.loops[0].boundary.clone() else { panic!("four edges") };
    assert_eq!((m.faces.len(), ring.len(), m.edges.len()), (1, 4, 4));
    for (k, id) in ring.iter().enumerate() {
        let coedge = m.coedges.iter_mut().find(|c| c.id == *id).unwrap();
        // Up one helix, up a line, down the other helix and down a line.
        coedge.pcurve = None;
        coedge.sense = if k < 2 { model::Sense::Forward } else { model::Sense::Reversed };
        let mut ends = [corners[k], corners[(k + 1) % 4]];
        if k >= 2 {
            ends.reverse();
        }
        let edge = m.edges.iter_mut().find(|e| e.id == coedge.edge).unwrap();
        (edge.start, edge.end) = (format!("corner {:?}", ends[0]), format!("corner {:?}", ends[1]));
        let model::EdgeCarrier::Bounded { curve, interval } = &mut edge.carrier else { panic!("a bounded edge") };
        let on = m.curves.iter_mut().find(|c| c.id == *curve).unwrap();
        (on.carrier, *interval) = match k {
            0 => (model::CurveCarrier::Nurbs(low.clone()), run),
            2 => (model::CurveCarrier::Nurbs(high.clone()), run),
            _ => (model::CurveCarrier::Line { origin: ends[0], direction: [0.0, 0.0, 1.0] }, [0.0, 0.5]),
        };
    }
    m.vertices = corners.map(|point| model::Vertex { id: format!("corner {point:?}"), point, tolerance: None }).to_vec();
    let back = from_neutral(&given).unwrap();
    assert_eq!([back.faces.len(), back.edges.len(), back.body.record().edges.len()], [1, 4, 4]);
    assert!(back.split_edges().is_empty() && back.made_edges.is_empty(), "{:?} {:?}", back.split_edges(), back.made_edges);
    // On the cylinder unrolled it is a parallelogram: 0.5 high all along 16π times 5.
    let area = 40.0 * PI;
    close("the band's area", measure_mass(&back.body).unwrap().area, area, 1.0 + area);
}

#[test]
fn an_extrusion_is_read_and_its_spline_named() {
    let ellipse =
        |body: &Body| body.record().edges.iter().position(|e| matches!(e.curve, Curve::Ellipse { .. } | Curve::Circle { .. })).expect("a rim");
    for (what, body, volume, named) in [
        ("a cylinder", cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 2.0, 5.0).unwrap(), 20.0 * PI, false),
        ("an arch", crate::extrude(&Plane::XY, &[arched(0.0)], 0.0, 5.0).unwrap().pop().unwrap(), 180.0, true),
    ] {
        let mut given = to_neutral(&body).unwrap();
        let wall = given
            .model
            .surfaces
            .iter()
            .position(|s| matches!(s.carrier, model::SurfaceCarrier::Nurbs(_) | model::SurfaceCarrier::Cylinder { .. }))
            .expect("a curved wall");
        // Its profile: the curve of the wall's own edge at the bottom, run as it is.
        let profile = if named {
            let e = body.record().edges.iter().position(|e| matches!(e.curve, Curve::Spline { .. })).expect("the arch's edge");
            format!("k{e}")
        } else {
            format!("k{}", ellipse(&body))
        };
        given.model.surfaces[wall].carrier = model::SurfaceCarrier::Extrusion { profile, vector: [0.0, 0.0, 2.5] };
        let id = given.model.surfaces[wall].id.clone();
        for f in given.model.faces.iter_mut().filter(|f| f.surface == id) {
            // The wall's normal as an extrusion's, ∂profile × up: outward for a profile that runs
            // counter-clockwise from above, as both do.
            f.sense = model::Sense::Forward;
        }
        given.model.coedges.iter_mut().for_each(|c| c.pcurve = None);
        let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(back.body.validity().is_empty(), "{what}: {:?}", back.body.validity());
        close(what, measure_mass(&back.body).unwrap().volume, volume, 1000.0);
        let kinds: Vec<_> = back.not_kept.iter().map(|n| n.kind).collect();
        assert_eq!(kinds, if named { vec![DefinitionKind::Extrusion] } else { vec![] }, "{what}");
    }
}

/// How far the upper wall of [`ledged`] stands out over the lower one at its middle, mm.
const LEDGE: f64 = 1e-3;

/// A block of 10 by 10 by 4 whose wall at y = 10 is flat up to z = 2 and an arc over the same 10
/// above that, standing out by [`LEDGE`]: the ledge between them is a face of two edges.
fn ledged() -> Body {
    let q = |x: f64, y: f64| Vec2::new(x, y);
    // An arc over a chord of 10 with that height.
    let radius = (25.0 + LEDGE * LEDGE) / (2.0 * LEDGE);
    let half = 5.0_f64.det_atan2(radius - LEDGE);
    let arc = Seg2::Arc { center: q(5.0, 10.0 - (radius - LEDGE)), radius, start: FRAC_PI_2 - half, sweep: 2.0 * half };
    let line = |a, b| Seg2::Line { a, b };
    let outer = Loop2 { segs: vec![line(q(0.0, 0.0), q(10.0, 0.0)), line(q(10.0, 0.0), q(10.0, 10.0)), arc, line(q(0.0, 10.0), q(0.0, 0.0))] };
    let upper = crate::extrude(&Plane::XY, &[Region2 { outer, holes: Vec::new() }], 2.0, 4.0).unwrap().pop().unwrap();
    let lower = box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 2.0)).unwrap();
    boolean(&lower, &upper, BoolOp::Union).unwrap().unwrap()
}

#[test]
fn a_face_left_out_within_the_tolerance_is_named_as_not_kept() {
    let body = ledged();
    let uses = |f: usize| -> Vec<u64> {
        match body.record().faces[f].loops.as_slice() {
            [solidcore_record::brep::Loop::Edges { edges }] => edges.iter().map(|u| u64::from(u.edge)).collect(),
            _ => Vec::new(),
        }
    };
    let two: Vec<usize> = (0..body.face_count()).filter(|&f| uses(f).len() == 2).collect();
    let [ledge] = two[..] else { panic!("one ledge: {two:?}") };
    let mut given = to_neutral(&body).unwrap();
    // As written its ledge is a face like any other.
    assert_eq!(from_neutral(&given).unwrap().faces.len(), body.face_count());

    given.model.tolerance = Some(2.0 * LEDGE);
    let back = from_neutral(&given).unwrap();
    let gone = |pairs: &[(u64, u64)], n: usize| (0..n as u64).filter(|i| pairs.iter().all(|(from, _)| from != i)).collect::<Vec<_>>();
    let (faces, edges) = (gone(&back.faces, body.face_count()), gone(&back.edges, body.edge_count()));
    assert_eq!(faces, [ledge as u64], "the ledge alone has no face");
    assert!(edges.len() == 1 && uses(ledge).contains(&edges[0]), "its two edges are one: {edges:?}");
    let whole: Vec<Item> = back.not_kept.iter().filter(|n| n.kind == DefinitionKind::Whole).map(|n| n.item).collect();
    assert_eq!(whole, [Item::Face(faces[0]), Item::Edge(edges[0])], "{:?}", back.not_kept);

    given.faces.retain(|(id, _)| *id != faces[0]);
    let e = from_neutral(&given).map(|_| ()).expect_err("a face left out that has no name").to_string();
    assert!(e.contains("bounds nothing at the tolerance"), "{e}");
}

#[test]
fn what_cannot_be_read_is_refused_by_name() {
    let given = to_neutral(&block()).unwrap();
    let refusal = |what: &str, spoil: &dyn Fn(&mut model::Model), says: &str| {
        let mut bad = given.clone();
        spoil(&mut bad.model);
        let e = from_neutral(&bad).map(|_| ()).expect_err(what).to_string();
        assert!(e.contains(says), "{what}: {e}");
    };
    refusal("a wire body with faces", &|m| m.bodies[0].kind = model::BodyKind::Wire, "of a wire body has faces");
    refusal("a wire edge on a face", &|m| m.shells[0].wire_edges.push("e0".into()), "it bounds a face (wire edge e0)");
    refusal("a free vertex on a face", &|m| m.shells[0].free_vertices.push("v0".into()), "the free vertex v0 bounds an edge or a face");
    refusal("a kind of its own", &|m| m.surfaces[0].carrier = model::SurfaceCarrier::Other { kind: "helicoid".into() }, "a helicoid");
    let line =
        model::NurbsCurve { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0; 3], [1.0, 0.0, 0.0]], weights: None, periodic: false };
    let patch = model::NurbsSurface {
        u_degree: 1,
        v_degree: 1,
        u_knots: line.knots.clone(),
        v_knots: line.knots.clone(),
        points: vec![vec![[0.0; 3], [0.0, 1.0, 0.0]], vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]],
        weights: None,
        u_periodic: false,
        v_periodic: false,
    };
    refusal("a weighted curve", &|m| m.curves[0].carrier = model::CurveCarrier::NurbsWeighted(line.clone()), "multiplied by their weights");
    let form = model::CurveForm { exact: "c1".into(), net: line.clone(), weighted: false, within: None };
    refusal("a spline that is a line", &|m| m.curves[0].carrier = model::CurveCarrier::Form(Box::new(form.clone())), "says it is a line or a conic");
    refusal("a weighted surface", &|m| m.surfaces[0].carrier = model::SurfaceCarrier::NurbsWeighted(patch.clone()), "multiplied by their weights");
    let defined = model::Defined {
        net: patch.clone(),
        weighted: false,
        definition: model::SurfaceDefinition::Form(model::definition::Form { surface: "s1".into(), start: None }),
        source: None,
        placement: None,
        map: None,
        claim: model::definition::Claim {
            bound: None,
            basis: model::definition::ClaimBasis::Estimated,
            against: model::definition::Against::Definition,
            aim: None,
        },
    };
    refusal(
        "a surface with a definition",
        &|m| m.surfaces[0].carrier = model::SurfaceCarrier::Defined(Box::new(defined.clone())),
        "given by its definition",
    );
    refusal("a missing surface", &|m| m.faces[0].surface = "nowhere".into(), "no surface nowhere");
    refusal("two faces of one name", &|m| m.faces[1].id = m.faces[0].id.clone(), "are named f0");
    refusal("another's loop", &|m| m.loops[0].face = "f3".into(), "belongs to f3");
    refusal("a face listed twice", &|m| m.shells[0].faces.push("f0".into()), "listed twice");
    refusal("a face no shell lists", &|m| drop(m.shells[0].faces.pop()), "is listed by no shell");
    refusal("a number that is none", &|m| m.vertices[0].point[1] = f64::NAN, "not finite");
    refusal("no unit", &|m| m.units = model::LengthUnit::Other { name: "none".into(), millimetres: 0.0 }, "unit");
    refusal("no body", &|m| m.bodies.clear(), "face f0 is in no body");
    let grown = model::Placement { rows: [[2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0]] };
    refusal("a placement that scales", &|m| m.bodies[0].placement = Some(grown), "not a rotation");
    refusal(
        "a placement of itself",
        &|m| {
            let id = m.surfaces[0].id.clone();
            let still = model::Placement { rows: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] };
            m.surfaces[0].carrier = model::SurfaceCarrier::Placed { basis: id, placement: still };
        },
        "placements",
    );
    let mut twice = given.clone();
    twice.faces[1].1 = twice.faces[0].1.clone();
    assert!(from_neutral(&twice).is_err(), "two originals of one face");
}

#[test]
fn a_seam_the_reading_makes_is_listed_as_made() {
    // A whole sphere bounded by nothing: the record needs a seam, which is no edge of the model's.
    let mut given = to_neutral(&crate::sphere(v(0.0, 0.0, 0.0), 3.0).unwrap()).unwrap();
    given.model.faces[0].loops = model::FaceLoops::Unspecified(Vec::new());
    given.edges.clear();
    let back = from_neutral(&given).unwrap();
    close("a sphere", measure_mass(&back.body).unwrap().volume, 36.0 * PI, 1.0 + 36.0 * PI);
    assert_eq!((back.faces.len(), back.edges.len()), (1, 0));
    assert_eq!(back.made_edges.len(), back.body.edge_count());
    assert!(!back.made_edges.is_empty());
}

#[cfg(feature = "backend-loopback")]
#[test]
fn the_seam_gives_and_takes_a_held_body() {
    use solidcraft_kernel_api::HeldKernel;
    let kernel = crate::loopback::LoopbackKernel;
    let body = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 2.0, 5.0).unwrap();
    let held = kernel.import(&solidcraft_kernel_api::Exported { record: body.record().clone(), history: None }).unwrap().unwrap();
    let given = held.body.to_neutral().expect("the kernel writes the model").unwrap();
    let back = kernel.from_neutral(&given).expect("the kernel reads the model").unwrap();
    assert_eq!(back.body.counts(), Some((3, 3)));
    assert_eq!((back.faces.len(), back.edges.len()), (3, 3));
    assert!(back.not_kept.is_empty());
}
