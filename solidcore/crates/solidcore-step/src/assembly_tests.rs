//! Records assembled through [`Assembly`]'s own entry points, with no file behind them: a box of
//! six planes and twelve lines, one of them written against its vertices, and an edge whose
//! vertex lies far off its curve. Expected values are the box's own.

use std::collections::HashMap;

use super::*;
use solidcore::math::det;
use solidcore_record::brep::{Curve as BCurve, Curve2, Frame, Surface as BSurface};
use solidcore_record::Vec3;

/// The box's corner `c`: bit 0 is x (10 mm), bit 1 y (20 mm), bit 2 z (30 mm).
fn corner(c: usize) -> [f64; 3] {
    [
        if c & 1 == 0 { 0.0 } else { 10.0 },
        if c & 2 == 0 { 0.0 } else { 20.0 },
        if c & 4 == 0 { 0.0 } else { 30.0 },
    ]
}

/// Each face: its corners, counter-clockwise about its outward normal, and the plane's axes,
/// whose cross product is that normal.
const FACES: [([usize; 4], [f64; 3], [f64; 3]); 6] = [
    ([0, 2, 3, 1], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
    ([4, 5, 7, 6], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ([0, 1, 5, 4], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
    ([2, 6, 7, 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    ([0, 4, 6, 2], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
    ([1, 3, 7, 5], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
];

/// The box assembled, its edge from corner 0 to corner 1 written with its line running from 1
/// to 0 while its vertices are given as (0, 1).
fn assembled_box() -> R<(Solid, Vec<bool>)> {
    assembled_box_as(Kind::Solid)
}

/// [`assembled_box`] finished as a record of `kind`.
fn assembled_box_as(kind: Kind) -> R<(Solid, Vec<bool>)> {
    assembled_box_with(kind, |from, to| {
        Ok(BCurve::Line {
            start: corner(from),
            end: corner(to),
        })
    })
}

fn assembled_box_with(
    kind: Kind,
    curve: impl Fn(usize, usize) -> R<BCurve>,
) -> R<(Solid, Vec<bool>)> {
    let mut asm = Assembly::new(1e-6, None);
    let mut vertices = Vec::new();
    for c in 0..8 {
        vertices.push(asm.add_vertex(corner(c))?);
    }
    // (lower corner, higher corner) → the edge and the corner it starts at.
    let mut edges: HashMap<(usize, usize), (u32, usize)> = HashMap::new();
    let mut alongs = Vec::new();
    let mut faces = Vec::new();
    for (f, (corners, u_axis, v_axis)) in FACES.into_iter().enumerate() {
        let mut uses = Vec::new();
        for k in 0..4 {
            let (i, j) = (corners[k], corners[(k + 1) % 4]);
            let key = (i.min(j), i.max(j));
            let (e, start) = match edges.get(&key) {
                Some(found) => *found,
                None => {
                    let (a, z) = key;
                    // The one edge written backwards: its line runs from its second vertex.
                    let (from, to) = if key == (0, 1) { (z, a) } else { (a, z) };
                    let (e, along) = asm.add_edge(
                        key.0 as u64 * 8 + key.1 as u64,
                        curve(from, to)?,
                        [0.0, 1.0],
                        [vertices[a], vertices[z]],
                    )?;
                    alongs.push(along);
                    let start = if along { a } else { z };
                    edges.insert(key, (e, start));
                    (e, start)
                }
            };
            uses.push((e, start == i));
        }
        let plane = BSurface::Plane {
            origin: corner(corners[0]),
            u_axis,
            v_axis,
        };
        faces.push((
            asm.add_face(f as u64, plane, vec![Bound::Edges(uses)], Some(0), true)?,
            true,
        ));
    }
    Ok((asm.finish(0, "box".into(), vec![faces], kind)?, alongs))
}

#[test]
fn a_box_assembled_from_its_parts_is_a_closed_solid_record() {
    let (solid, _) = assembled_box().unwrap();
    let brep = &solid.brep;
    assert_eq!(
        (brep.faces.len(), brep.edges.len(), brep.vertices.len()),
        (6, 12, 8)
    );
    assert!(!solid.sheet);
    // The infinite region and the box's.
    assert_eq!(brep.regions.len(), 2);
    for e in &brep.edges {
        assert_eq!(e.uses.len(), 2, "every edge bounds two faces");
    }
    // Each face is named by the origin it was added with.
    let mut origins = solid.face_origin.clone();
    origins.sort_unstable();
    assert_eq!(origins, vec![0, 1, 2, 3, 4, 5]);
    assert!(
        solid.turned.is_empty(),
        "no face disagrees with its loops: {:?}",
        solid.turned
    );
}

/// Each record edge is named by the origin it was added with (the box's `8 * low + high`
/// corner), each once.
#[test]
fn every_edge_of_the_box_is_named_by_its_origin() {
    let (solid, _) = assembled_box().unwrap();
    let mut origins: Vec<u64> = solid
        .edge_origin
        .iter()
        .map(|o| o.expect("an edge added, not made"))
        .collect();
    origins.sort_unstable();
    let mut want: Vec<u64> = FACES
        .iter()
        .flat_map(|(c, _, _)| {
            (0..4).map(move |k| (c[k].min(c[(k + 1) % 4]), c[k].max(c[(k + 1) % 4])))
        })
        .map(|(a, z)| a as u64 * 8 + z as u64)
        .collect();
    want.sort_unstable();
    want.dedup();
    assert_eq!(origins, want);
}

/// The box with its top face (corners 4, 5, 7, 6 at z = 30) on a spline patch 40 mm square about
/// the face's centre c = (5, 10, 30), turned 30° about z and quadratic in u, its middle row of
/// control points 1 mm on along â: `p = c + s(u) â + 40 (v - 1/2) b̂`,
/// `s(u) = 40 u - 20 + 2 u (1 - u)`. No edge of the face runs along a line of its parameters,
/// no straight edge is a straight line in them, and there is no kernel to fit a pcurve. Where
/// `given`, each top use's pcurve is given as the straight (u, v) line between its ends (`off`
/// from them in u), which lies off its edge by at most a quarter of the 1 mm bulge.
fn box_with_spline_top(given: bool, off: f64) -> R<Solid> {
    let (sin, cos) = det::sin_cos(std::f64::consts::FRAC_PI_6);
    let (a, b) = ([cos, sin], [-sin, cos]);
    let c = [5.0, 10.0];
    // u where s(u) = t: the root in [0, 1] of -2u² + 42u - (20 + t).
    let u_of = |t: f64| (42.0 - (42.0f64 * 42.0 - 8.0 * (20.0 + t)).sqrt()) / 4.0;
    let uv = |p: [f64; 3]| {
        let d = [p[0] - c[0], p[1] - c[1]];
        [
            u_of(d[0] * a[0] + d[1] * a[1]) + off,
            0.5 + (d[0] * b[0] + d[1] * b[1]) / 40.0,
        ]
    };
    let at = |s: f64, v: f64| {
        [
            c[0] + s * a[0] + 40.0 * (v - 0.5) * b[0],
            c[1] + s * a[1] + 40.0 * (v - 0.5) * b[1],
            30.0,
        ]
    };
    let mut asm = Assembly::new(1e-6, None);
    let mut vertices = Vec::new();
    for c in 0..8 {
        vertices.push(asm.add_vertex(corner(c))?);
    }
    let mut edges: HashMap<(usize, usize), u32> = HashMap::new();
    let mut faces = Vec::new();
    for (f, (corners, u_axis, v_axis)) in FACES.into_iter().enumerate() {
        let (mut uses, mut pcurves) = (Vec::new(), Vec::new());
        for k in 0..4 {
            let (i, j) = (corners[k], corners[(k + 1) % 4]);
            let key = (i.min(j), i.max(j));
            let (p, q) = (corner(key.0), corner(key.1));
            let e = match edges.get(&key) {
                Some(e) => *e,
                None => {
                    let (e, _) = asm.add_edge(
                        key.0 as u64 * 8 + key.1 as u64,
                        BCurve::Line { start: p, end: q },
                        [0.0, 1.0],
                        [vertices[key.0], vertices[key.1]],
                    )?;
                    edges.insert(key, e);
                    e
                }
            };
            uses.push((e, i == key.0));
            pcurves.push(Some(Curve2::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![uv(p), uv(q)],
            }));
        }
        let face = if f == 1 {
            // Control rows at s = -20, 1 (the quadratic's middle: s(1/2) = 1/2 = (-20 + 2·1 + 20) / 4), 20.
            let surface = BSurface::Spline {
                u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                v_knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![
                    vec![at(-20.0, 0.0), at(-20.0, 1.0)],
                    vec![at(1.0, 0.0), at(1.0, 1.0)],
                    vec![at(20.0, 0.0), at(20.0, 1.0)],
                ],
            };
            if given {
                asm.add_face_with_pcurves(
                    f as u64,
                    surface,
                    vec![Bound::Edges(uses)],
                    Some(0),
                    true,
                    vec![pcurves],
                )?
            } else {
                asm.add_face(f as u64, surface, vec![Bound::Edges(uses)], Some(0), true)?
            }
        } else {
            asm.add_face(
                f as u64,
                BSurface::Plane {
                    origin: corner(corners[0]),
                    u_axis,
                    v_axis,
                },
                vec![Bound::Edges(uses)],
                Some(0),
                true,
            )?
        };
        faces.push((face, true));
    }
    asm.finish(0, "box".into(), vec![faces], Kind::Solid)
}

/// A spline face's pcurves given by its producer are its record's where the face has none in
/// closed form and no kernel is there to fit them, and without them the face is refused. Each
/// edge's tolerance covers its given pcurve's gap, up to a quarter of the 1 mm bulge (as a file's
/// pcurves are covered). Given off their edges by 0.1 in u (4 mm, past the 1 mm an edge's
/// tolerance may grow to), the record's check refuses them.
#[test]
fn a_spline_face_takes_the_pcurves_its_producer_gives() {
    assert!(
        box_with_spline_top(false, 0.0).is_err(),
        "no pcurves on the top without a kernel to fit them"
    );
    let solid = box_with_spline_top(true, 0.0).unwrap();
    let brep = &solid.brep;
    assert_eq!(
        (brep.faces.len(), brep.edges.len(), brep.vertices.len()),
        (6, 12, 8)
    );
    let top = solid.face_origin.iter().position(|o| *o == 1).unwrap();
    assert!(matches!(brep.faces[top].surface, BSurface::Spline { .. }));
    let worst = brep.edges.iter().map(|e| e.tolerance).fold(0.0, f64::max);
    assert!(
        worst <= 0.25 * 1.5 + 1e-6,
        "the most tolerance an edge takes, {worst} mm"
    );
    assert!(
        box_with_spline_top(true, 0.1).is_err(),
        "pcurves off their edges"
    );
}

/// The top face's cubic edge lies off its plane only between the 16 even gap samples (#11652).
#[test]
fn a_spline_edge_off_its_plane_between_the_even_samples_keeps_its_face() {
    let knots = vec![
        0.0, 0.0, 0.0, 0.0, 0.95, 0.96, 0.97, 0.98, 0.99, 1.0, 1.0, 1.0, 1.0,
    ];
    let lift = 1e-3;
    let bent = |from: usize, to: usize| {
        if (from, to) != (4, 5) {
            return Ok(BCurve::Line {
                start: corner(from),
                end: corner(to),
            });
        }
        let points: Vec<[f64; 3]> = (0..9)
            .map(|j| {
                let x = 10.0 * knots[j + 1..j + 4].iter().sum::<f64>() / 3.0;
                [x, 0.0, if j == 5 { 30.0 + lift } else { 30.0 }]
            })
            .collect();
        spline_curve(3, knots.clone(), &points, None)
    };
    let (solid, _) = assembled_box_with(Kind::Solid, bent).unwrap();
    assert!(!solid.sheet, "{:?}", solid.notes);
    let brep = &solid.brep;
    assert_eq!(
        (brep.faces.len(), brep.edges.len(), brep.vertices.len()),
        (6, 12, 8)
    );
    let spline = brep
        .edges
        .iter()
        .find(|e| matches!(e.curve, BCurve::Spline { .. }))
        .unwrap();
    assert!(
        spline.tolerance >= 0.667 * lift,
        "the tolerance {} covers the 0.667 µm the edge lies off its plane",
        spline.tolerance
    );
}

/// A spline face's cubic edge lies off it only between the 16 even gap samples, in knot spans
/// crowded at its start: the edge's tolerance covers that too, as the mesher holds every node of
/// the edge to it.
#[test]
fn a_spline_edge_off_its_spline_face_between_the_even_samples_is_covered() {
    let lift = 0.05;
    let solid = box_with_a_rise_between_the_even_samples([0.0, 0.0, lift]);
    let edge = solid
        .brep
        .edges
        .iter()
        .find(|e| matches!(e.curve, BCurve::Spline { .. }))
        .unwrap();
    // The curve rises to more than half its control point's lift.
    assert!(
        edge.tolerance >= 0.5 * lift,
        "the tolerance {} covers the edge's rise off its face",
        edge.tolerance
    );
}

/// A rise only the knot spans' middles show, past what an edge may hold: the face is not refused
/// for it (#42234).
#[test]
fn a_rise_past_what_an_edge_may_hold_between_the_even_samples_still_builds() {
    box_with_a_rise_between_the_even_samples([0.0, 0.0, 3.0]);
}

/// A spline face's cubic edge stays on it but runs ahead of its pcurve between the 16 even gap
/// samples: it lies off nothing there, so its tolerance is not loosened.
#[test]
fn a_spline_edge_ahead_of_its_pcurve_between_the_even_samples_keeps_its_tolerance() {
    let solid = box_with_a_rise_between_the_even_samples([0.05, 0.0, 0.0]);
    let edge = solid
        .brep
        .edges
        .iter()
        .find(|e| matches!(e.curve, BCurve::Spline { .. }))
        .unwrap();
    assert!(
        edge.tolerance < 1e-3,
        "the tolerance {} is loosened for an edge on its face",
        edge.tolerance
    );
}

/// The box whose top is a spline patch, its edge from corner 4 to corner 5 one control
/// point moved by `shift` within the first few knot spans, between the even samples.
fn box_with_a_rise_between_the_even_samples(shift: [f64; 3]) -> Solid {
    let knots = vec![
        0.0, 0.0, 0.0, 0.0, 0.01, 0.02, 0.03, 0.04, 1.0, 1.0, 1.0, 1.0,
    ];
    let (from, to) = (corner(4), corner(5));
    let points: Vec<[f64; 3]> = (0..8)
        .map(|j| {
            let s = knots[j + 1..j + 4].iter().sum::<f64>() / 3.0;
            let mut p: [f64; 3] = std::array::from_fn(|d| from[d] + s * (to[d] - from[d]));
            if j == 2 {
                p = std::array::from_fn(|d| p[d] + shift[d]);
            }
            p
        })
        .collect();
    let mut asm = Assembly::new(1e-6, None);
    let mut vertices = Vec::new();
    for c in 0..8 {
        vertices.push(asm.add_vertex(corner(c)).unwrap());
    }
    let mut edges: HashMap<(usize, usize), u32> = HashMap::new();
    let mut faces = Vec::new();
    for (f, (corners, u_axis, v_axis)) in FACES.into_iter().enumerate() {
        let (mut uses, mut pcurves) = (Vec::new(), Vec::new());
        for k in 0..4 {
            let (i, j) = (corners[k], corners[(k + 1) % 4]);
            let key = (i.min(j), i.max(j));
            let e = match edges.get(&key) {
                Some(e) => *e,
                None => {
                    let curve = if key == (4, 5) {
                        spline_curve(3, knots.clone(), &points, None).unwrap()
                    } else {
                        BCurve::Line {
                            start: corner(key.0),
                            end: corner(key.1),
                        }
                    };
                    let (e, _) = asm
                        .add_edge(
                            key.0 as u64 * 8 + key.1 as u64,
                            curve,
                            [0.0, 1.0],
                            [vertices[key.0], vertices[key.1]],
                        )
                        .unwrap();
                    edges.insert(key, e);
                    e
                }
            };
            uses.push((e, i == key.0));
            // The top's corners 4, 5, 6, 7 are (0, 0), (1, 0), (0, 1), (1, 1) of its patch.
            let uv = |c: usize| [(c & 1) as f64, ((c >> 1) & 1) as f64];
            pcurves.push(Some(Curve2::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![uv(key.0), uv(key.1)],
            }));
        }
        let face = if f == 1 {
            let surface = BSurface::Spline {
                u_knots: vec![0.0, 0.0, 1.0, 1.0],
                v_knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![vec![corner(4), corner(6)], vec![corner(5), corner(7)]],
            };
            asm.add_face_with_pcurves(
                f as u64,
                surface,
                vec![Bound::Edges(uses)],
                Some(0),
                true,
                vec![pcurves],
            )
            .unwrap()
        } else {
            asm.add_face(
                f as u64,
                BSurface::Plane {
                    origin: corner(corners[0]),
                    u_axis,
                    v_axis,
                },
                vec![Bound::Edges(uses)],
                Some(0),
                true,
            )
            .unwrap()
        };
        faces.push((face, true));
    }
    asm.finish(0, "box".into(), vec![faces], Kind::Solid)
        .unwrap()
}

/// A solid's shell still closed when faces are left out bounds a region of its own: the
/// material inside it where it is the outer shell, a cavity where it is a void, and a cavity
/// still where it is a void left first because every face of the outer shell was left out.
#[test]
fn a_closed_shell_of_an_open_solid_keeps_its_role() {
    for (voids, outer, void) in [
        (false, true, false),
        (true, true, false),
        (true, false, true),
    ] {
        let (solid, _) = assembled_box_as(Kind::Open { voids, outer }).unwrap();
        assert!(solid.sheet);
        let bounded: Vec<bool> = solid.brep.regions.iter().skip(1).map(|r| r.void).collect();
        assert_eq!(bounded, vec![void], "voids {voids}, outer {outer}");
    }
}

/// Two diagonal 1 × 1 × 2 lobes touch along x = y = 0, 0 <= z <= 1. A unit
/// cube joins them above z = 1: volume 2 + 2 + 1 = 5. Two of the contact faces
/// continue above the contact and share another edge there. Face-list order is
/// deliberately different from radial order round the four-face contact edge.
#[test]
fn a_partial_edge_contact_is_ordered_by_geometry_instead_of_face_order() {
    let polygons: &[&[[f64; 3]]] = &[
        &[
            [0., 0., 0.],
            [0., 0., 1.],
            [0., 0., 2.],
            [1., 0., 2.],
            [1., 0., 0.],
        ],
        &[[0., -1., 0.], [0., -1., 1.], [0., 0., 1.], [0., 0., 0.]],
        &[
            [0., 0., 0.],
            [0., 1., 0.],
            [0., 1., 2.],
            [0., 0., 2.],
            [0., 0., 1.],
        ],
        &[[-1., 0., 0.], [0., 0., 0.], [0., 0., 1.], [-1., 0., 1.]],
        &[[0., -1., 0.], [0., 0., 0.], [1., 0., 0.], [1., -1., 0.]],
        &[[-1., 0., 0.], [-1., 1., 0.], [0., 1., 0.], [0., 0., 0.]],
        &[
            [-1., -1., 2.],
            [1., -1., 2.],
            [1., 0., 2.],
            [0., 0., 2.],
            [0., 1., 2.],
            [-1., 1., 2.],
        ],
        &[
            [0., -1., 0.],
            [1., -1., 0.],
            [1., -1., 2.],
            [-1., -1., 2.],
            [-1., -1., 1.],
            [0., -1., 1.],
        ],
        &[
            [-1., 0., 0.],
            [-1., 0., 1.],
            [-1., -1., 1.],
            [-1., -1., 2.],
            [-1., 1., 2.],
            [-1., 1., 0.],
        ],
        &[[0., 1., 0.], [-1., 1., 0.], [-1., 1., 2.], [0., 1., 2.]],
        &[[1., -1., 0.], [1., 0., 0.], [1., 0., 2.], [1., -1., 2.]],
        &[[-1., -1., 1.], [-1., 0., 1.], [0., 0., 1.], [0., -1., 1.]],
    ];
    let mut asm = Assembly::new(1e-6, None);
    let mut points = Vec::new();
    let mut vertices = Vec::new();
    let mut edges = HashMap::new();
    let mut faces = Vec::new();
    for (f, polygon) in polygons.iter().enumerate() {
        let mut corners = Vec::new();
        for &p in *polygon {
            let c = points.iter().position(|&q| p == q).unwrap_or_else(|| {
                points.push(p);
                vertices.push(asm.add_vertex(p).unwrap());
                points.len() - 1
            });
            corners.push(c);
        }
        let mut uses = Vec::new();
        for i in 0..corners.len() {
            let (a, b) = (corners[i], corners[(i + 1) % corners.len()]);
            let key = (a.min(b), a.max(b));
            let e = *edges.entry(key).or_insert_with(|| {
                asm.add_edge(
                    (key.0 * 100 + key.1) as u64,
                    BCurve::Line {
                        start: points[key.0],
                        end: points[key.1],
                    },
                    [0., 1.],
                    [vertices[key.0], vertices[key.1]],
                )
                .unwrap()
                .0
            });
            uses.push((e, a == key.0));
        }
        let p = |i: usize| {
            let [x, y, z] = polygon[i];
            solidcore::Vec3::new(x, y, z)
        };
        // The first side may contain the contact's collinear split vertex.
        let u = (p(1) - p(0)).unitize().unwrap();
        let n = u.cross(p(polygon.len() - 1) - p(0)).unitize().unwrap();
        let v = n.cross(u);
        let surface = BSurface::Plane {
            origin: polygon[0],
            u_axis: [u.x, u.y, u.z],
            v_axis: [v.x, v.y, v.z],
        };
        faces.push((
            asm.add_face(f as u64, surface, vec![Bound::Edges(uses)], Some(0), true)
                .unwrap(),
            true,
        ));
    }
    let solid = asm
        .finish(0, "partial contact".into(), vec![faces], Kind::Solid)
        .unwrap();
    assert_eq!(
        solid
            .brep
            .edges
            .iter()
            .filter(|e| e.uses.len() == 4)
            .count(),
        1
    );
    let contact = solid.brep.edges.iter().find(|e| e.uses.len() == 4).unwrap();
    let ends = |e: &solidcore_record::brep::Edge| {
        e.vertices.map(|v| solid.brep.vertices[v as usize].point)
    };
    assert_eq!(ends(contact), [[0., 0., 0.], [0., 0., 1.]]);
    let continuation = solid
        .brep
        .edges
        .iter()
        .find(|e| ends(e) == [[0., 0., 1.], [0., 0., 2.]])
        .unwrap();
    assert_eq!(
        continuation
            .uses
            .iter()
            .map(|u| solid.face_origin[u.face as usize])
            .collect::<Vec<_>>(),
        [0, 2]
    );
    // About +z the inward rays are +x, +y, -x, -y, with material in the
    // southeast and northwest quadrants. The two faces ending at z = 1
    // must separate the two faces that continue above it.
    assert_eq!(
        contact
            .uses
            .iter()
            .map(|u| solid.face_origin[u.face as usize])
            .collect::<Vec<_>>(),
        [0, 2, 3, 1]
    );
    // Restoring the file's face order reproduces the old export refusal on the
    // very same geometry. A material-alternation check cannot repair that order.
    let mut unordered = solid.brep.clone();
    unordered
        .edges
        .iter_mut()
        .find(|e| e.uses.len() == 4)
        .unwrap()
        .uses
        .sort_unstable_by_key(|u| u.face);
    let (bad, _) = solidcore_ops::Body::from_record(&unordered, false).unwrap();
    let refused = bad.to_record().unwrap_err().to_string();
    assert!(
        refused.contains("faces do not alternate between material and space"),
        "{refused}"
    );
    let (body, _) = solidcore_ops::Body::from_record(&solid.brep, false).unwrap();
    let (record, _) = body.to_record().unwrap();
    record.validate_built().unwrap();
    assert_eq!(record.faces.len(), 12);
    assert!((body.volume(1e-9).unwrap() - 5.).abs() < 1e-9);
}

#[test]
fn an_edge_written_against_its_vertices_is_turned_round_and_noted() {
    let (solid, alongs) = assembled_box().unwrap();
    assert_eq!(alongs.iter().filter(|a| !**a).count(), 1, "{alongs:?}");
    assert!(
        solid.notes.iter().any(|n| n.contains(
            "1 edges whose vertices lie at the other ends of their intervals turned round"
        )),
        "{:?}",
        solid.notes
    );
    // Every edge's curve starts at its first vertex and ends at its second.
    for e in &solid.brep.edges {
        let BCurve::Line { start, end } = &e.curve else {
            panic!("{:?}", e.curve)
        };
        let [a, z] = e.vertices.map(|v| solid.brep.vertices[v as usize].point);
        let at = |t: f64| [0, 1, 2].map(|k| start[k] + t * (end[k] - start[k]));
        assert_eq!((at(e.interval[0]), at(e.interval[1])), (a, z));
    }
}

#[test]
fn a_vertex_far_off_its_edge_refuses_the_edge() {
    let mut asm = Assembly::new(1e-6, None);
    let a = asm.add_vertex([0.0, 0.0, 0.0]).unwrap();
    let z = asm.add_vertex([10.0, 5.0, 0.0]).unwrap();
    let line = BCurve::Line {
        start: [0.0, 0.0, 0.0],
        end: [10.0, 0.0, 0.0],
    };
    let e = asm.add_edge(7, line, [0.0, 1.0], [a, z]).unwrap_err();
    assert!(
        e.starts_with("edge #7: a vertex lies 5 mm off its curve"),
        "{e}"
    );
}

/// A sphere face bounded by its two poles alone, added through the API, is the whole ball:
/// one face whose seam is a meridian, and the ball's volume.
#[test]
fn a_sphere_bounded_by_its_poles_is_the_whole_ball() {
    let r = 7.0;
    let mut asm = Assembly::new(1e-6, None);
    let south = asm.add_vertex([1.0, 2.0, 3.0 - r]).unwrap();
    let north = asm.add_vertex([1.0, 2.0, 3.0 + r]).unwrap();
    let frame = solidcore_record::brep::Frame {
        origin: [1.0, 2.0, 3.0],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    let face = asm
        .add_face(
            0,
            BSurface::Sphere { frame, radius: r },
            vec![Bound::Vertex(south), Bound::Vertex(north)],
            None,
            true,
        )
        .unwrap();
    let solid = asm
        .finish(0, "ball".into(), vec![vec![(face, true)]], Kind::Solid)
        .unwrap();
    assert_eq!(
        (solid.brep.faces.len(), solid.brep.edges.len()),
        (1, 1),
        "one face, its meridian seam"
    );
    let (body, _) = solidcore_ops::Body::from_record(&solid.brep, false).unwrap();
    let v = body.volume(1e-9).unwrap();
    let ball = 4.0 / 3.0 * std::f64::consts::PI * r * r * r;
    assert!((v - ball).abs() < 1e-6 * ball, "{v} vs {ball}");
}

/// The spline constructors refuse what no spline is: knots that decrease or leave no domain,
/// coordinates that are not numbers, weights that are not positive.
#[test]
fn malformed_splines_are_refused() {
    let pts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
    assert!(spline_curve(1, vec![0.0, 0.0, 1.0, 1.0], &pts, None).is_ok());
    assert!(spline_curve(1, vec![0.0; 4], &pts, None)
        .unwrap_err()
        .contains("domain is empty"));
    assert!(spline_curve(1, vec![0.0, 1.0, 0.5, 1.0], &pts, None)
        .unwrap_err()
        .contains("increasing"));
    assert!(spline_curve(1, vec![0.0, 0.0, f64::NAN, 1.0], &pts, None)
        .unwrap_err()
        .contains("increasing"));
    assert!(spline_curve(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        &[[f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]],
        None
    )
    .unwrap_err()
    .contains("finite"));
    assert!(
        spline_curve(1, vec![0.0, 0.0, 1.0, 1.0], &pts, Some(&[1.0, 0.0]))
            .unwrap_err()
            .contains("weight")
    );
    let grid = vec![
        vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
    ];
    let k = || vec![0.0, 0.0, 1.0, 1.0];
    assert!(spline_surface([1, 1], [k(), k()], &grid, None).is_ok());
    assert!(spline_surface([1, 1], [vec![0.0; 4], k()], &grid, None)
        .unwrap_err()
        .contains("domain is empty"));
    let mut bad = grid.clone();
    bad[1][1][2] = f64::INFINITY;
    assert!(spline_surface([1, 1], [k(), k()], &bad, None)
        .unwrap_err()
        .contains("finite"));
    assert!(spline_surface(
        [1, 1],
        [k(), k()],
        &grid,
        Some(&[vec![1.0, 1.0], vec![1.0, -1.0]])
    )
    .unwrap_err()
    .contains("weight"));
}

/// Finite coordinates and weights whose products overflow are refused, by both constructors.
#[test]
fn weighted_control_points_that_overflow_are_refused() {
    let big = [[f64::MAX, 0.0, 0.0], [1.0, 0.0, 0.0]];
    let e = spline_curve(1, vec![0.0, 0.0, 1.0, 1.0], &big, Some(&[2.0, 1.0])).unwrap_err();
    assert!(e.contains("weighted control points"), "{e}");
    let grid = vec![
        vec![[f64::MAX, 0.0, 0.0], [0.0, 1.0, 0.0]],
        vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
    ];
    let k = || vec![0.0, 0.0, 1.0, 1.0];
    let e = spline_surface(
        [1, 1],
        [k(), k()],
        &grid,
        Some(&[vec![2.0, 1.0], vec![1.0, 1.0]]),
    )
    .unwrap_err();
    assert!(e.contains("weighted control points"), "{e}");
}

/// A face added on a surface given by its definition ([`Assembly::swept_surface`]), as a reader
/// adds one: its bounds run counter-clockwise about the face's side, which is the definition's
/// own normal when `own`; they and the side are then taken relative to the record surface's
/// natural normal.
fn add_swept(
    asm: &mut Assembly<'_>,
    origin: u64,
    definition: &SweptSurface,
    mut bounds: Vec<Bound>,
    own: bool,
) -> R<(u32, BSurface)> {
    let (surface, reversed) = asm.swept_surface(definition, &bounds)?;
    let side = own != reversed;
    if !side {
        for b in &mut bounds {
            if let Bound::Edges(uses) = b {
                reverse(uses);
            }
        }
    }
    Ok((
        asm.add_face(origin, surface.clone(), bounds, Some(0), side)?,
        surface,
    ))
}

/// The record's volume.
fn volume(solid: &Solid) -> f64 {
    let (body, _) = solidcore_ops::Body::from_record(&solid.brep, false).unwrap();
    body.volume(1e-9).unwrap()
}

/// The 10 × 20 × 30 box with face `f` of [`FACES`] on `definition` (`own`: the definition's own
/// normal points out of the box there), and the record surface that face got.
fn box_with(f: usize, definition: &SweptSurface, own: bool) -> R<(Solid, BSurface)> {
    let mut asm = Assembly::new(1e-6, None);
    let mut vertices = Vec::new();
    for c in 0..8 {
        vertices.push(asm.add_vertex(corner(c))?);
    }
    let mut edges: HashMap<(usize, usize), u32> = HashMap::new();
    let mut faces = Vec::new();
    let mut got = None;
    for (k, (corners, u_axis, v_axis)) in FACES.into_iter().enumerate() {
        let mut uses = Vec::new();
        for n in 0..4 {
            let (i, j) = (corners[n], corners[(n + 1) % 4]);
            let key = (i.min(j), i.max(j));
            let e = match edges.get(&key) {
                Some(e) => *e,
                None => {
                    let line = BCurve::Line {
                        start: corner(key.0),
                        end: corner(key.1),
                    };
                    let (e, _) = asm.add_edge(
                        key.0 as u64 * 8 + key.1 as u64,
                        line,
                        [0.0, 1.0],
                        [vertices[key.0], vertices[key.1]],
                    )?;
                    edges.insert(key, e);
                    e
                }
            };
            uses.push((e, i == key.0));
        }
        let bounds = vec![Bound::Edges(uses)];
        if k == f {
            let (face, surface) = add_swept(&mut asm, k as u64, definition, bounds, own)?;
            got = Some(surface);
            faces.push((face, asm.faces[face as usize].forward));
        } else {
            let plane = BSurface::Plane {
                origin: corner(corners[0]),
                u_axis,
                v_axis,
            };
            faces.push((asm.add_face(k as u64, plane, bounds, Some(0), true)?, true));
        }
    }
    let solid = asm.finish(0, "box".into(), vec![faces], Kind::Solid)?;
    Ok((solid, got.ok_or("no swept face")?))
}

/// A prism over the segment of the ellipse `(10 cos t, 6 sin t)` cut off by the chord x = 5
/// (the ellipse from −60° round its parameter's origin to +60°), 5 mm tall, its curved side the
/// ellipse swept up (or down, the definition's own normal then pointing in): the side covers
/// the narrow segment only, not the rest of the ellipse, and the prism has the segment's
/// volume, the circle's segment (r = 10, 120°) scaled by 6/10 across the chord.
#[test]
fn an_ellipse_swept_across_its_parameter_origin_bounds_only_its_face() {
    let (a, b, h) = (10.0, 6.0, 5.0);
    let s = det::sin(std::f64::consts::PI / 3.0);
    for up in [true, false] {
        let mut asm = Assembly::new(1e-6, None);
        let v: Vec<u32> = [
            [5.0, -b * s, 0.0],
            [5.0, b * s, 0.0],
            [5.0, b * s, h],
            [5.0, -b * s, h],
        ]
        .into_iter()
        .map(|p| asm.add_vertex(p).unwrap())
        .collect();
        let ellipse = |z: f64| BCurve::Ellipse {
            frame: Frame {
                origin: [0.0, 0.0, z],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radii: [a, b],
        };
        let arc = [-std::f64::consts::FRAC_PI_3, std::f64::consts::FRAC_PI_3];
        let line = |p: usize, q: usize| {
            (
                BCurve::Line {
                    start: asm.point(v[p]).unwrap(),
                    end: asm.point(v[q]).unwrap(),
                },
                [v[p], v[q]],
            )
        };
        let lines = [line(1, 0), line(2, 3), line(1, 2), line(0, 3)];
        let low = asm.add_edge(0, ellipse(0.0), arc, [v[0], v[1]]).unwrap().0;
        let high = asm.add_edge(1, ellipse(h), arc, [v[3], v[2]]).unwrap().0;
        let [chord_low, chord_high, rise_plus, rise_minus] =
            lines.map(|(c, ends)| asm.add_edge(2, c, [0.0, 1.0], ends).unwrap().0);
        let plane = |o: [f64; 3], u: [f64; 3], w: [f64; 3]| BSurface::Plane {
            origin: o,
            u_axis: u,
            v_axis: w,
        };
        let bottom = asm
            .add_face(
                0,
                plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
                vec![Bound::Edges(vec![(low, false), (chord_low, false)])],
                Some(0),
                true,
            )
            .unwrap();
        let top = asm
            .add_face(
                1,
                plane([0.0, 0.0, h], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                vec![Bound::Edges(vec![(high, true), (chord_high, true)])],
                Some(0),
                true,
            )
            .unwrap();
        let flat = asm
            .add_face(
                2,
                plane([5.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
                vec![Bound::Edges(vec![
                    (chord_low, true),
                    (rise_minus, true),
                    (chord_high, false),
                    (rise_plus, false),
                ])],
                Some(0),
                true,
            )
            .unwrap();
        let sweep = SweptSurface::LinearSweep {
            profile: ellipse(0.0),
            direction: [0.0, 0.0, if up { h } else { -1.0 }],
        };
        let bounds = vec![Bound::Edges(vec![
            (low, true),
            (rise_plus, true),
            (high, false),
            (rise_minus, false),
        ])];
        let (side, surface) = add_swept(&mut asm, 3, &sweep, bounds, up).unwrap();
        assert!(
            matches!(surface, BSurface::RationalSpline { .. }),
            "{surface:?}"
        );
        let side = (side, asm.faces[side as usize].forward);
        let solid = asm
            .finish(
                0,
                "segment".into(),
                vec![vec![(bottom, true), (top, true), (flat, true), side]],
                Kind::Solid,
            )
            .unwrap();
        assert_eq!(
            (
                solid.brep.faces.len(),
                solid.brep.edges.len(),
                solid.brep.vertices.len()
            ),
            (4, 6, 4),
            "up: {up}"
        );
        let theta = 2.0 * std::f64::consts::FRAC_PI_3;
        let expected = b / a * 0.5 * a * a * (theta - det::sin(theta)) * h;
        let got = volume(&solid);
        assert!(
            (got - expected).abs() < 1e-6 * expected,
            "up: {up}: {got} vs {expected}"
        );
    }
}

/// A quarter of the cylinder of radius 10 about z, 5 tall, bounded by two arcs and two lines,
/// on the line x = 10 (in y = 0) revolved about z: a revolution whose profile reaches the
/// face's height and on which every point of the face lies, its natural normal the
/// definition's own (∂angle × ∂profile): out of the axis turning about +z, into it about −z.
#[test]
fn a_profile_revolved_through_the_entry_covers_its_face() {
    let (r, h) = (10.0, 5.0);
    for (axis, out) in [([0.0, 0.0, 1.0], true), ([0.0, 0.0, -1.0], false)] {
        let mut asm = Assembly::new(1e-6, None);
        let v: Vec<u32> = [[r, 0.0, 0.0], [0.0, r, 0.0], [0.0, r, h], [r, 0.0, h]]
            .into_iter()
            .map(|p| asm.add_vertex(p).unwrap())
            .collect();
        let arc = |z: f64| BCurve::Circle {
            frame: Frame {
                origin: [0.0, 0.0, z],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: r,
        };
        let quarter = [0.0, std::f64::consts::FRAC_PI_2];
        let low = asm.add_edge(0, arc(0.0), quarter, [v[0], v[1]]).unwrap().0;
        let high = asm.add_edge(1, arc(h), quarter, [v[3], v[2]]).unwrap().0;
        let rise = |asm: &mut Assembly<'_>, a: u32, z: u32| {
            let line = BCurve::Line {
                start: asm.point(a).unwrap(),
                end: asm.point(z).unwrap(),
            };
            asm.add_edge(2, line, [0.0, 1.0], [a, z]).unwrap().0
        };
        let (left, right) = (rise(&mut asm, v[1], v[2]), rise(&mut asm, v[0], v[3]));
        let uses = vec![(low, true), (left, true), (high, false), (right, false)];
        let profile = BCurve::Line {
            start: [r, 0.0, 0.0],
            end: [r, 0.0, 1.0],
        };
        let revolution = SweptSurface::Revolution {
            profile,
            origin: [0.0; 3],
            axis,
        };
        let (surface, reversed) = asm
            .swept_surface(&revolution, &[Bound::Edges(uses)])
            .unwrap();
        assert!(
            matches!(surface, BSurface::PlacedRevolution { forward: false, .. }) && !reversed,
            "{surface:?}"
        );
        let s = SurfaceEval::new(&surface).unwrap();
        for p in [
            [r, 0.0, 0.0],
            [0.0, r, 0.0],
            [0.0, r, h],
            [r, 0.0, h],
            [r * 0.6, r * 0.8, 0.5 * h],
        ] {
            let p = Vec3::from(p);
            let uv = s.project(p, None, 1e-9).unwrap();
            assert!(s.point(uv).unwrap().dist(p) < 1e-9, "{axis:?} {p:?}");
            let (_, du, dv) = s.derivs(uv[0], uv[1]).unwrap();
            let radial = Vec3::new(p.x, p.y, 0.0);
            assert_eq!(du.cross(dv).dot(radial) > 0.0, out, "{axis:?} {p:?}");
        }
    }
}

/// The box's top (z = 30) as a cone whose half angle is 7e-12 short of a right angle, of
/// radius 1 at the face's middle: the plane across its axis, within the tolerance over the
/// face, so the record has that plane and the box's volume. A cone that opens at 45° is a cone.
#[test]
fn a_cone_of_nearly_a_right_angle_is_its_plane_and_a_steeper_one_a_cone() {
    let frame = Frame {
        origin: [5.0, 10.0, 30.0],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    let flat = SweptSurface::Cone {
        frame: frame.clone(),
        radius: 1.0,
        half_angle: std::f64::consts::FRAC_PI_2 - 7e-12,
    };
    // Its own normal (the record cone's) points down the axis, into the box.
    let (solid, surface) = box_with(1, &flat, false).unwrap();
    assert!(matches!(surface, BSurface::Plane { .. }), "{surface:?}");
    assert!(solid.turned.is_empty(), "{:?}", solid.turned);
    assert!((volume(&solid) - 6000.0).abs() < 1e-6, "{}", volume(&solid));
    let mut asm = Assembly::new(1e-6, None);
    let corners: Vec<u32> = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]
        .into_iter()
        .map(|p| asm.add_vertex(p).unwrap())
        .collect();
    let (steep, reversed) = asm
        .swept_surface(
            &SweptSurface::Cone {
                frame,
                radius: 1.0,
                half_angle: std::f64::consts::FRAC_PI_4,
            },
            &[Bound::Vertex(corners[0])],
        )
        .unwrap();
    assert!(
        matches!(steep, BSurface::Cone { .. }) && !reversed,
        "{steep:?}"
    );
}

/// An edge on a periodic spline whose interval runs past the spline's range and across its seam
/// (a producer evaluating it modulo its period) is the same piece of curve: a degree-one square
/// on knots -1..5 is at (5, 0, 0) at parameter 4.5, a period on from 0.5.
#[test]
fn an_edge_across_a_periodic_splines_seam_keeps_its_points() {
    let square = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 0.0],
    ];
    let curve = spline_curve(1, vec![-1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0], &square, None).unwrap();
    for (interval, ends) in [
        ([3.5, 4.5], [[0.0, 5.0, 0.0], [5.0, 0.0, 0.0]]),
        ([4.25, 4.75], [[2.5, 0.0, 0.0], [7.5, 0.0, 0.0]]),
    ] {
        let (c, [t0, t1]) = periodic_edge(curve.clone(), interval).unwrap();
        let eval = crate::kernel::CurveEval::new(&c).unwrap();
        for (t, want) in [(t0, ends[0]), (t1, ends[1])] {
            let p = eval.point(t).unwrap();
            assert!(
                p.dist(Vec3::new(want[0], want[1], want[2])) < 1e-12,
                "{interval:?} at {t}: {p:?}"
            );
        }
    }
    assert!(
        periodic_edge(curve, [0.0, 4.5]).is_err(),
        "longer than one period"
    );
}

/// An edge a rounding from the seam: one a whole number of periods from it, where moving it into
/// the range by whole periods rounds (1.2 / 0.4 is 2.999…), keeps its points; one all the way
/// round whose end is a rounding past the range's end is the curve as it is.
#[test]
fn an_edge_a_rounding_from_the_seam_starts_at_the_seam() {
    let square = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 0.0],
    ];
    let curve = spline_curve(1, vec![-0.1, 0.0, 0.1, 0.2, 0.3, 0.4, 0.5], &square, None).unwrap();
    let (c, [t0, t1]) = periodic_edge(curve, [1.2, 1.25]).unwrap();
    let eval = crate::kernel::CurveEval::new(&c).unwrap();
    for (t, want) in [(t0, [0.0, 0.0, 0.0]), (t1, [5.0, 0.0, 0.0])] {
        let p = eval.point(t).unwrap();
        assert!(
            p.dist(Vec3::new(want[0], want[1], want[2])) < 1e-9,
            "at {t}: {p:?}"
        );
    } // An edge all the way round whose end the producer wrote a rounding past the range's end (a
      // closed spline from its start to its end, as one of the Prusa Core One's is): the curve as it
      // is, not a restart at its start, which no spline can be restarted at.
    let curve = spline_curve(1, vec![-0.1, 0.0, 0.1, 0.2, 0.3, 0.4, 0.5], &square, None).unwrap();
    let (c, [t0, t1]) = periodic_edge(curve.clone(), [0.0, 0.4 + 1e-16]).unwrap();
    assert_eq!(c, curve, "not restarted");
    assert_eq!([t0, t1], [0.0, 0.4]);
    // A short edge a rounding short of the range's end, ending before it: where it is, in order.
    let (c, [t0, t1]) = periodic_edge(curve.clone(), [0.4 - 1e-11, 0.4 - 5e-12]).unwrap();
    assert_eq!(c, curve, "not restarted");
    assert!(t0 < t1 && t1 <= 0.4, "{t0} {t1}");
}

/// A parabola edge is the exact spline over its interval, its ends where the parabola is at the
/// interval's ends (`f t² x + 2 f t y` from its vertex); a hyperbola's likewise.
#[test]
fn parabola_and_hyperbola_edges_lie_on_their_conics() {
    let (o, z, x) = ([1.0, 2.0, 3.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let (f, [t0, t1]) = (2.0, [-1.5, 0.5]);
    let c = parabola_curve(o, z, x, f, [t0, t1]);
    let eval = crate::kernel::CurveEval::new(&c).unwrap();
    for t in [t0, t1] {
        let want = Vec3::new(1.0 + f * t * t, 2.0 + 2.0 * f * t, 3.0);
        assert!(eval.point(t).unwrap().dist(want) < 1e-9, "parabola at {t}");
    }
    let (r, [t0, t1]) = ([3.0, 2.0], [-0.5, 1.0]);
    let c = hyperbola_curve(o, z, x, r, [t0, t1]);
    let eval = crate::kernel::CurveEval::new(&c).unwrap();
    for t in [t0, t1] {
        let want = Vec3::new(1.0 + r[0] * det::cosh(t), 2.0 + r[1] * det::sinh(t), 3.0);
        assert!(eval.point(t).unwrap().dist(want) < 1e-9, "hyperbola at {t}");
    }
}

/// An edge bounded by its vertices alone (`add_edge_on`) on a closed spline whose vertex is not
/// where the spline starts runs all the way round from that vertex: no gap at its ends. So does
/// one between two vertices at that one point.
#[test]
fn a_closed_spline_edge_starts_at_its_vertex() {
    let square = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 0.0],
    ];
    let curve = spline_curve(1, vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0], &square, None).unwrap();
    for two in [false, true] {
        let mut asm = Assembly::new(1e-6, None);
        let v = asm.add_vertex([10.0, 10.0, 0.0]).unwrap();
        let w = if two {
            asm.add_vertex([10.0, 10.0, 0.0]).unwrap()
        } else {
            v
        };
        let (e, _) = asm
            .add_edge_on(1, curve.clone(), [v, w])
            .unwrap_or_else(|m| panic!("two vertices {two}: {m}"));
        let edge = &asm.edges[e as usize];
        let eval = crate::kernel::CurveEval::new(&edge.curve).unwrap();
        for t in edge.interval {
            assert!(
                eval.point(t).unwrap().dist(Vec3::new(10.0, 10.0, 0.0)) < 1e-12,
                "two vertices {two}: at {t}"
            );
        }
        assert!(
            (edge.interval[1] - edge.interval[0] - 4.0).abs() < 1e-12,
            "two vertices {two}: the whole square, {:?}",
            edge.interval
        );
    }
}

/// A line edge bounded by its vertices alone is as long as the vertices are apart, whatever the
/// line's parameter scale: a 1 mm edge on a line 1e13 mm long between its points is taken.
#[test]
fn a_line_edges_length_does_not_depend_on_its_parameter_scale() {
    for end in [1.0, 1e13] {
        let mut asm = Assembly::new(1e-6, None);
        let (a, b) = (
            asm.add_vertex([0.0, 0.0, 0.0]).unwrap(),
            asm.add_vertex([1.0, 0.0, 0.0]).unwrap(),
        );
        let line = BCurve::Line {
            start: [0.0, 0.0, 0.0],
            end: [end, 0.0, 0.0],
        };
        assert!(asm.add_edge_on(1, line, [a, b]).is_ok(), "a line to {end}");
    }
}

/// A half cylinder of radius 1 (two rational quarter arcs along u, z along v from 0 to 1).
fn half_cylinder() -> BSurface {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let arc = [
        ([1.0, 0.0], 1.0),
        ([1.0, 1.0], w),
        ([0.0, 1.0], 1.0),
        ([-1.0, 1.0], w),
        ([-1.0, 0.0], 1.0),
    ];
    let homogeneous = arc
        .iter()
        .map(|&([x, y], w)| vec![[x * w, y * w, 0.0, w], [x * w, y * w, w, w]])
        .collect();
    BSurface::RationalSpline {
        u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        homogeneous,
    }
}

/// A bicubic patch with a single interior knot along each direction, its points off any plane.
fn bicubic() -> BSurface {
    let points = (0..5)
        .map(|i| {
            (0..5)
                .map(|j| {
                    [
                        f64::from(i),
                        f64::from(j),
                        det::sin(f64::from(i) * 0.7) + det::cos(f64::from(j) * 1.3),
                    ]
                })
                .collect()
        })
        .collect();
    let knots = vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0];
    BSurface::Spline {
        u_knots: knots.clone(),
        v_knots: knots,
        points,
    }
}

fn knot_range(s: &BSurface) -> [[f64; 2]; 2] {
    let (u, v, n, m) = match s {
        BSurface::Spline {
            u_knots,
            v_knots,
            points,
        } => (
            u_knots,
            v_knots,
            points.len(),
            points.first().map_or(0, Vec::len),
        ),
        BSurface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => (
            u_knots,
            v_knots,
            homogeneous.len(),
            homogeneous.first().map_or(0, Vec::len),
        ),
        _ => panic!("a spline"),
    };
    let (p, q) = (u.len() - n - 1, v.len() - m - 1);
    [[u[p], u[n]], [v[q], v[m]]]
}

/// `a` and `b` agree on a 21 × 21 grid of parameters over `range`: a sampled regression check
/// that a continuation left the surface as it was there, not a proof of it.
fn same_over(a: &BSurface, b: &BSurface, range: [[f64; 2]; 2]) {
    let (ea, eb) = (SurfaceEval::new(a).unwrap(), SurfaceEval::new(b).unwrap());
    for i in 0..=20 {
        for j in 0..=20 {
            let u = range[0][0] + (range[0][1] - range[0][0]) * f64::from(i) / 20.0;
            let v = range[1][0] + (range[1][1] - range[1][0]) * f64::from(j) / 20.0;
            let (p, q) = (ea.point([u, v]).unwrap(), eb.point([u, v]).unwrap());
            assert!(
                crate::vec::Vec3Geom::len(p - q) < 1e-12,
                "({u}, {v}): {p:?} against {q:?}"
            );
        }
    }
}

#[test]
fn a_patch_whose_trims_run_past_it_is_continued_to_them_unchanged_on_its_range() {
    let s = half_cylinder();
    let need = [[-0.03, 2.04], [-0.01, 1.02]];
    let longer = extend::extended(&s, need, 1e-6).expect("continued");
    let range = knot_range(&longer);
    assert!(
        range[0][0] <= -0.03 && range[0][1] >= 2.04 && range[1][0] <= -0.01 && range[1][1] >= 1.02,
        "{range:?}"
    );
    same_over(&s, &longer, [[0.0, 2.0], [0.0, 1.0]]);
    // Past the old range the rational arcs continue on the circle: still on the cylinder.
    let e = SurfaceEval::new(&longer).unwrap();
    for uv in [[-0.03, 0.5], [2.04, -0.01], [2.02, 1.02]] {
        let p = e.point(uv).unwrap();
        assert!(
            ((p.x * p.x + p.y * p.y).sqrt() - 1.0).abs() < 1e-12,
            "{uv:?}: {p:?}"
        );
    }
    // A patch with single interior knots: each end span made one segment first.
    let s = bicubic();
    let longer = extend::extended(&s, [[-0.01, 1.02], [0.0, 1.025]], 1e-6).expect("continued");
    let range = knot_range(&longer);
    assert!(
        range[0][0] <= -0.01 && range[0][1] >= 1.02 && range[1][1] >= 1.025,
        "{range:?}"
    );
    same_over(&s, &longer, [[0.0, 1.0], [0.0, 1.0]]);
}

#[test]
fn a_patch_is_not_continued_far_round_where_it_closes_or_where_its_trims_are_on_it() {
    let s = bicubic();
    // On the range: nothing to do.
    assert!(extend::extended(&s, [[0.1, 0.9], [0.0, 1.0]], 1e-6).is_none());
    // Past by more than MAX_EXTENSION of the end span (0.6 long here): refused.
    assert!(extend::extended(
        &s,
        [[0.0, 1.0 + 0.6 * extend::MAX_EXTENSION * 1.5], [0.0, 1.0]],
        1e-6
    )
    .is_none());
    // A full cylinder closes along u: a trim past that range wraps round, it is not continued.
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let ring = [
        ([1.0, 0.0], 1.0),
        ([1.0, 1.0], w),
        ([0.0, 1.0], 1.0),
        ([-1.0, 1.0], w),
        ([-1.0, 0.0], 1.0),
        ([-1.0, -1.0], w),
        ([0.0, -1.0], 1.0),
        ([1.0, -1.0], w),
        ([1.0, 0.0], 1.0),
    ];
    let homogeneous = ring
        .iter()
        .map(|&([x, y], w)| vec![[x * w, y * w, 0.0, w], [x * w, y * w, w, w]])
        .collect();
    let cylinder = BSurface::RationalSpline {
        u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        homogeneous,
    };
    assert!(extend::extended(&cylinder, [[0.0, 4.01], [0.0, 1.0]], 1e-6).is_none());
    // Along v it does not close: continued there.
    assert!(extend::extended(&cylinder, [[0.0, 4.0], [0.0, 1.01]], 1e-6).is_some());
}

#[test]
fn a_patch_continuation_keeps_its_shape_on_an_unclamped_start_and_its_limits_on_the_given_spans() {
    // A quadratic along u whose knots are not clamped at its start: its one span [0, 1] is no
    // Bézier segment as given, so it is made one before it is continued, and the patch is the
    // same on [0, 1].
    let s = BSurface::Spline {
        u_knots: vec![-2.0, -1.0, 0.0, 1.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![
            vec![[0.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            vec![[1.0, 1.0, 0.0], [1.0, 1.0, 1.0]],
            vec![[2.0, 0.0, 0.0], [2.0, 0.0, 1.0]],
        ],
    };
    let longer = extend::extended(&s, [[0.0, 1.04], [0.0, 1.0]], 1e-6).expect("continued");
    assert!(
        knot_range(&longer)[0][1] >= 1.04,
        "{:?}",
        knot_range(&longer)
    );
    same_over(&s, &longer, [[0.0, 1.0], [0.0, 1.0]]);
    // A single span [0, 1]: each end may be continued by 10% of it as given, both together; a
    // low end past that is refused whether or not the high end is continued first.
    let flat = BSurface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![
            vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
        ],
    };
    assert!(extend::extended(&flat, [[-0.099, 1.099], [0.0, 1.0]], 1e-6).is_some());
    assert!(extend::extended(&flat, [[-0.102, 1.0], [0.0, 1.0]], 1e-6).is_none());
    assert!(extend::extended(&flat, [[-0.102, 1.099], [0.0, 1.0]], 1e-6).is_none());
}

#[test]
fn a_rational_patch_whose_boundaries_share_control_points_but_not_weights_is_open() {
    // Rows 0 and 2 have the same points, (0, 0, 0) and (0, 10, 0), but weights [1, 1] and [1, 9]:
    // half way along v the first boundary is at y = 5 and the last at y = 9. The patch does not
    // close along u, so it is continued there.
    let h = |[x, y, z]: [f64; 3], w: f64| [x * w, y * w, z * w, w];
    let s = BSurface::RationalSpline {
        u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        homogeneous: vec![
            vec![h([0.0, 0.0, 0.0], 1.0), h([0.0, 10.0, 0.0], 1.0)],
            vec![h([5.0, 0.0, 5.0], 1.0), h([5.0, 10.0, 5.0], 1.0)],
            vec![h([0.0, 0.0, 0.0], 1.0), h([0.0, 10.0, 0.0], 9.0)],
        ],
    };
    let longer = extend::extended(&s, [[0.0, 1.02], [0.0, 1.0]], 1e-6)
        .expect("continued: it does not close");
    same_over(&s, &longer, [[0.0, 1.0], [0.0, 1.0]]);
}

/// A wedge of a cylinder (radius 10, height 5) from angle −δ to π/2, its curved face's bottom and
/// top arcs each two edges split at angle 0: the arcs from −δ to 0 lie wholly within the
/// tolerance past the quarter line the face's form ends on, so they have no closed form on it.
/// Their closed forms are taken on the form not cut short and put on its range: the wedge is a
/// closed solid of the sector's volume, with no kernel to make trims.
#[test]
fn an_arc_wholly_past_the_quarter_line_its_faces_form_ends_on_takes_its_closed_form() {
    let (r, h, tol) = (10.0, 5.0, 1e-3);
    let delta = 0.8 * tol / r;
    let mut asm = Assembly::new(tol, None);
    let rim = |a: f64, z: f64| [r * det::cos(a), r * det::sin(a), z];
    let half = std::f64::consts::FRAC_PI_2;
    let (cb, ct) = (
        asm.add_vertex([0.0; 3]).unwrap(),
        asm.add_vertex([0.0, 0.0, h]).unwrap(),
    );
    let mut at = |a: f64, z: f64| asm.add_vertex(rim(a, z)).unwrap();
    let (bm, b0, bq) = (at(-delta, 0.0), at(0.0, 0.0), at(half, 0.0));
    let (tm, t0, tq) = (at(-delta, h), at(0.0, h), at(half, h));
    let mut line = |o: u64, a: [f64; 3], b: [f64; 3], va: u32, vb: u32| {
        let (e, along) = asm
            .add_edge(o, BCurve::Line { start: a, end: b }, [0.0, 1.0], [va, vb])
            .unwrap();
        assert!(along);
        e
    };
    let axis = line(1, [0.0; 3], [0.0, 0.0, h], cb, ct);
    let (b_m, b_q) = (
        line(2, [0.0; 3], rim(-delta, 0.0), cb, bm),
        line(3, [0.0; 3], rim(half, 0.0), cb, bq),
    );
    let (t_m, t_q) = (
        line(4, [0.0, 0.0, h], rim(-delta, h), ct, tm),
        line(5, [0.0, 0.0, h], rim(half, h), ct, tq),
    );
    let (up_m, up_q) = (
        line(6, rim(-delta, 0.0), rim(-delta, h), bm, tm),
        line(7, rim(half, 0.0), rim(half, h), bq, tq),
    );
    let circle = |z: f64| BCurve::Circle {
        frame: Frame {
            origin: [0.0, 0.0, z],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: r,
    };
    let mut arc = |o: u64, z: f64, i: [f64; 2], v: [u32; 2]| {
        let (e, along) = asm.add_edge(o, circle(z), i, v).unwrap();
        assert!(along);
        e
    };
    let (ba, bb) = (
        arc(8, 0.0, [-delta, 0.0], [bm, b0]),
        arc(9, 0.0, [0.0, half], [b0, bq]),
    );
    let (ta, tb) = (
        arc(10, h, [-delta, 0.0], [tm, t0]),
        arc(11, h, [0.0, half], [t0, tq]),
    );
    let cylinder = BSurface::Cylinder {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: r,
    };
    let plane = |origin: [f64; 3], u_axis: [f64; 3], v_axis: [f64; 3]| BSurface::Plane {
        origin,
        u_axis,
        v_axis,
    };
    let d = [det::cos(-delta), det::sin(-delta), 0.0];
    let faces = [
        (
            cylinder,
            vec![
                (ba, true),
                (bb, true),
                (up_q, true),
                (tb, false),
                (ta, false),
                (up_m, false),
            ],
        ),
        (
            plane([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
            vec![(b_q, true), (bb, false), (ba, false), (b_m, false)],
        ),
        (
            plane([0.0, 0.0, h], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            vec![(t_m, true), (ta, true), (tb, true), (t_q, false)],
        ),
        (
            plane([0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            vec![(axis, true), (t_q, true), (up_q, false), (b_q, false)],
        ),
        (
            plane([0.0; 3], d, [0.0, 0.0, 1.0]),
            vec![(b_m, true), (up_m, true), (t_m, false), (axis, false)],
        ),
    ];
    let mut ids = Vec::new();
    for (k, (surface, uses)) in faces.into_iter().enumerate() {
        ids.push((
            asm.add_face(k as u64, surface, vec![Bound::Edges(uses)], Some(0), true)
                .unwrap(),
            true,
        ));
    }
    let solid = asm
        .finish(0, "wedge".into(), vec![ids], Kind::Solid)
        .unwrap_or_else(|e| panic!("{e}"));
    let want = 0.5 * r * r * (half + delta) * h;
    // As the assembly made it (the healer would merge the arcs shorter than the tolerance).
    let (body, _) = solidcore_ops::Body::from_record(&solid.brep, true).unwrap();
    let got = body.volume(1e-9).unwrap();
    assert!((got - want).abs() < 1e-6 * want, "{got} against {want}");
}

/// A unit cylinder of height 1 as one rational patch closed in u: four quarter arcs over u in
/// [0, 4], its seam at u = 0.
fn whole_cylinder() -> BSurface {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let ring = [
        ([1.0, 0.0], 1.0),
        ([1.0, 1.0], w),
        ([0.0, 1.0], 1.0),
        ([-1.0, 1.0], w),
        ([-1.0, 0.0], 1.0),
        ([-1.0, -1.0], w),
        ([0.0, -1.0], 1.0),
        ([1.0, -1.0], w),
        ([1.0, 0.0], 1.0),
    ];
    let homogeneous = ring
        .iter()
        .map(|&([x, y], w)| vec![[x * w, y * w, 0.0, w], [x * w, y * w, w, w]])
        .collect();
    BSurface::RationalSpline {
        u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        homogeneous,
    }
}

/// [`whole_cylinder`] of radius `r`.
fn whole_cylinder_of(r: f64) -> BSurface {
    match whole_cylinder() {
        BSurface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => {
            let homogeneous = homogeneous
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|[x, y, z, w]| [r * x, r * y, z, w])
                        .collect()
                })
                .collect();
            BSurface::RationalSpline {
                u_knots,
                v_knots,
                homogeneous,
            }
        }
        other => other,
    }
}

/// Seating a trim that lies a sliver across a closed patch's seam is edited only under an enclosed
/// bound: the unit cylinder's trim 2e-3 across its seam (a period of 4) moves its surface by about
/// 2.83e-3 mm, which the bound holds and is accepted against 5e-2; the cylinder 50 times wider moves
/// 50 times as far over the same sliver (0.14 mm), its partials make the bound past 5e-2, and the
/// trim is declined; so is a trim past the sliver, one not finite, a weight that is not positive
/// and a surface that is not a spline.
#[test]
fn a_trim_is_seated_only_under_an_enclosed_bound_within_the_tolerance() {
    let trim = |x: f64| Curve2::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![[x, 0.1], [x, 0.9]],
    };
    let shift = |surface: &BSurface, pcurve: &Curve2, which: Option<bool>| {
        let eval = SurfaceEval::new(surface).unwrap();
        let dom = eval.domain();
        let (Some(period), Some((lo, hi))) = (dom.period[0], dom.range[0]) else {
            panic!("{dom:?}")
        };
        assert_eq!((period, lo, hi), (4.0, 0.0, 4.0));
        seating_shift(&eval, 0, [lo, hi], period, pcurve, which, 0.0)
    };
    // The move of the surface for 2e-3 of u at the seam: a quarter turn is one unit of u, and the
    // rational arc runs sqrt(2) per unit of u at its ends (a bit over 1.4), so 2.83e-3 mm.
    let moved = 2e-3 * 1.4;
    let narrow = shift(&whole_cylinder(), &trim(-2e-3), None).expect("a bound");
    assert!(narrow >= moved && narrow < 5e-2, "{narrow}");
    // The same from the other side of the line, and with only the end that moves counted.
    assert!(shift(&whole_cylinder(), &trim(2e-3), None).is_some_and(|s| s >= moved && s < 5e-2));
    assert!(
        shift(&whole_cylinder(), &trim(-2e-3), Some(true)).is_some_and(|s| s >= moved && s < 5e-2)
    );
    let wide = shift(&whole_cylinder_of(50.0), &trim(-2e-3), None).expect("a bound");
    assert!(wide >= 50.0 * moved && wide > 5e-2, "{wide}");
    // A trim past the sliver (4e-3), or not finite, is not bounded.
    assert!(shift(&whole_cylinder(), &trim(-5e-3), None).is_none());
    assert!(shift(&whole_cylinder(), &trim(f64::NAN), None).is_none());
    let rational = Curve2::RationalSpline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        homogeneous: vec![[-2e-3, 0.1, 1.0], [-2e-3, -0.9, -1.0]],
    };
    assert!(shift(&whole_cylinder(), &rational, None).is_none());
    // A surface that is not a spline is not decided: its trim stays where it is.
    let plane = BSurface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let eval = SurfaceEval::new(&plane).unwrap();
    assert!(seating_shift(&eval, 0, [0.0, 4.0], 4.0, &trim(-2e-3), None, 0.0).is_none());
}

/// A closed patch started elsewhere is the same surface: from its new start to the old seam at
/// the same parameters, and past the old seam one period on. Its seam moves inside a span or onto
/// a knot; a patch that does not close, or a start outside its range, is refused.
#[test]
fn a_closed_patch_started_elsewhere_is_the_same_surface_a_period_on() {
    let s = whole_cylinder();
    for (d, at) in [(0, 1.5), (0, 2.0), (0, 3.25)] {
        let moved = reseam::reseamed(&s, d, at).expect("started elsewhere");
        let range = knot_range(&moved);
        assert!(
            (range[0][0] - at).abs() < 1e-15 && (range[0][1] - (at + 4.0)).abs() < 1e-15,
            "{range:?}"
        );
        assert_eq!(range[1], [0.0, 1.0]);
        let (old, new) = (
            SurfaceEval::new(&s).unwrap(),
            SurfaceEval::new(&moved).unwrap(),
        );
        for i in 0..=40 {
            let u = at + 4.0 * f64::from(i) / 40.0;
            for v in [0.0, 0.3, 1.0] {
                let back = if u > 4.0 { u - 4.0 } else { u };
                let (p, q) = (new.point([u, v]).unwrap(), old.point([back, v]).unwrap());
                assert!(
                    crate::vec::Vec3Geom::len(p - q) < 1e-12,
                    "at {at}, ({u}, {v}): {p:?} against {q:?}"
                );
            }
        }
    }
    // Along v the cylinder does not close; its start, or a parameter past its range, is no seam.
    assert!(reseam::reseamed(&s, 1, 0.5).is_none());
    assert!(reseam::reseamed(&s, 0, 0.0).is_none());
    assert!(reseam::reseamed(&s, 0, 4.5).is_none());
    assert!(reseam::reseamed(&half_cylinder(), 0, 1.0).is_none());
}

/// A closed patch whose two ends a file writes a rounding apart, which the evaluator takes as
/// closed, is started elsewhere too, its ends their mean; ends farther apart than that are no
/// seam (#38249).
#[test]
fn a_patch_whose_ends_are_a_rounding_apart_is_started_elsewhere() {
    let apart = |gap: f64| {
        let mut s = whole_cylinder();
        let BSurface::RationalSpline { homogeneous, .. } = &mut s else {
            panic!("a rational cylinder")
        };
        for p in homogeneous.last_mut().unwrap() {
            p[1] += gap;
        }
        s
    };
    let s = apart(1e-14);
    assert!(SurfaceEval::new(&s).unwrap().domain().period[0].is_some());
    let moved = reseam::reseamed(&s, 0, 1.5).expect("started elsewhere");
    let (old, new) = (
        SurfaceEval::new(&whole_cylinder()).unwrap(),
        SurfaceEval::new(&moved).unwrap(),
    );
    assert!(new.domain().period[0].is_some());
    for i in 0..=40 {
        let u = 1.5 + 4.0 * f64::from(i) / 40.0;
        let back = if u > 4.0 { u - 4.0 } else { u };
        let (p, q) = (
            new.point([u, 0.3]).unwrap(),
            old.point([back, 0.3]).unwrap(),
        );
        assert!(
            crate::vec::Vec3Geom::len(p - q) < 1e-12,
            "{u}: {p:?} against {q:?}"
        );
    }
    assert!(reseam::reseamed(&apart(1e-3), 0, 1.5).is_none());
}

/// A start a rounding off an interior knot is that knot: no second knot is raised beside it.
#[test]
fn a_patch_started_a_rounding_off_a_knot_starts_on_it() {
    let s = whole_cylinder();
    let on = reseam::reseamed(&s, 0, 2.0).expect("started on the knot");
    for at in [2.0 - 4e-16, 2.0 + 4e-16] {
        let near = reseam::reseamed(&s, 0, at).expect("started by the knot");
        assert_eq!(knot_range(&near), knot_range(&on), "{at}");
        assert_eq!(format!("{near:?}"), format!("{on:?}"), "{at}");
    }
}

/// The seam goes in the middle of the widest gap a face's boundary leaves round the closed
/// direction, the gap across the old seam counted; none where that gap already holds the seam.
#[test]
fn a_seam_is_moved_into_the_widest_gap_round_the_face() {
    // A face across the seam at 0 (of [0, 4]): from 3.6 round to 0.4, the gap 0.4 to 3.6.
    assert_eq!(
        reseam::gap_middle_of(
            &[
                [3.6, 3.6],
                [3.8, 3.8],
                [4.0, 4.0],
                [0.0, 0.0],
                [0.2, 0.2],
                [0.4, 0.4],
                [-0.1, -0.1]
            ],
            [0.0, 4.0]
        ),
        Some(2.0)
    );
    // Values a period off are taken round it.
    assert_eq!(
        reseam::gap_middle_of(&[[7.6, 7.6], [4.4, 4.4]], [0.0, 4.0]),
        Some(2.0)
    );
    // A face away from the seam: the widest gap is across it, so the seam stays.
    assert_eq!(
        reseam::gap_middle_of(&[[1.0, 1.0], [2.0, 2.0], [3.0, 3.0]], [0.0, 4.0]),
        None
    );
    assert_eq!(reseam::gap_middle_of(&[], [0.0, 4.0]), None);
    // Pcurves are taken by their control hulls, which enclose them: one whose ends lie at 0.4
    // and 3.6 but whose hull reaches 2.2 between them leaves no gap round 2, and the seam goes in
    // the gap no hull reaches into. A hull across the seam counts on both sides of it.
    let near = |x: Option<f64>, y: f64| x.is_some_and(|x| (x - y).abs() < 1e-12);
    assert!(near(
        reseam::gap_middle_of(&[[0.0, 0.4], [0.4, 2.2], [3.6, 4.0]], [0.0, 4.0]),
        2.9
    ));
    assert!(near(
        reseam::gap_middle_of(&[[3.6, 4.4], [1.0, 1.5]], [0.0, 4.0]),
        2.55
    ));
    // Hulls that cover the whole period leave no gap.
    assert_eq!(reseam::gap_middle_of(&[[0.5, 4.5]], [0.0, 4.0]), None);
    assert_eq!(
        reseam::gap_middle_of(&[[0.0, 2.1], [2.0, 4.0]], [0.0, 4.0]),
        None
    );
}

/// A face on a plane whose pcurves the kernel makes is trimmed within its own boundary's box,
/// a quarter wider on every side (at least ten times the tolerance): a plane bounds nothing.
#[test]
fn a_plane_faces_trims_are_made_within_its_boundarys_box() {
    let plane = BSurface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    assert_eq!(
        bounded_by(&plane, [[0.0, 10.0], [-2.0, 2.0]], 1e-3),
        Some([[-2.5, 12.5], [-3.0, 3.0]])
    );
    // A boundary of no width along a direction is still given room.
    assert_eq!(
        bounded_by(&plane, [[1.0, 1.0], [0.0, 4.0]], 1e-3),
        Some([[0.99, 1.01], [-1.0, 5.0]])
    );
    assert_eq!(
        bounded_by(&plane, [[0.0, f64::INFINITY], [0.0, 1.0]], 1e-3),
        None
    );
    assert_eq!(bounded_by(&plane, [[1.0, 0.0], [0.0, 1.0]], 1e-3), None);
}

/// A record whose geometry disagrees on a face names the file's face too, so a reader can read
/// the solid again without it; one that disagrees on an edge alone names no face.
#[test]
fn a_disagreement_on_a_face_names_the_files_face() {
    use solidcore_ops::record_check::{Mismatch, Problem, Record};
    let origins = [7, 41, 9];
    let on = |record: Record| Mismatch {
        record,
        problem: Problem::Unevaluable("a test".into()),
    };
    let m = disagreement(&on(Record::Loop { face: 1, r#loop: 0 }), &origins);
    assert!(m.ends_with(": face #41"), "{m}");
    assert_eq!(crate::topology::named_face(&m), Some(41));
    let m = disagreement(
        &on(Record::Use {
            face: 2,
            r#loop: 0,
            position: 3,
        }),
        &origins,
    );
    assert_eq!(crate::topology::named_face(&m), Some(9), "{m}");
    let m = disagreement(&on(Record::Edge(1)), &origins);
    assert_eq!(crate::topology::named_face(&m), None, "{m}");
    // A face past the origins (no file face known) names none.
    assert_eq!(
        crate::topology::named_face(&disagreement(&on(Record::Face(5)), &origins)),
        None
    );
}

/// The box with the bottom face and the y = 0 face meeting across a sliver: the bottom face's
/// edge from corner 0 to corner 1, the side's from corners 0 and 1 raised by `width`, and a face
/// of the y = 0 plane between them, bounded by the two and the short edges joining their ends
/// (which the x = 0 and x = 10 faces use too).
fn box_with_sliver(width: f64) -> R<Solid> {
    box_with_slivers(width, None)
}

/// [`box_with_sliver`], and where `top` is given a second sliver of that width at the opposite
/// edge: between the top face's edge from corner 6 to corner 7 and the y = 20 face's from
/// corners 6 and 7 lowered by `top`.
fn box_with_slivers(width: f64, top: Option<f64>) -> R<Solid> {
    let tol = 1e-6;
    let mut asm = Assembly::new(tol, None);
    let raised = |c: usize| {
        let mut p = corner(c);
        p[2] += width;
        p
    };
    let lowered = |c: usize| {
        let mut p = corner(c);
        p[2] -= top.unwrap_or(0.0);
        p
    };
    // Corners 0..8, then corner 0 and 1 raised (8 and 9), and with a second sliver corners 6 and
    // 7 lowered (10 and 11).
    let mut vertices = Vec::new();
    for c in 0..8 {
        vertices.push(asm.add_vertex(corner(c))?);
    }
    vertices.push(asm.add_vertex(raised(0))?);
    vertices.push(asm.add_vertex(raised(1))?);
    if top.is_some() {
        vertices.push(asm.add_vertex(lowered(6))?);
        vertices.push(asm.add_vertex(lowered(7))?);
    }
    let point = |v: usize| match v {
        0..8 => corner(v),
        8 | 9 => raised(v - 8),
        _ => lowered(v - 4),
    };
    let mut edges: HashMap<(usize, usize), u32> = HashMap::new();
    let mut edge = |asm: &mut Assembly<'_>, a: usize, z: usize| -> R<(u32, bool)> {
        let key = (a.min(z), a.max(z));
        let e = match edges.get(&key) {
            Some(e) => *e,
            None => {
                let line = BCurve::Line {
                    start: point(key.0),
                    end: point(key.1),
                };
                let (e, _) = asm.add_edge(
                    key.0 as u64 * 16 + key.1 as u64,
                    line,
                    [0.0, 1.0],
                    [vertices[key.0], vertices[key.1]],
                )?;
                edges.insert(key, e);
                e
            }
        };
        Ok((e, a < z))
    };
    // Each face's corners counter-clockwise about its outward normal, and its plane's axes.
    let mut faces: Vec<(Vec<usize>, [f64; 3], [f64; 3])> = vec![
        (vec![0, 2, 3, 1], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        (vec![4, 5, 7, 6], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        (vec![8, 9, 5, 4], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        (vec![2, 6, 7, 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        (vec![8, 4, 6, 2, 0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        (vec![1, 3, 7, 5, 9], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        // The sliver.
        (vec![0, 1, 9, 8], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
    ];
    if top.is_some() {
        faces[3].0 = vec![2, 10, 11, 3];
        faces[4].0 = vec![8, 4, 6, 10, 2, 0];
        faces[5].0 = vec![1, 3, 11, 7, 5, 9];
        // The second sliver.
        faces.push((vec![11, 10, 6, 7], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]));
    }
    let mut shell = Vec::new();
    for (f, (corners, u_axis, v_axis)) in faces.into_iter().enumerate() {
        let mut uses = Vec::new();
        for k in 0..corners.len() {
            uses.push(edge(
                &mut asm,
                corners[k],
                corners[(k + 1) % corners.len()],
            )?);
        }
        let plane = BSurface::Plane {
            origin: point(corners[0]),
            u_axis,
            v_axis,
        };
        shell.push((
            asm.add_face(f as u64, plane, vec![Bound::Edges(uses)], Some(0), true)?,
            true,
        ));
    }
    asm.finish(0, "box".into(), vec![shell], Kind::Solid)
}

/// A face narrower than the tolerance between two faces, of no area (its pcurves meet), is left
/// out, its two long sides made one edge and its short ones' vertices one, so the faces either
/// side meet: the box is the box. One narrower than the tolerance that reads is kept, as is one
/// ten tolerances wide.
#[test]
fn a_face_narrower_than_the_tolerance_that_cannot_be_read_is_left_out_its_sides_made_one() {
    let solid = box_with_sliver(0.0).unwrap();
    let brep = &solid.brep;
    assert_eq!(
        (brep.faces.len(), brep.edges.len(), brep.vertices.len()),
        (6, 12, 8),
        "{:?}",
        solid.notes
    );
    assert!(!solid.sheet);
    for e in &brep.edges {
        assert_eq!(e.uses.len(), 2, "every edge bounds two faces");
    }
    assert!(!solid.face_origin.contains(&6), "{:?}", solid.face_origin);
    assert!(
        solid
            .notes
            .iter()
            .any(|n| n.contains("1 faces narrower than")),
        "{:?}",
        solid.notes
    );
    assert!((volume(&solid) - 6000.0).abs() < 1e-3, "{}", volume(&solid));

    for width in [1e-7, 1e-5] {
        let kept = box_with_sliver(width).unwrap();
        assert_eq!(
            (
                kept.brep.faces.len(),
                kept.brep.edges.len(),
                kept.brep.vertices.len()
            ),
            (7, 15, 10),
            "{width}"
        );
        assert!(
            !kept.notes.iter().any(|n| n.contains("narrower than")),
            "{:?}",
            kept.notes
        );
    }

    // Both in one body: the sliver that cannot be read is left out, the one that reads is kept.
    // Which is left out is decided by each face's own refusal, not by the body's.
    let both = box_with_slivers(0.0, Some(1e-7)).unwrap();
    assert_eq!(both.brep.faces.len(), 7, "{:?}", both.notes);
    assert!(
        !both.face_origin.contains(&6) && both.face_origin.contains(&7),
        "{:?}",
        both.face_origin
    );
    assert!(
        both.notes
            .iter()
            .any(|n| n.contains("1 faces narrower than")),
        "{:?}",
        both.notes
    );
}

/// The box with its corner 0 cut off by a triangle of side `size` (mm) between the ends of the three
/// edges there: corner 0 is three vertices, 8 on the edge along x, 9 along y and 10 along z, and
/// the box's three faces at the corner each meet the triangle along one edge.
fn box_with_a_corner_cut(size: f64) -> R<Solid> {
    let mut asm = Assembly::new(1e-6, None);
    let point = |v: usize| {
        let mut p = corner(0);
        match v {
            0..8 => return corner(v),
            8 => p[0] += size,
            9 => p[1] += size,
            _ => p[2] += size,
        }
        p
    };
    let mut vertices = Vec::new();
    for v in 0..11 {
        vertices.push(asm.add_vertex(point(v))?);
    }
    let mut edges: HashMap<(usize, usize), u32> = HashMap::new();
    let mut edge = |asm: &mut Assembly<'_>, a: usize, z: usize| -> R<(u32, bool)> {
        let key = (a.min(z), a.max(z));
        let e = match edges.get(&key) {
            Some(e) => *e,
            None => {
                let line = BCurve::Line {
                    start: point(key.0),
                    end: point(key.1),
                };
                let (e, _) = asm.add_edge(
                    key.0 as u64 * 16 + key.1 as u64,
                    line,
                    [0.0, 1.0],
                    [vertices[key.0], vertices[key.1]],
                )?;
                edges.insert(key, e);
                e
            }
        };
        Ok((e, a < z))
    };
    // The triangle's plane faces out of the corner: x + y + z = const, its axes at right angles
    // with their cross product (-1, -1, -1) / sqrt 3.
    let (s6, s2) = (6f64.sqrt(), 2f64.sqrt());
    let (u, v) = ([1.0 / s6, 1.0 / s6, -2.0 / s6], [1.0 / s2, -1.0 / s2, 0.0]);
    // Each face's corners counter-clockwise about its outward normal, and its plane's axes.
    let faces: Vec<(Vec<usize>, [f64; 3], [f64; 3])> = vec![
        (vec![8, 9, 2, 3, 1], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        (vec![4, 5, 7, 6], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        (vec![8, 1, 5, 4, 10], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        (vec![2, 6, 7, 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        (vec![10, 4, 6, 2, 9], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        (vec![1, 3, 7, 5], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        // The triangle, last: file face #6.
        (vec![9, 8, 10], u, v),
    ];
    let mut shell = Vec::new();
    for (f, (corners, u_axis, v_axis)) in faces.into_iter().enumerate() {
        let mut uses = Vec::new();
        for k in 0..corners.len() {
            uses.push(edge(
                &mut asm,
                corners[k],
                corners[(k + 1) % corners.len()],
            )?);
        }
        let plane = BSurface::Plane {
            origin: point(corners[0]),
            u_axis,
            v_axis,
        };
        shell.push((
            asm.add_face(f as u64, plane, vec![Bound::Edges(uses)], Some(0), true)?,
            true,
        ));
    }
    asm.finish(0, "box".into(), vec![shell], Kind::Solid)
}

/// The box with a face of no size on its edge from corner 0 to corner 1: vertices 8 and 9 lie on
/// that edge 0.1 and 0.2 µm from corner 0, the bottom face runs from corner 1 to 9 and on to 0,
/// the y = 0 face from 0 to 8, 9 and on to 1, and the face between, on the bottom's plane, runs
/// from 0 to 9, back to 8 and to 0: three edges no longer than the tolerance, none of them a line
/// of one point, round a loop that encloses no (u, v) area.
fn box_with_a_dot() -> R<Solid> {
    let mut asm = Assembly::new(1e-6, None);
    let point = |v: usize| match v {
        0..8 => corner(v),
        8 => [1e-7, 0.0, 0.0],
        _ => [2e-7, 0.0, 0.0],
    };
    let mut vertices = Vec::new();
    for v in 0..10 {
        vertices.push(asm.add_vertex(point(v))?);
    }
    let mut edges: HashMap<(usize, usize), u32> = HashMap::new();
    let mut edge = |asm: &mut Assembly<'_>, a: usize, z: usize| -> R<(u32, bool)> {
        let key = (a.min(z), a.max(z));
        let e = match edges.get(&key) {
            Some(e) => *e,
            None => {
                let line = BCurve::Line {
                    start: point(key.0),
                    end: point(key.1),
                };
                let (e, _) = asm.add_edge(
                    key.0 as u64 * 16 + key.1 as u64,
                    line,
                    [0.0, 1.0],
                    [vertices[key.0], vertices[key.1]],
                )?;
                edges.insert(key, e);
                e
            }
        };
        Ok((e, a < z))
    };
    // Each face's corners counter-clockwise about its outward normal, and its plane's axes.
    let faces: Vec<(Vec<usize>, [f64; 3], [f64; 3])> = vec![
        (vec![0, 2, 3, 1, 9], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        (vec![4, 5, 7, 6], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        (vec![0, 8, 9, 1, 5, 4], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        (vec![2, 6, 7, 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        (vec![0, 4, 6, 2], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        (vec![1, 3, 7, 5], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        // The face of no size, last: file face #6.
        (vec![0, 9, 8], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    let mut shell = Vec::new();
    for (f, (corners, u_axis, v_axis)) in faces.into_iter().enumerate() {
        let mut uses = Vec::new();
        for k in 0..corners.len() {
            uses.push(edge(
                &mut asm,
                corners[k],
                corners[(k + 1) % corners.len()],
            )?);
        }
        let plane = BSurface::Plane {
            origin: point(corners[0]),
            u_axis,
            v_axis,
        };
        shell.push((
            asm.add_face(f as u64, plane, vec![Bound::Edges(uses)], Some(0), true)?,
            true,
        ));
    }
    asm.finish(0, "box".into(), vec![shell], Kind::Solid)
}

/// A face of no size between its neighbours (three edges of 0.1 and 0.2 µm along one line, a loop
/// of no area in its own parameters: the read refuses it for that and names it) is left out, its
/// vertices made one, so the faces beside it meet where it was: the box is the box, and the note
/// names the face. One a micrometre wide is a face the part has, and stays. A face whose edges
/// are lines of one point is not reached: the faces beside it are refused first, their pcurves
/// refusing those lines, and the body with them, as before.
#[test]
fn a_face_of_no_size_that_cannot_be_read_is_left_out_and_named() {
    let solid = box_with_a_dot().unwrap();
    let brep = &solid.brep;
    assert_eq!(
        (brep.faces.len(), brep.edges.len(), brep.vertices.len()),
        (6, 12, 8),
        "{:?}",
        solid.notes
    );
    assert!(!solid.sheet);
    for e in &brep.edges {
        assert_eq!(e.uses.len(), 2, "every edge bounds two faces");
    }
    assert!(!solid.face_origin.contains(&6), "{:?}", solid.face_origin);
    assert!(
        solid
            .notes
            .iter()
            .any(|n| n.contains("1 faces narrower than") && n.contains("face #6")),
        "{:?}",
        solid.notes
    );
    assert!((volume(&solid) - 6000.0).abs() < 1e-3, "{}", volume(&solid));

    let kept = box_with_a_corner_cut(1e-3).unwrap();
    assert_eq!(
        (
            kept.brep.faces.len(),
            kept.brep.edges.len(),
            kept.brep.vertices.len()
        ),
        (7, 15, 10)
    );
    assert!(
        !kept.notes.iter().any(|n| n.contains("narrower than")),
        "{:?}",
        kept.notes
    );

    let refused = box_with_a_corner_cut(0.0).unwrap_err();
    assert!(refused.contains("collapsed line"), "{refused}");
}

/// The box whose bottom face's edges 0 to 1 and 1 to 3 (an L along y = 0 and x = 10) have a face of
/// no width beside them: vertex 8 lies on the edge from 0 to 1 and 9 on the one from 1 to 3, each
/// 0.1 µm from the end of the L, the y = 0 face runs from 0 to 8 and on to 1 and the x = 10 face
/// from 1 to 9 and on to 3, and the face between is the L out and back along those lines, two
/// pairs of long edges 0.1 µm apart at most ((0, 1) with (1, 8), (1, 3) with (1, 9)) and two
/// edges of 0.1 µm ((0, 8), (3, 9)), none a line of one point, round a loop of no (u, v) area.
fn box_with_an_l_sliver() -> R<Solid> {
    let mut asm = Assembly::new(1e-6, None);
    let point = |v: usize| match v {
        0..8 => corner(v),
        8 => [1e-7, 0.0, 0.0],
        _ => [10.0, 20.0 - 1e-7, 0.0],
    };
    let mut vertices = Vec::new();
    for v in 0..10 {
        vertices.push(asm.add_vertex(point(v))?);
    }
    let mut edges: HashMap<(usize, usize), u32> = HashMap::new();
    let mut edge = |asm: &mut Assembly<'_>, a: usize, z: usize| -> R<(u32, bool)> {
        let key = (a.min(z), a.max(z));
        let e = match edges.get(&key) {
            Some(e) => *e,
            None => {
                let line = BCurve::Line {
                    start: point(key.0),
                    end: point(key.1),
                };
                let (e, _) = asm.add_edge(
                    key.0 as u64 * 16 + key.1 as u64,
                    line,
                    [0.0, 1.0],
                    [vertices[key.0], vertices[key.1]],
                )?;
                edges.insert(key, e);
                e
            }
        };
        Ok((e, a < z))
    };
    let faces: Vec<(Vec<usize>, [f64; 3], [f64; 3])> = vec![
        (vec![0, 2, 3, 1], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        (vec![4, 5, 7, 6], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        (vec![0, 8, 1, 5, 4], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        (vec![2, 6, 7, 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        (vec![0, 4, 6, 2], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        (vec![1, 9, 3, 7, 5], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        // The face of no width, last: file face #6.
        (vec![0, 1, 3, 9, 1, 8], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    let mut shell = Vec::new();
    for (f, (corners, u_axis, v_axis)) in faces.into_iter().enumerate() {
        let mut uses = Vec::new();
        for k in 0..corners.len() {
            uses.push(edge(
                &mut asm,
                corners[k],
                corners[(k + 1) % corners.len()],
            )?);
        }
        let plane = BSurface::Plane {
            origin: point(corners[0]),
            u_axis,
            v_axis,
        };
        shell.push((
            asm.add_face(f as u64, plane, vec![Bound::Edges(uses)], Some(0), true)?,
            true,
        ));
    }
    asm.finish(0, "box".into(), vec![shell], Kind::Solid)
}

/// A face of two pairs of coincident long edges and no width (an L out and back) that cannot be
/// read is left out, each pair made one edge, so the faces beside it meet along the L: the box is
/// the box, and the note names the face.
#[test]
fn a_face_of_two_pairs_of_coincident_edges_that_cannot_be_read_is_left_out_and_named() {
    let solid = box_with_an_l_sliver().unwrap();
    let brep = &solid.brep;
    assert_eq!(
        (brep.faces.len(), brep.edges.len(), brep.vertices.len()),
        (6, 12, 8),
        "{:?}",
        solid.notes
    );
    assert!(!solid.sheet);
    for e in &brep.edges {
        assert_eq!(e.uses.len(), 2, "every edge bounds two faces");
    }
    assert!(!solid.face_origin.contains(&6), "{:?}", solid.face_origin);
    assert!(
        solid
            .notes
            .iter()
            .any(|n| n.contains("1 faces narrower than") && n.contains("face #6")),
        "{:?}",
        solid.notes
    );
    assert!((volume(&solid) - 6000.0).abs() < 1e-3, "{}", volume(&solid));
}

/// A face that runs twice the same way round one triangle on twin edges is not a sliver, though
/// its long edges pair up, are each used by one other face and coincide: the two of a pair run the
/// same way round its loop, not opposite ways, so it is no line out and back.
#[test]
fn a_face_that_runs_twice_the_same_way_round_a_triangle_is_not_a_sliver() {
    let mut asm = Assembly::new(1e-6, None);
    let pts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let mut vertices = Vec::new();
    for p in pts {
        vertices.push(asm.add_vertex(p).unwrap());
    }
    // Two edges to each side of the triangle (a twin), the side k from corner k to corner k + 1.
    let mut sides = [[0u32; 3]; 2];
    for (twin, row) in sides.iter_mut().enumerate() {
        for (k, slot) in row.iter_mut().enumerate() {
            let (a, z) = (k, (k + 1) % 3);
            let line = BCurve::Line {
                start: pts[a],
                end: pts[z],
            };
            *slot = asm
                .add_edge(
                    (twin * 3 + k) as u64,
                    line,
                    [0.0, 1.0],
                    [vertices[a], vertices[z]],
                )
                .unwrap()
                .0;
        }
    }
    let up = BSurface::Plane {
        origin: pts[0],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let down = BSurface::Plane {
        origin: pts[0],
        u_axis: [0.0, 1.0, 0.0],
        v_axis: [1.0, 0.0, 0.0],
    };
    // The face: the triangle twice round, each time on the other twin's edges.
    let twice: Vec<(u32, bool)> = sides
        .iter()
        .flat_map(|row| row.iter().map(|e| (*e, true)))
        .collect();
    asm.add_face(0, up, vec![Bound::Edges(twice)], Some(0), true)
        .unwrap();
    // Each twin's triangle once the other way round, each edge so used by one other face.
    for (twin, row) in sides.iter().enumerate() {
        let back: Vec<(u32, bool)> = row.iter().rev().map(|e| (*e, false)).collect();
        asm.add_face(
            1 + twin as u64,
            down.clone(),
            vec![Bound::Edges(back)],
            Some(0),
            true,
        )
        .unwrap();
    }
    assert!(!asm.has_slivers().unwrap());
}

/// A degree-1 spline whose control polygon runs out 1 mm and back within the first 1/64 of its
/// span, and then stays at its start: every one of the 33 evenly spaced points lies at the start,
/// so a path summed between them is 0 long, but the curve's own length is 1 + 1 = 2 mm. Its
/// length is enclosed as 2 mm, not summed, so it is not a short edge of a sliver.
#[test]
fn a_splines_excursion_between_samples_is_not_a_short_edge() {
    let tol = 0.01;
    let mut asm = Assembly::new(tol, None);
    let (a, b) = (
        asm.add_vertex([0.0, 0.0, 0.0]).unwrap(),
        asm.add_vertex([0.0, 0.0, 0.0]).unwrap(),
    );
    let points = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
    ];
    let knots = vec![0.0, 0.0, 1.0 / 128.0, 1.0 / 64.0, 1.0, 1.0];
    let curve = spline_curve(1, knots, &points, None).unwrap();
    let (e, _) = asm.add_edge(1, curve, [0.0, 1.0], [a, b]).unwrap();
    let eval = crate::kernel::CurveEval::new(&asm.edges[e as usize].curve).unwrap();
    for k in 0..=32 {
        let p = eval.point(f64::from(k) / 32.0).unwrap();
        assert!(
            p.dist(Vec3::from([0.0, 0.0, 0.0])) < 1e-9,
            "sample {k} is at {p:?}"
        );
    }
    assert!(
        !asm.edge_length_within(e, tol).unwrap(),
        "the 2 mm excursion is past {tol} mm"
    );
}

/// A straight long edge from 0 to 10 mm, and a long edge that follows it except for a 1 mm
/// excursion within the first 1/64 of its span: every sample of the second lies on the first, so
/// a separation measured at samples is 0, but the curves are 1 mm apart. The two are not proved
/// within the tolerance, either way round, so the sliver is not collapsed.
#[test]
fn a_splines_excursion_between_samples_is_not_within_the_long_edges_tolerance() {
    let tol = 0.01;
    let mut asm = Assembly::new(tol, None);
    let (a, b) = (
        asm.add_vertex([0.0, 0.0, 0.0]).unwrap(),
        asm.add_vertex([10.0, 0.0, 0.0]).unwrap(),
    );
    let line = BCurve::Line {
        start: [0.0, 0.0, 0.0],
        end: [10.0, 0.0, 0.0],
    };
    let (straight, _) = asm.add_edge(1, line, [0.0, 1.0], [a, b]).unwrap();
    let points = [
        [0.0, 0.0, 0.0],
        [0.01, 1.0, 0.0],
        [0.02, 0.0, 0.0],
        [10.0, 0.0, 0.0],
    ];
    let knots = vec![0.0, 0.0, 1.0 / 128.0, 1.0 / 64.0, 1.0, 1.0];
    let curve = spline_curve(1, knots, &points, None).unwrap();
    let (excursion, _) = asm.add_edge(2, curve, [0.0, 1.0], [a, b]).unwrap();
    let eval = crate::kernel::CurveEval::new(&asm.edges[excursion as usize].curve).unwrap();
    for k in 1..32 {
        let p = eval.point(f64::from(k) / 32.0).unwrap();
        assert!(
            p.y.abs() < 1e-9 && p.z.abs() < 1e-9,
            "sample {k} of the excursion is at {p:?}"
        );
    }
    assert!(
        asm.edges_together(excursion, straight, tol)
            .unwrap()
            .is_none(),
        "the 1 mm excursion is past {tol} mm"
    );
    assert!(
        asm.edges_together(straight, excursion, tol)
            .unwrap()
            .is_none(),
        "the enclosure holds both ways"
    );
}

/// A side of a spline face 5 µm long that the file made one vertex, at its middle: a vertex
/// whose tolerance takes in the whole side is raised to reach along it from its end, where the
/// record check measures it; one whose tolerance does not take it in is left as it is.
#[test]
fn a_side_within_its_vertexs_tolerance_is_reached_from_its_end() {
    let points = vec![
        vec![[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        vec![[0.005, 0.0, 0.0], [0.005, 10.0, 0.0]],
    ];
    let strip = BSurface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points,
    };
    let eval = SurfaceEval::new(&strip).unwrap();
    let vertex = Vec3::from([0.0025, 0.0, 0.0]);
    let r = side_reach(&eval, [0.0, 0.0], 0, [0.0, 1.0], vertex, 0.003)
        .expect("the side lies within the vertex's tolerance");
    assert!((0.005..=0.0051).contains(&r), "{r}");
    assert!(eval.pole_within([0.0, 0.0], r).unwrap()[0]);
    assert_eq!(
        side_reach(&eval, [0.0, 0.0], 0, [0.0, 1.0], vertex, 0.002),
        None
    );
    // Along v the side is 10 mm long, past any vertex.
    assert_eq!(
        side_reach(&eval, [0.0, 0.0], 1, [0.0, 1.0], vertex, 0.003),
        None
    );
}

/// Two unit cubes meeting along the line x = y = 1, the line written as two edges on its two
/// vertices; `crossed`, each edge pairs a face of one cube with a face of the other (as a file
/// may write a heatsink's touching fins), else each cube's two faces there.
fn cubes_on_one_line(crossed: bool) -> R<Solid> {
    let mut asm = Assembly::new(1e-6, None);
    let mut vertices: HashMap<[i64; 3], u32> = HashMap::new();
    let mut edges: HashMap<([u32; 2], u8), u32> = HashMap::new();
    let mut shell = Vec::new();
    // Each cube's faces, corners counter-clockwise about the outward normal.
    let unit: [[[i64; 3]; 4]; 6] = [
        [[0, 0, 0], [0, 1, 0], [1, 1, 0], [1, 0, 0]],
        [[0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]],
        [[0, 0, 0], [0, 0, 1], [0, 1, 1], [0, 1, 0]],
        [[1, 0, 0], [1, 1, 0], [1, 1, 1], [1, 0, 1]],
        [[0, 0, 0], [1, 0, 0], [1, 0, 1], [0, 0, 1]],
        [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]],
    ];
    for (cube, offset) in [[0, 0, 0], [1, 1, 0]].into_iter().enumerate() {
        for (side, corners) in unit.iter().enumerate() {
            let at = |c: [i64; 3]| [c[0] + offset[0], c[1] + offset[1], c[2] + offset[2]];
            let point = |c: [i64; 3]| c.map(|x| x as f64);
            let mut uses = Vec::new();
            for k in 0..4 {
                let (a, z) = (at(corners[k]), at(corners[(k + 1) % 4]));
                let (lo, hi) = if a < z { (a, z) } else { (z, a) };
                let mut id = |c: [i64; 3]| -> R<u32> {
                    if let Some(v) = vertices.get(&c) {
                        return Ok(*v);
                    }
                    let v = asm.add_vertex(point(c))?;
                    vertices.insert(c, v);
                    Ok(v)
                };
                let pair = [id(lo)?, id(hi)?];
                // The shared line's two edges: by cube, or crossed, by the side of x = 1 or y = 1
                // the face lies on (cube 0's x = 1 face with cube 1's x = 1 face).
                let on_line = lo[0] == 1 && lo[1] == 1 && hi[0] == 1 && hi[1] == 1;
                let tag = match (on_line, crossed) {
                    (false, _) => 0,
                    (true, false) => 1 + cube as u8,
                    (true, true) => 1 + u8::from(corners.iter().all(|c| c[1] == corners[0][1])),
                };
                let e = match edges.get(&(pair, tag)) {
                    Some(e) => *e,
                    None => {
                        let line = BCurve::Line {
                            start: point(lo),
                            end: point(hi),
                        };
                        let (e, _) = asm.add_edge(edges.len() as u64, line, [0.0, 1.0], pair)?;
                        edges.insert((pair, tag), e);
                        e
                    }
                };
                uses.push((e, a == lo));
            }
            let [c0, c1, _, c3] = corners.map(|c| point(at(c)));
            let axis = |p: [f64; 3]| [p[0] - c0[0], p[1] - c0[1], p[2] - c0[2]];
            let plane = BSurface::Plane {
                origin: c0,
                u_axis: axis(c1),
                v_axis: axis(c3),
            };
            let origin = (cube * 6 + side) as u64;
            shell.push((
                asm.add_face(origin, plane, vec![Bound::Edges(uses)], Some(0), true)?,
                true,
            ));
        }
    }
    asm.finish(0, "cubes".into(), vec![shell], Kind::Solid)
}

/// A line where four faces meet, written as two edges, keeps the shell's sides whichever way
/// the file pairs the faces across them: their uses cancel over the line, so the shell needs no
/// repair and is not refused as contradictory.
#[test]
fn a_line_of_four_faces_written_as_two_edges_keeps_the_shells_sides_however_paired() {
    for crossed in [false, true] {
        let solid =
            cubes_on_one_line(crossed).unwrap_or_else(|e| panic!("crossed {crossed}: {e:?}"));
        assert!(!solid.sheet, "crossed {crossed}");
        assert!(
            (volume(&solid) - 2.0).abs() < 1e-9,
            "crossed {crossed}: {}",
            volume(&solid)
        );
    }
}

/// solidcore#3292 ([T-24](https://tickets.solidcraft.io/t/24)): a wall no wider than the
/// tolerance, its two sides one line written twice, its ends closed edges that stay within the
/// tolerance of their vertex, is left out. The 10 x 20 x 30 box at 0.01 mm with such a wall at
/// its edge from corner 1 to corner 5: a cylinder 0.002 in radius touching that edge, bounded by
/// the edge written twice (the y = 0 side uses one, the x = 10 side the other) and its two end
/// circles, each closed at the edge's end and part of the top's and the bottom's loops. Kept,
/// the face has coincident edges and the body fails the check whatever is done with it; left
/// out, the circles drop out of the top and the bottom, the edge is one, and the record is the
/// box: 6 faces, 12 edges, 8 vertices, 6000 mm³.
#[test]
fn a_wall_no_wider_than_the_tolerance_is_left_out() {
    let tol = 0.01;
    let mut asm = Assembly::new(tol, None);
    let mut v = Vec::new();
    for c in 0..8 {
        v.push(asm.add_vertex(corner(c)).unwrap());
    }
    let line = || BCurve::Line {
        start: corner(1),
        end: corner(5),
    };
    let (side_y, y_along) = asm.add_edge(100, line(), [0.0, 1.0], [v[1], v[5]]).unwrap();
    let (side_x, x_along) = asm.add_edge(101, line(), [0.0, 1.0], [v[1], v[5]]).unwrap();
    assert!(y_along && x_along);
    let r = 0.002;
    let frame = |z: f64| Frame {
        origin: [10.0 + r, 0.0, z],
        x_axis: [-1.0, 0.0, 0.0],
        y_axis: [0.0, -1.0, 0.0],
    };
    let (bottom_ring, _) = asm
        .add_edge(
            102,
            BCurve::Circle {
                frame: frame(0.0),
                radius: r,
            },
            [0.0, TAU],
            [v[1], v[1]],
        )
        .unwrap();
    let (top_ring, _) = asm
        .add_edge(
            103,
            BCurve::Circle {
                frame: frame(30.0),
                radius: r,
            },
            [0.0, TAU],
            [v[5], v[5]],
        )
        .unwrap();
    let mut edges: HashMap<(usize, usize), u32> = HashMap::new();
    let mut faces = Vec::new();
    for (f, (corners, u_axis, v_axis)) in FACES.into_iter().enumerate() {
        let mut uses = Vec::new();
        for k in 0..4 {
            let (i, j) = (corners[k], corners[(k + 1) % 4]);
            let key = (i.min(j), i.max(j));
            let e = if key == (1, 5) {
                if f == 2 {
                    side_y
                } else {
                    side_x
                }
            } else if let Some(e) = edges.get(&key) {
                *e
            } else {
                let (e, _) = asm
                    .add_edge(
                        key.0 as u64 * 8 + key.1 as u64,
                        BCurve::Line {
                            start: corner(key.0),
                            end: corner(key.1),
                        },
                        [0.0, 1.0],
                        [v[key.0], v[key.1]],
                    )
                    .unwrap();
                edges.insert(key, e);
                e
            };
            uses.push((e, i < j));
            // the rings, out at the edge's ends and back
            if j == 1 && f == 0 {
                uses.push((bottom_ring, true));
            }
            if j == 5 && f == 1 {
                uses.push((top_ring, true));
            }
        }
        let plane = BSurface::Plane {
            origin: corner(corners[0]),
            u_axis,
            v_axis,
        };
        faces.push((
            asm.add_face(f as u64, plane, vec![Bound::Edges(uses)], Some(0), true)
                .unwrap(),
            true,
        ));
    }
    let wall = BSurface::Cylinder {
        frame: frame(0.0),
        radius: r,
    };
    let bound = Bound::Edges(vec![
        (side_y, true),
        (top_ring, true),
        (side_x, false),
        (bottom_ring, false),
    ]);
    faces.push((
        asm.add_face(6, wall, vec![bound], Some(0), true).unwrap(),
        true,
    ));
    let solid = asm
        .finish(0, "box".into(), vec![faces], Kind::Solid)
        .unwrap();
    let brep = &solid.brep;
    assert_eq!(
        (brep.faces.len(), brep.edges.len(), brep.vertices.len()),
        (6, 12, 8)
    );
    assert!(!solid.sheet);
    assert!(
        solid
            .notes
            .iter()
            .any(|n| n.contains("1 walls no wider than 0.01 mm left out")),
        "{:?}",
        solid.notes
    );
    let mut origins = solid.face_origin.clone();
    origins.sort_unstable();
    assert_eq!(origins, vec![0, 1, 2, 3, 4, 5]);
    let vol = volume(&solid);
    assert!((vol - 6000.0).abs() <= 1e-9 * 6000.0, "{vol}");
}

/// A circle of radius `r` about the origin as four rational quadratic quarter arcs, each with
/// weights `[1, k/sqrt 2, k^2]`: the same circle for every `k > 0`, its parameter crowded towards
/// the arcs' ends as `k` grows.
fn rational_circle(r: f64, k: f64) -> Vec<Curve2> {
    let corners = [
        [r, 0.0],
        [r, r],
        [0.0, r],
        [-r, r],
        [-r, 0.0],
        [-r, -r],
        [0.0, -r],
        [r, -r],
        [r, 0.0],
    ];
    let weights = [1.0, k * std::f64::consts::FRAC_1_SQRT_2, k * k];
    (0..4)
        .map(|q| Curve2::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: (0..3)
                .map(|i| {
                    let ([x, y], w) = (corners[2 * q + i], weights[i]);
                    [x * w, y * w, w]
                })
                .collect(),
        })
        .collect()
}

/// A closed cubic pcurve with `n` control points on a circle of radius `r` about `centre` (the
/// first repeated last): `n - 2` polynomial spans, as a fitted trim of a modelled thread has.
fn dense_cubic_loop(n: usize, centre: [f64; 2], r: f64) -> (Vec<f64>, Vec<[f64; 2]>) {
    let mut points: Vec<[f64; 2]> = (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            [centre[0] + r * det::cos(a), centre[1] + r * det::sin(a)]
        })
        .collect();
    points.push(points[0]);
    let spans = points.len() - 3;
    let mut knots = vec![0.0; 4];
    knots.extend((1..spans).map(|i| i as f64 / spans as f64));
    knots.extend([1.0; 4]);
    (knots, points)
}

/// A loop of a dense polynomial pcurve far from the parameter origin (a trim of a modelled thread
/// on a periodic face: 256 cubic spans of a circle of radius 0.01 at (1000, 1000)). The
/// eight-point rule is exact on each span (the Green integrand has degree 5), so the loop takes
/// one piece per span and one halving: three pieces each. Its evaluations round at 1e-13 of 1000,
/// a millionth of the loop's own size, so halves that differ by rounding alone must not be
/// halved again. The same curve with unit weights (a rational spline) is refined adaptively and
/// encloses the same area.
#[test]
fn a_dense_polynomial_loop_takes_three_pieces_per_span() {
    let (knots, points) = dense_cubic_loop(258, [1000.0, 1000.0], 0.01);
    let spans = points.len() - 3;
    let scale = std::f64::consts::PI * 1e-4;
    let uses = [(0_u32, true)];
    let polynomial = [Curve2::Spline {
        knots: knots.clone(),
        points: points.clone(),
    }];
    let rational = [Curve2::RationalSpline {
        knots,
        homogeneous: points.iter().map(|&[x, y]| [x, y, 1.0]).collect(),
    }];
    let ((area, error), pieces) = loop_area_pieces(&uses, &polynomial, scale).unwrap();
    let ((area_r, error_r), pieces_r) = loop_area_pieces(&uses, &rational, scale).unwrap();
    assert!(area > 0.99 * scale && area < scale, "area {area}");
    assert!(
        (area - area_r).abs() <= error + error_r + 1e-9 * scale,
        "{area} against {area_r}"
    );
    assert_eq!(
        pieces,
        3 * spans,
        "pieces of the polynomial loop (the rational one took {pieces_r})"
    );
}

/// #20514: of two nested loops of nearly one size, the larger is told whatever the loops'
/// parameterisation: a ring 3.1 m across and 0.05 mm wide, its inner circle's arcs parameterised
/// fifty times more unevenly than its outer circle's. Each area is the circle's to well within the
/// ring's own area, with an error bound to match, so the outer loop is certainly the largest.
#[test]
fn nested_loops_of_nearly_one_size_are_told_apart_whatever_their_parameterisation() {
    let (ro, ri) = (1550.0_f64, 1549.95_f64);
    let uses: Vec<(u32, bool)> = (0..4).map(|e| (e, true)).collect();
    let pi = std::f64::consts::PI;
    let outer = loop_area_integrated(&uses, &rational_circle(ro, 1.0), pi * ro * ro).unwrap();
    let inner = loop_area_integrated(&uses, &rational_circle(ri, 50.0), pi * ri * ri).unwrap();
    let ring = pi * (ro * ro - ri * ri);
    for ((area, error), r) in [(outer, ro), (inner, ri)] {
        assert!(
            (area - pi * r * r).abs() < 1e-3 * ring && error < 1e-3 * ring,
            "r {r}: area {area}, error {error}"
        );
    }
    assert_eq!(largest_loop(&[Some(inner), Some(outer)]), Some(1));
    // Two loops the bounds can't tell apart leave the choice to the file.
    assert_eq!(
        largest_loop(&[Some((100.0, 1.0)), Some((100.5, 1.0))]),
        None
    );
}

/// A flat C-shaped ring thinner than the sag of the chords that sample its long outer arc: arcs
/// of radius 8.72 and 8.69 over 323 degrees, the outer one edge and the inner one four. Sixteen
/// chords on the outer arc fall inside the inner circle, so a polygon of the loop runs the other
/// way round; the loop as written runs counter-clockwise about the plane's normal.
#[test]
fn a_thin_ring_with_one_long_outer_arc_is_not_turned_over() {
    let (inner, outer) = (8.6866, 8.7187);
    let (from, to) = (108.4_f64.to_radians(), 431.6_f64.to_radians());
    let at = |r: f64, a: f64| {
        let (sin, cos) = det::sin_cos(a);
        [r * cos, r * sin, 0.0]
    };
    let circle = |radius: f64| BCurve::Circle {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius,
    };
    let mut asm = Assembly::new(1e-5, None);
    let o0 = asm.add_vertex(at(outer, from)).unwrap();
    let o1 = asm.add_vertex(at(outer, to)).unwrap();
    let angles: Vec<f64> = (0..=4)
        .map(|k| from + (to - from) * f64::from(k) / 4.0)
        .collect();
    let on_inner: Vec<u32> = angles
        .iter()
        .map(|&a| asm.add_vertex(at(inner, a)).unwrap())
        .collect();
    let line = |a: [f64; 3], b: [f64; 3]| BCurve::Line { start: a, end: b };
    let mut uses = vec![(
        asm.add_edge(1, circle(outer), [from, to], [o0, o1])
            .unwrap()
            .0,
        true,
    )];
    uses.push((
        asm.add_edge(
            2,
            line(at(outer, to), at(inner, to)),
            [0.0, 1.0],
            [o1, on_inner[4]],
        )
        .unwrap()
        .0,
        true,
    ));
    for k in (0..4).rev() {
        let arc = asm
            .add_edge(
                3 + k as u64,
                circle(inner),
                [angles[k], angles[k + 1]],
                [on_inner[k], on_inner[k + 1]],
            )
            .unwrap()
            .0;
        uses.push((arc, false));
    }
    uses.push((
        asm.add_edge(
            7,
            line(at(inner, from), at(outer, from)),
            [0.0, 1.0],
            [on_inner[0], o0],
        )
        .unwrap()
        .0,
        true,
    ));
    let plane = BSurface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let face = asm
        .add_face(1, plane, vec![Bound::Edges(uses)], Some(0), true)
        .unwrap();
    let solid = asm
        .finish(
            0,
            "ring".into(),
            vec![vec![(face, true)]],
            Kind::Open {
                voids: false,
                outer: true,
            },
        )
        .unwrap();
    assert_eq!(solid.brep.faces.len(), 1);
    assert!(
        solid.turned.is_empty(),
        "the face keeps its side: {:?}",
        solid.turned
    );
}

/// A ball of radius 10 about the origin cut flat at x = 6 (#25090), its flat face holed by a
/// polygon of `sides` chords of the circle of radius 2 about the flat's centre: the sphere face is
/// all of the sphere but the cap past the cut, its one loop the cut's circle run clockwise about
/// the sphere's outward normal, and the flat runs that circle counter-clockwise about its own, so
/// it settles the loop's way round. Returns the assembly and the sphere face, the two faces in
/// one shell with their own sides.
fn ball_cut_flat(sides: usize) -> (Assembly<'static>, usize) {
    let mut asm = Assembly::new(1e-6, None);
    let rim = asm.add_vertex([6.0, 8.0, 0.0]).unwrap();
    let cut = BCurve::Circle {
        frame: Frame {
            origin: [6.0, 0.0, 0.0],
            x_axis: [0.0, 1.0, 0.0],
            y_axis: [0.0, 0.0, 1.0],
        },
        radius: 8.0,
    };
    let (circle, along) = asm
        .add_edge(1, cut, [0.0, std::f64::consts::TAU], [rim, rim])
        .unwrap();
    // The hole runs clockwise about the flat's normal (+x): its angle in (y, z) falls.
    let at = |k: usize| {
        let (sin, cos) = det::sin_cos(-std::f64::consts::TAU * k as f64 / sides as f64);
        [6.0, 2.0 * cos, 2.0 * sin]
    };
    let corners: Vec<u32> = (0..sides).map(|k| asm.add_vertex(at(k)).unwrap()).collect();
    let hole: Vec<(u32, bool)> = (0..sides)
        .map(|k| {
            let line = BCurve::Line {
                start: at(k),
                end: at((k + 1) % sides),
            };
            let (e, along) = asm
                .add_edge(
                    2 + k as u64,
                    line,
                    [0.0, 1.0],
                    [corners[k], corners[(k + 1) % sides]],
                )
                .unwrap();
            (e, along)
        })
        .collect();
    let sphere = BSurface::Sphere {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 10.0,
    };
    let ball = asm
        .add_face(
            1,
            sphere,
            vec![Bound::Edges(vec![(circle, !along)])],
            Some(0),
            true,
        )
        .unwrap();
    let plane = BSurface::Plane {
        origin: [6.0, 0.0, 0.0],
        u_axis: [0.0, 1.0, 0.0],
        v_axis: [0.0, 0.0, 1.0],
    };
    asm.add_face(
        2,
        plane,
        vec![Bound::Edges(vec![(circle, along)]), Bound::Edges(hole)],
        Some(0),
        true,
    )
    .unwrap();
    (asm, ball as usize)
}

/// The check that a flat settles the loop's way round only decides whether a face is completed,
/// so a flat whose exact pcurves can't be made leaves the face as read instead of failing the
/// pass (#25133). The pcurve maker takes at most 100 000 edge uses on a face (`MAX_USES` in
/// `solidcore::eval::pcurve`); a hole of 100 001 sides puts the flat past it, and its pcurves
/// come back `TooLarge`. A flat with a bound on an edge the assembly doesn't have settles
/// nothing either. The same ball with a square hole is completed, so the check is reached.
#[test]
fn a_ball_cut_flat_whose_flat_has_no_pcurves_is_left_as_read() {
    let shells = vec![vec![(0, true), (1, true)]];
    let (mut asm, _) = ball_cut_flat(4);
    assert_eq!(
        asm.complete_outsides(&shells),
        Ok(1),
        "a square hole: the flat settles the loop"
    );
    let (mut asm, ball) = ball_cut_flat(4);
    asm.faces[1]
        .loops
        .push(Bound::Edges(vec![(u32::MAX, true)]));
    let before = (
        asm.faces[ball].surface.clone(),
        asm.faces[ball].loops.clone(),
    );
    assert_eq!(
        asm.complete_outsides(&shells),
        Ok(0),
        "an edge missing on the flat: nothing completed, nothing refused"
    );
    assert_eq!(
        (
            asm.faces[ball].surface.clone(),
            asm.faces[ball].loops.clone()
        ),
        before,
        "the sphere face is kept as read"
    );
    let (mut asm, ball) = ball_cut_flat(100_001);
    let before = (
        asm.faces[ball].surface.clone(),
        asm.faces[ball].loops.clone(),
    );
    assert_eq!(
        asm.complete_outsides(&shells),
        Ok(0),
        "no pcurves on the flat: nothing completed, nothing refused"
    );
    assert_eq!(
        (
            asm.faces[ball].surface.clone(),
            asm.faces[ball].loops.clone()
        ),
        before,
        "the sphere face is kept as read"
    );
}

/// A void the reader leaves out (a flat sheet written on both sides, [`Assembly::drop_flat_voids`])
/// keeps its faces in the assembly, out of every shell, and they settle nothing (#34575). On the
/// ball cut flat, such a face on the cut's circle that runs it the same way as the sphere face
/// does not stop the flat in the ball's shell from settling the loop; and the flat, left out of
/// the shell, does not settle it alone.
#[test]
fn faces_left_out_of_the_shells_neither_confirm_nor_stop_a_completion() {
    let plane = BSurface::Plane {
        origin: [6.0, 0.0, 0.0],
        u_axis: [0.0, 1.0, 0.0],
        v_axis: [0.0, 0.0, 1.0],
    };
    let (mut asm, ball) = ball_cut_flat(4);
    let rim = asm.faces[ball].loops.clone();
    asm.add_face(3, plane, rim, Some(0), true).unwrap();
    assert_eq!(
        asm.complete_outsides(&[vec![(0, true), (1, true)]]),
        Ok(1),
        "a face out of the shells runs the rim the same way"
    );
    let (mut asm, _) = ball_cut_flat(4);
    assert_eq!(
        asm.complete_outsides(&[vec![(0, true)]]),
        Ok(0),
        "the flat is out of the shells"
    );
}

/// A ball of radius 10.5 about the origin (axis +z, seam towards +x) as OpenCASCADE writes its
/// sphere when holes miss the seam (#7075): one face bounded by `pole` as a vertex loop and by
/// one circle of radius 3 for each of `rims`, about the unit direction it is given (`true`:
/// run clockwise about the sphere's outward normal there, as a hole's rim runs). Returns the
/// assembly and the bounds as added.
fn ball_with_pole_loop(
    pole: [f64; 3],
    rims: &[([f64; 3], bool)],
) -> (Assembly<'static>, Vec<Bound>) {
    let (radius, r) = (10.5_f64, 3.0_f64);
    let h = (radius * radius - r * r).sqrt();
    let mut asm = Assembly::new(1e-6, None);
    let mut bounds = vec![Bound::Vertex(asm.add_vertex(pole).unwrap())];
    for (k, &(d, hole)) in rims.iter().enumerate() {
        let d = Vec3::from(d);
        // A direction square to the rim's axis, in the equator's plane or along +z.
        let x = if d.z.abs() < 0.5 {
            Vec3::new(0.0, 0.0, 1.0)
        } else {
            Vec3::new(1.0, 0.0, 0.0)
        };
        let y = d.cross(x);
        let at = d * h + x * r;
        let v = asm.add_vertex([at.x, at.y, at.z]).unwrap();
        let centre = d * h;
        let circle = BCurve::Circle {
            frame: Frame {
                origin: [centre.x, centre.y, centre.z],
                x_axis: [x.x, x.y, x.z],
                y_axis: [y.x, y.y, y.z],
            },
            radius: r,
        };
        let (e, along) = asm
            .add_edge(1 + k as u64, circle, [0.0, std::f64::consts::TAU], [v, v])
            .unwrap();
        // The circle runs counter-clockwise about its axis, which is the outward normal there.
        bounds.push(Bound::Edges(vec![(e, along != hole)]));
    }
    let sphere = BSurface::Sphere {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius,
    };
    asm.add_face(1, sphere, bounds.clone(), None, true).unwrap();
    (asm, bounds)
}

/// #7075: a sphere face bounded by a vertex loop at its pole and by holes' rims that go round
/// neither the axis nor a pole is the sphere less the holes, and gets the sphere's seam for its
/// outer bound: the meridian from the south pole up to the pole's vertex and back, the rims
/// kept as its holes and the vertex loop gone. The seam stays on the frame's own meridian (+x)
/// where the rims miss it, and where one lies across it the frame is turned about its axis to
/// angles no rim reaches (a rim of radius 3 on the ball of 10.5 reaches asin(3 / 10.5) either
/// side of its centre). Every other mix is left as read, nothing refused: a rim running
/// counter-clockwise (the face would be its patch), and a rim round the axis (it gets a seam to
/// the pole instead).
///
/// A vertex loop off the poles takes nothing from the face (#38243): it goes, and the two rims,
/// each clockwise and outside the other's patch, bound the sphere less the holes by themselves. The
/// sphere is turned to have its upper pole inside the first rim's patch, that rim is the outer
/// bound, and both are kept as written.
#[test]
fn a_sphere_face_bounded_by_its_pole_and_holes_gets_the_spheres_seam() {
    let shells = vec![vec![(0, true)]];
    let north = [0.0, 0.0, 10.5];
    let (y, x, down) = ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
    let reach = det::asin(3.0 / 10.5);
    for (case, rims, kept) in [
        ("rims clear of the seam", [(y, true), (down, true)], true),
        ("a rim across the seam", [(x, true), (down, true)], false),
    ] {
        let (mut asm, bounds) = ball_with_pole_loop(north, &rims);
        assert_eq!(asm.complete_outsides(&shells), Ok(1), "{case}");
        let face = &asm.faces[0];
        assert_eq!(face.outer, Some(0), "{case}");
        assert_eq!(
            face.loops[1..],
            bounds[1..],
            "{case}: the rims are the face's holes, as written"
        );
        let [Bound::Edges(seam), _, _] = face.loops.as_slice() else {
            panic!("{case}: {:?}", face.loops)
        };
        let &[(e, true), (back, false)] = seam.as_slice() else {
            panic!("{case}: {seam:?}")
        };
        assert_eq!(e, back, "{case}: the seam out and back");
        let ends = asm.edges[e as usize].vertices;
        assert_eq!(
            Bound::Vertex(ends[1]),
            bounds[0],
            "{case}: the seam ends on the file's pole vertex"
        );
        assert_eq!(
            asm.vertices[ends[0] as usize].point,
            [0.0, 0.0, -10.5],
            "{case}: and starts on the south pole"
        );
        let BSurface::Sphere { frame, radius } = &face.surface else {
            panic!("{case}: {:?}", face.surface)
        };
        assert_eq!((*radius, frame.origin), (10.5, [0.0; 3]), "{case}");
        let towards = Vec3::from(frame.x_axis);
        let axis = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis));
        assert!(
            axis.dot(Vec3::new(0.0, 0.0, 1.0)) > 1.0 - 1e-12,
            "{case}: the axis stays"
        );
        assert_eq!(frame.x_axis == x, kept, "{case}: {:?}", frame.x_axis);
        for (d, _) in rims {
            let angle = det::acos(towards.dot(Vec3::from(d)));
            assert!(
                angle > reach + 1e-3,
                "{case}: the seam is {angle} from the rim about {d:?}, which reaches {reach}"
            );
        }
    }
    for (case, pole, rims) in [
        (
            "a rim running counter-clockwise",
            north,
            [(y, true), (down, false)],
        ),
        (
            "a rim round the axis",
            north,
            [(y, true), ([0.0, 0.0, -1.0], true)],
        ),
    ] {
        let (mut asm, bounds) = ball_with_pole_loop(pole, &rims);
        let before = asm.faces[0].surface.clone();
        assert_eq!(
            asm.complete_outsides(&shells),
            Ok(0),
            "{case}: nothing completed, nothing refused"
        );
        assert_eq!(
            (
                &asm.faces[0].surface,
                &asm.faces[0].loops,
                asm.faces[0].outer
            ),
            (&before, &bounds, None),
            "{case}: the face is kept as read"
        );
    }
    let (mut asm, bounds) = ball_with_pole_loop([0.0, 6.3, 8.4], &[(x, true), (down, true)]);
    assert_eq!(
        asm.complete_outsides(&shells),
        Ok(1),
        "a vertex loop off the poles"
    );
    let face = &asm.faces[0];
    assert_eq!(
        (&face.loops[..], face.outer),
        (&bounds[1..], Some(0)),
        "the rims stay as written, the point goes"
    );
    let BSurface::Sphere { frame, radius } = &face.surface else {
        panic!("{:?}", face.surface)
    };
    assert_eq!((*radius, frame.origin), (10.5, [0.0; 3]), "the same sphere");
    let up = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis));
    assert!(
        det::acos(up.dot(Vec3::from(x)).min(1.0)) < reach,
        "the pole is in the first rim's patch: {up:?}"
    );
}

/// #38243: a vertex loop off the poles takes nothing from a sphere's face. Two holes' rims, each
/// clockwise with the other on its left, bound the sphere less both patches with the point or
/// without it: the face is completed the same way, and the point is gone.
#[test]
fn a_point_off_the_poles_changes_nothing_about_a_sphere_face_between_rims() {
    let shells = vec![vec![(0, true)]];
    let rims = [([1.0, 0.0, 0.0], true), ([0.0, -1.0, 0.0], true)];
    let (mut with, _) = ball_with_pole_loop([0.0, 6.3, 8.4], &rims);
    let (mut without, _) = ball_with_pole_loop([0.0, 6.3, 8.4], &rims);
    without.faces[0].loops.remove(0);
    assert_eq!(
        (
            with.complete_outsides(&shells),
            without.complete_outsides(&shells)
        ),
        (Ok(1), Ok(1))
    );
    let (with, without) = (&with.faces[0], &without.faces[0]);
    assert_eq!(
        (&with.surface, &with.loops, with.outer),
        (&without.surface, &without.loops, without.outer)
    );
}

/// #34295: a slit among the bounds of a sphere face, beside holes' rims. One that runs from pole to
/// pole along a meridian is the sphere's seam, made the face's outer bound whichever bound was
/// marked; it is left as read where a rim crosses it or goes round the axis. Any other slit loses
/// the outer mark, and says which side of the rims the face is: where every rim runs clockwise and
/// none goes round the axis the slit is put on, the face gets the sphere's seam as its outer
/// bound; where one goes round it, the sphere is turned to have the slit at its upper pole, which
/// that rim runs round counter-clockwise, for its seam to be added later. A rim that runs
/// counter-clockwise bounds its own patch, and one that runs clockwise with the slit in its patch
/// is written the wrong way round: either face is left as read.
#[test]
fn a_slit_beside_a_sphere_faces_rims_is_its_seam_or_says_which_side_the_face_is() {
    use std::f64::consts::FRAC_PI_2;
    let shells = vec![vec![(1, true)]];
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let (back, left) = ([-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
    // The sphere face, its slit along the meridian through +x between the two latitudes first.
    let face = |slit: [f64; 2], outer: usize, rims: &[([f64; 3], bool)]| {
        let (mut asm, bounds) = ball_with_pole_loop([0.0, 0.0, 10.5], rims);
        let ends = slit.map(|a| {
            asm.add_vertex([10.5 * det::cos(a), 0.0, 10.5 * det::sin(a)])
                .unwrap()
        });
        let circle = BCurve::Circle {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: x,
                y_axis: z,
            },
            radius: 10.5,
        };
        let (e, along) = asm.add_edge(9, circle, slit, ends).unwrap();
        let mut loops = vec![Bound::Edges(vec![(e, along), (e, !along)])];
        loops.extend(bounds[1..].iter().cloned());
        let sphere = BSurface::Sphere {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: x,
                y_axis: y,
            },
            radius: 10.5,
        };
        asm.add_face(2, sphere, loops, Some(outer), true).unwrap();
        // The rims' edges bound this face and not the one the helper made.
        asm.faces[0].loops.clear();
        asm
    };
    let whole = [-FRAC_PI_2, FRAC_PI_2];
    for (case, rims, outer) in [
        (
            "two rims clear of the seam",
            vec![(y, true), (back, true)],
            0,
        ),
        ("a rim that runs the other way", vec![(y, false)], 0),
        ("a rim across the seam", vec![(x, true)], 1),
        ("a rim round the axis", vec![(z, true)], 1),
    ] {
        let mut asm = face(whole, 1, &rims);
        let before = asm.faces[1].clone();
        assert_eq!(asm.complete_slits(), Ok(0), "{case}");
        assert_eq!(asm.faces[1].outer, Some(outer), "{case}");
        assert_eq!(
            (&asm.faces[1].loops, &asm.faces[1].surface),
            (&before.loops, &before.surface),
            "{case}: nothing else is changed"
        );
    }
    let part = [-0.2, 0.3];
    for (case, slit, rims, seams) in [
        (
            "rims beside the slit",
            part,
            vec![(y, true), (left, true)],
            Some(true),
        ),
        (
            "a rim opposite the slit",
            part,
            vec![(back, true), (y, true)],
            Some(false),
        ),
        (
            "a rim that runs the other way",
            part,
            vec![(y, false)],
            None,
        ),
        (
            "a rim round the file's axis",
            part,
            vec![(z, true), (y, true)],
            None,
        ),
        (
            "the slit in the rim's patch",
            [-0.1, 0.15],
            vec![(x, true)],
            None,
        ),
    ] {
        let mut asm = face(slit, 0, &rims);
        assert_eq!(asm.complete_slits(), Ok(0), "{case}");
        assert_eq!(asm.faces[1].outer, None, "{case}: a slit is no outer bound");
        let before = asm.faces[1].clone();
        assert_eq!(
            asm.complete_outsides(&shells),
            Ok(usize::from(seams.is_some())),
            "{case}"
        );
        let after = &asm.faces[1];
        let Some(own) = seams else {
            assert_eq!(
                (&after.loops, &after.surface, after.outer),
                (&before.loops, &before.surface, None),
                "{case}: left as read"
            );
            continue;
        };
        assert_eq!(
            after.loops.len(),
            before.loops.len() + usize::from(own),
            "{case}"
        );
        assert!(
            after.loops.ends_with(&before.loops),
            "{case}: the file's bounds are kept"
        );
        assert_eq!(
            after.outer,
            Some(usize::from(!own)),
            "{case}: the new seam, or the rim round the axis"
        );
        let BSurface::Sphere { frame, radius } = &after.surface else {
            panic!("{case}: {:?}", after.surface)
        };
        let up = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis));
        let on_slit = Vec3::new(det::cos(0.05), 0.0, det::sin(0.05));
        assert_eq!(*radius, 10.5, "{case}");
        assert!(
            up.dist(on_slit) < 1e-12,
            "{case}: the upper pole is the slit's middle, {up:?}"
        );
    }
}

/// The sphere of radius 5 about the origin (axis +z, x axis +x) as a program that writes no seams
/// bounds it (#34324): one face, bounded by a circle for each of `rims` alone, the sphere's at `h`
/// along the unit direction `d` as `(d, h, hole)`, run clockwise about the outward normal where
/// `hole`, as a hole's rim runs. Circle `k` is edge `k` and runs counter-clockwise about its `d`.
fn sphere_between_rims(rims: &[([f64; 3], f64, bool)]) -> Assembly<'static> {
    let mut asm = Assembly::new(1e-6, None);
    let mut bounds = Vec::new();
    for (k, &(d, h, hole)) in rims.iter().enumerate() {
        let (d, r) = (Vec3::from(d), (25.0 - h * h).sqrt());
        let square = if d.z.abs() < 0.9 {
            Vec3::new(0.0, 0.0, 1.0)
        } else {
            Vec3::new(1.0, 0.0, 0.0)
        };
        let x = d.cross(square).normalized().unwrap();
        let (y, centre) = (d.cross(x), d * h);
        let at = centre + x * r;
        let v = asm.add_vertex([at.x, at.y, at.z]).unwrap();
        let frame = Frame {
            origin: [centre.x, centre.y, centre.z],
            x_axis: [x.x, x.y, x.z],
            y_axis: [y.x, y.y, y.z],
        };
        let (e, along) = asm
            .add_edge(
                1 + k as u64,
                BCurve::Circle { frame, radius: r },
                [0.0, std::f64::consts::TAU],
                [v, v],
            )
            .unwrap();
        bounds.push(Bound::Edges(vec![(e, along != hole)]));
    }
    let sphere = BSurface::Sphere {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 5.0,
    };
    asm.add_face(1, sphere, bounds, None, true).unwrap();
    asm
}

/// #34324: a sphere face bounded by two rims or more, and by nothing else, is the sphere less what
/// they enclose where each has the others on its left, whatever lies beside it: its sphere is
/// turned to have its axis through the first rim, clockwise round the upper pole, for its seam to
/// be added from there. Left as read are a rim alone with nothing beside it (it bounds both sides
/// alike), a rim that runs counter-clockwise, and one inside another's patch: the zone between
/// the two, its outer rim the wrong way round.
#[test]
fn a_sphere_face_between_rims_alone_is_the_sphere_less_their_patches() {
    let shells = vec![vec![(0, true)]];
    let unit = |a: [f64; 3]| {
        let v = Vec3::from(a).normalized().unwrap();
        [v.x, v.y, v.z]
    };
    let (y, left, down) = ([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
    // Three directions square to each other, +z outside each one's rim at 4.4 (28.4° wide).
    let (a, b, c) = (
        unit([1.0, 1.0, 1.0]),
        unit([1.0, -1.0, 0.0]),
        unit([1.0, 1.0, -2.0]),
    );
    let minus = |a: [f64; 3]| a.map(|c| -c);
    // Each with the loops left once the seam has joined the first rim to the lower pole, or to the
    // rim round it.
    for (case, rims, kept) in [
        ("two rims", vec![(y, 4.0, true), (left, 4.0, true)], 2),
        (
            "two rims, the second round the first one's axis",
            vec![(unit([0.1, 1.0, 0.0]), 4.0, true), (down, 3.5, true)],
            1,
        ),
        (
            "six rims",
            [a, b, c, minus(a), minus(b), minus(c)]
                .map(|d| (d, 4.4, true))
                .to_vec(),
            5,
        ),
    ] {
        let mut asm = sphere_between_rims(&rims);
        let before = asm.faces[0].loops.clone();
        assert_eq!(asm.complete_outsides(&shells), Ok(1), "{case}");
        let face = &asm.faces[0];
        assert_eq!(
            (&face.loops, face.outer),
            (&before, Some(0)),
            "{case}: the rims are kept as written"
        );
        let BSurface::Sphere { frame, radius } = &face.surface else {
            panic!("{case}: {:?}", face.surface)
        };
        let up = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis));
        assert_eq!((*radius, frame.origin), (5.0, [0.0; 3]), "{case}");
        assert!(
            up.dist(Vec3::from(rims[0].0)) < 1e-12,
            "{case}: the upper pole is in the first rim, {up:?}"
        );
        assert_eq!(asm.add_seams(&mut shells.clone()), Ok((1, 0)), "{case}");
        assert_eq!(asm.faces[0].loops.len(), kept, "{case}");
    }
    for (case, rims) in [
        ("one rim", vec![(y, 4.0, true)]),
        (
            "a rim that runs the other way",
            vec![(y, 4.0, true), (left, 4.0, false)],
        ),
        (
            "a rim in another's patch",
            vec![(y, 1.0, true), (unit([0.0, 1.0, 0.3]), 4.5, true)],
        ),
        (
            "a rim in another's patch, the other way",
            vec![(y, 1.0, false), (unit([0.0, 1.0, 0.3]), 4.5, true)],
        ),
    ] {
        let mut asm = sphere_between_rims(&rims);
        let before = (asm.faces[0].surface.clone(), asm.faces[0].loops.clone());
        assert_eq!(asm.complete_outsides(&shells), Ok(0), "{case}");
        assert_eq!(
            (asm.faces[0].surface.clone(), asm.faces[0].loops.clone()),
            before,
            "{case}: left as read"
        );
    }
}

/// #34324: the face beside a sphere face's one rim settles the rim's way round where its own loops
/// prove to run the right way round. The sphere of radius 5 has a rim at x = 4, radius 3, clockwise
/// about its outward normal: the edge of a hole bored along x. The hole's wall is a cylinder or a
/// cone facing its axis, down to a circle at x = 0 or to a tip at x = 1. About a wall's natural
/// normal, away from its axis, the circle at the lower end runs counter-clockwise about +x and the
/// rim clockwise; a seam line joins them in one loop or is not written. Rulings may also cut the
/// wall in two, and the seam line may be a bound of its own. A flat with the rim for a hole in it (a
/// ball on a plate) has it clockwise.
///
/// Nothing is settled, and the face is left as read, by a wall that runs the rim the same way as
/// the sphere's face does (one of the two is written wrong), by one that has both circles the wrong
/// way round, or only the rim, and by a flat whose outline is right but whose hole is not.
#[test]
fn a_wall_the_right_way_round_settles_the_rim_of_the_sphere_face_beside_it() {
    use std::f64::consts::{PI, TAU};
    let (o, x, y, z) = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    // Angles about +x from +y.
    let round = |h: f64| Frame {
        origin: [h, 0.0, 0.0],
        x_axis: y,
        y_axis: z,
    };
    let cylinder = BSurface::Cylinder {
        frame: round(0.0),
        radius: 3.0,
    };
    let cone = |at: f64, r: f64| BSurface::Cone {
        frame: round(at),
        radius_at_origin: r,
        half_angle: det::atan((3.0 - r) / (4.0 - at)),
    };
    let flat = BSurface::Plane {
        origin: [4.0, 0.0, 0.0],
        u_axis: y,
        v_axis: z,
    };
    // The sphere's face, its rim in one edge or two, and `wall`, whose bounds are written as the
    // edges' numbers: 1 the rim (and 2, its second half), 3 the circle of radius `r` at x = 0 (and
    // 4), 5 the line from it to the rim at +y, 6 the one at -y, 7 the line from the tip to the
    // rim, 8 an outline round the rim; minus for an edge run backwards.
    let ball = |halves: bool, surface: &BSurface, r: f64, forward: bool, walls: &[&[&[i32]]]| {
        let mut asm = Assembly::new(1e-6, None);
        let v = |asm: &mut Assembly<'static>, x: f64, y: f64| asm.add_vertex([x, y, 0.0]).unwrap();
        let (top, low) = (
            [v(&mut asm, 4.0, 3.0), v(&mut asm, 4.0, -3.0)],
            [v(&mut asm, 0.0, r), v(&mut asm, 0.0, -r)],
        );
        let (tip, corner) = (v(&mut asm, 1.0, 0.0), v(&mut asm, 4.0, 7.0));
        let circle = |h: f64, radius: f64| BCurve::Circle {
            frame: round(h),
            radius,
        };
        let line = |a: [f64; 2], b: [f64; 2]| BCurve::Line {
            start: [a[0], a[1], 0.0],
            end: [b[0], b[1], 0.0],
        };
        let mut edges = std::collections::BTreeMap::new();
        let mut add = |k: i32, curve: BCurve, on: [f64; 2], ends: [u32; 2]| {
            let (e, along) = asm.add_edge(k as u64, curve, on, ends).unwrap();
            assert!(along);
            edges.insert(k, e);
        };
        for (k, h, radius, [a, b]) in [(1, 4.0, 3.0, top), (3, 0.0, r, low)] {
            if halves {
                add(k, circle(h, radius), [0.0, PI], [a, b]);
                add(k + 1, circle(h, radius), [PI, TAU], [b, a]);
            } else {
                add(k, circle(h, radius), [0.0, TAU], [a, a]);
            }
        }
        add(5, line([0.0, r], [4.0, 3.0]), [0.0, 1.0], [low[0], top[0]]);
        add(
            6,
            line([0.0, -r], [4.0, -3.0]),
            [0.0, 1.0],
            [low[1], top[1]],
        );
        add(7, line([1.0, 0.0], [4.0, 3.0]), [0.0, 1.0], [tip, top[0]]);
        add(8, circle(4.0, 7.0), [0.0, TAU], [corner, corner]);
        let uses =
            |ks: &[i32]| Bound::Edges(ks.iter().map(|k| (edges[&k.abs()], *k > 0)).collect());
        let sphere = BSurface::Sphere {
            frame: Frame {
                origin: o,
                x_axis: x,
                y_axis: y,
            },
            radius: 5.0,
        };
        asm.add_face(
            1,
            sphere,
            vec![uses(if halves { &[-2, -1] } else { &[-1] })],
            None,
            true,
        )
        .unwrap();
        for loops in walls {
            asm.add_face(
                2,
                surface.clone(),
                loops.iter().map(|l| uses(l)).collect(),
                None,
                forward,
            )
            .unwrap();
        }
        asm
    };
    let cases: [(&str, bool, BSurface, f64, bool, &[&[&[i32]]], usize); 16] = [
        (
            "a cylinder between its rims",
            false,
            cylinder.clone(),
            3.0,
            false,
            &[&[&[-1], &[3]]],
            1,
        ),
        (
            "a cylinder with its seam",
            false,
            cylinder.clone(),
            3.0,
            false,
            &[&[&[3, 5, -1, -5]]],
            1,
        ),
        (
            "a cylinder with its seam a bound of its own",
            false,
            cylinder.clone(),
            3.0,
            false,
            &[&[&[-1], &[3], &[5, -5]]],
            1,
        ),
        (
            "a cylinder in two halves",
            true,
            cylinder.clone(),
            3.0,
            false,
            &[&[&[3, 6, -1, -5]], &[&[4, 5, -2, -6]]],
            1,
        ),
        (
            "a narrowing cone between its rims",
            false,
            cone(0.0, 1.0),
            1.0,
            false,
            &[&[&[3], &[-1]]],
            1,
        ),
        (
            "a narrowing cone with its seam",
            false,
            cone(0.0, 1.0),
            1.0,
            false,
            &[&[&[3, 5, -1, -5]]],
            1,
        ),
        (
            "a cone to its tip",
            false,
            cone(1.0, 0.0),
            1.0,
            false,
            &[&[&[-1]]],
            1,
        ),
        (
            "a cone to its tip with its seam",
            false,
            cone(1.0, 0.0),
            1.0,
            false,
            &[&[&[-1, -7, 7]]],
            1,
        ),
        (
            "a flat with the rim a hole in it",
            false,
            flat.clone(),
            1.0,
            false,
            &[&[&[8], &[-1]]],
            1,
        ),
        (
            "a cylinder that runs the rim with the sphere",
            false,
            cylinder.clone(),
            3.0,
            true,
            &[&[&[-1], &[3]]],
            0,
        ),
        (
            "a cylinder the wrong way round",
            false,
            cylinder.clone(),
            3.0,
            true,
            &[&[&[1], &[-3]]],
            0,
        ),
        (
            "a cylinder with its seam, the wrong way round",
            false,
            cylinder.clone(),
            3.0,
            true,
            &[&[&[5, 1, -5, -3]]],
            0,
        ),
        (
            "a cylinder in two halves, the wrong way round",
            true,
            cylinder.clone(),
            3.0,
            true,
            &[&[&[5, 1, -6, -3]], &[&[6, 2, -5, -4]]],
            0,
        ),
        (
            "a cylinder with its rim the wrong way round",
            false,
            cylinder,
            3.0,
            true,
            &[&[&[1], &[3]]],
            0,
        ),
        (
            "a cone to its tip, the wrong way round",
            false,
            cone(1.0, 0.0),
            1.0,
            true,
            &[&[&[1]]],
            0,
        ),
        (
            "a flat with its hole the wrong way round",
            false,
            flat,
            1.0,
            true,
            &[&[&[8], &[1]]],
            0,
        ),
    ];
    for (case, halves, surface, r, forward, walls, completed) in cases {
        let mut asm = ball(halves, &surface, r, forward, walls);
        let shells = vec![std::iter::once((0, true))
            .chain((1..=walls.len()).map(|f| (f as u32, forward)))
            .collect::<Vec<_>>()];
        let before = (asm.faces[0].surface.clone(), asm.faces[0].loops.clone());
        assert_eq!(asm.complete_outsides(&shells), Ok(completed), "{case}");
        let after = (asm.faces[0].surface.clone(), asm.faces[0].loops.clone());
        if completed == 0 {
            assert_eq!(after, before, "{case}: left as read");
            continue;
        }
        let BSurface::Sphere { frame, .. } = after.0 else {
            panic!("{case}")
        };
        let up = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis));
        assert!(
            up.dist(Vec3::from(x)) < 1e-12 && after.1 == before.1,
            "{case}: the upper pole is in the rim, {up:?}"
        );
    }
}

/// #34324: a C-shaped rim's mean point lies outside its patch, so no pole can be put there. The
/// sphere of radius 5 has one rim, 30° to 50° from +x and all round it but for the quarter turn
/// towards +y, clockwise about the outward normal, beside a flat along one of its ends. Both of
/// the sphere's own poles are on the face, 90° from +x, so the axis stays and the face gets the
/// sphere's seam for its outer bound, clear of the longitudes the rim reaches, 50° either side of
/// +x at most.
#[test]
fn a_sphere_face_round_a_c_shaped_rim_gets_the_spheres_seam() {
    let mut asm = Assembly::new(1e-6, None);
    let (inner, outer) = (30.0_f64.to_radians(), 50.0_f64.to_radians());
    let ends = [45.0_f64.to_radians(), 315.0_f64.to_radians()];
    let out = |angle: f64| [0.0, det::cos(angle), det::sin(angle)];
    let at = |from: f64, angle: f64| {
        let e = out(angle);
        [
            5.0 * det::cos(from),
            5.0 * det::sin(from) * e[1],
            5.0 * det::sin(from) * e[2],
        ]
    };
    let mut corner = |from: f64, angle: f64| asm.add_vertex(at(from, angle)).unwrap();
    let [[a, b], [c, d]] = [inner, outer].map(|from| ends.map(|angle| corner(from, angle)));
    let round = |from: f64| BCurve::Circle {
        frame: Frame {
            origin: [5.0 * det::cos(from), 0.0, 0.0],
            x_axis: [0.0, 1.0, 0.0],
            y_axis: [0.0, 0.0, 1.0],
        },
        radius: 5.0 * det::sin(from),
    };
    let across = |angle: f64| BCurve::Circle {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: out(angle),
        },
        radius: 5.0,
    };
    let chord = BCurve::Line {
        start: at(outer, ends[0]),
        end: at(inner, ends[0]),
    };
    let mut add = |k: u64, curve: BCurve, on: [f64; 2], ends: [u32; 2]| {
        asm.add_edge(k, curve, on, ends).unwrap()
    };
    let (near, far) = (
        add(1, round(inner), ends, [a, b]),
        add(2, round(outer), ends, [c, d]),
    );
    let (first, last) = (
        add(3, across(ends[0]), [inner, outer], [a, c]),
        add(4, across(ends[1]), [inner, outer], [b, d]),
    );
    let chord = add(5, chord, [0.0, 1.0], [c, a]);
    let back = |(e, along): (u32, bool)| (e, !along);
    let rim = Bound::Edges(vec![near, last, back(far), back(first)]);
    let sphere = BSurface::Sphere {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 5.0,
    };
    asm.add_face(1, sphere, vec![rim.clone()], None, true)
        .unwrap();
    let flat = BSurface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: out(ends[0]),
    };
    asm.add_face(2, flat, vec![Bound::Edges(vec![first, chord])], None, true)
        .unwrap();
    assert_eq!(asm.complete_outsides(&[vec![(0, true), (1, true)]]), Ok(1));
    let face = &asm.faces[0];
    let [Bound::Edges(seam), kept] = face.loops.as_slice() else {
        panic!("{:?}", face.loops)
    };
    assert_eq!(
        (kept, face.outer),
        (&rim, Some(0)),
        "the rim is the face's hole, as written"
    );
    let &[(e, true), (again, false)] = seam.as_slice() else {
        panic!("{seam:?}")
    };
    let poles = asm.edges[e as usize]
        .vertices
        .map(|v| asm.vertices[v as usize].point);
    assert_eq!(
        (e, poles),
        (again, [[0.0, 0.0, -5.0], [0.0, 0.0, 5.0]]),
        "the seam out and back, from pole to pole"
    );
    let BSurface::Sphere { frame, .. } = &face.surface else {
        panic!("{:?}", face.surface)
    };
    let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
    assert!(
        x.cross(y).dist(Vec3::new(0.0, 0.0, 1.0)) < 1e-12 && x.x < det::cos(outer),
        "the axis stays, the seam is clear of the rim: {x:?}"
    );
}

/// #34295: the seam among several slits from pole to pole is the first that no rim reaches, and a
/// rim that reaches a slit only between the samples of its edge keeps that slit from being the
/// seam. A rim of radius 3 on the ball of 10.5 reaches asin(3 / 10.5) either side of its centre,
/// at the point of its circle farthest that way. Here that point is 11.25 degrees round the
/// circle from a sample (16 to a turn), where the circle is 3 (1 - cos 11.25 degrees) = 0.058
/// short of it: the rim reaches 0.001 radians past the meridian of the slit at +x, and none of
/// its samples does. A rim 0.1 clear of the slit leaves it the seam: the angles its Bézier pieces'
/// control points reach are about 0.05 past its own.
#[test]
fn a_seam_slit_is_one_no_rim_reaches_even_between_samples() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let (radius, r) = (10.5_f64, 3.0_f64);
    let h = (radius * radius - r * r).sqrt();
    let up = Vec3::new(0.0, 0.0, 1.0);
    let reach = det::asin(r / radius);
    // The sphere face with slits along the meridians at `slits` and rims centred on the equator at
    // `rims` (an angle, and how far round its circle starts from the point farthest towards -y
    // turned with it), the bound at `outer` marked as the outer one.
    let face = |slits: &[f64], rims: &[(f64, f64)], outer: usize| {
        let (mut asm, _) = ball_with_pole_loop([0.0, 0.0, radius], &[]);
        let mut loops = Vec::new();
        for (k, &a) in slits.iter().enumerate() {
            let (s, c) = det::sin_cos(a);
            let ends = [-FRAC_PI_2, FRAC_PI_2]
                .map(|t| asm.add_vertex([0.0, 0.0, radius * det::sin(t)]).unwrap());
            let circle = BCurve::Circle {
                frame: Frame {
                    origin: [0.0; 3],
                    x_axis: [c, s, 0.0],
                    y_axis: [0.0, 0.0, 1.0],
                },
                radius,
            };
            let (e, along) = asm
                .add_edge(20 + k as u64, circle, [-FRAC_PI_2, FRAC_PI_2], ends)
                .unwrap();
            loops.push(Bound::Edges(vec![(e, along), (e, !along)]));
        }
        for (k, &(a, start)) in rims.iter().enumerate() {
            let (s, c) = det::sin_cos(a);
            let d = Vec3::new(c, s, 0.0);
            // `west` is the way the angle about the axis goes down; the circle's start is `start`
            // round from up towards it.
            let west = d.cross(up);
            let (sb, cb) = det::sin_cos(start);
            let x = up * cb + west * sb;
            let y = d.cross(x);
            let centre = d * h;
            let at = centre + x * r;
            let v = asm.add_vertex([at.x, at.y, at.z]).unwrap();
            let frame = Frame {
                origin: [centre.x, centre.y, centre.z],
                x_axis: [x.x, x.y, x.z],
                y_axis: [y.x, y.y, y.z],
            };
            let (e, along) = asm
                .add_edge(
                    30 + k as u64,
                    BCurve::Circle { frame, radius: r },
                    [0.0, std::f64::consts::TAU],
                    [v, v],
                )
                .unwrap();
            loops.push(Bound::Edges(vec![(e, !along)]));
        }
        let sphere = BSurface::Sphere {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius,
        };
        asm.add_face(2, sphere, loops, Some(outer), true).unwrap();
        // Only the new face has loops.
        asm.faces[0].loops.clear();
        asm
    };
    let between = 11.25_f64.to_radians();
    for (case, slits, rims, outer, want) in [
        (
            "a rim clear of the slit by 0.1",
            vec![0.0],
            vec![(reach + 0.1, between)],
            1,
            Some(0),
        ),
        (
            "a rim past the slit by 0.001 between samples",
            vec![0.0],
            vec![(reach - 0.001, between)],
            1,
            Some(1),
        ),
        (
            "a rim across the first of two slits",
            vec![0.0, PI],
            vec![(0.0, 0.0)],
            2,
            Some(1),
        ),
        (
            "a rim across the second of two slits",
            vec![0.0, PI],
            vec![(PI, 0.0)],
            2,
            Some(0),
        ),
        (
            "a rim across each of two slits",
            vec![0.0, PI],
            vec![(0.0, 0.0), (PI, 0.0)],
            2,
            Some(2),
        ),
    ] {
        let mut asm = face(&slits, &rims, outer);
        assert_eq!(asm.complete_slits(), Ok(0), "{case}");
        assert_eq!(asm.faces[1].outer, want, "{case}");
    }
}

/// A sphere face bounded by the sphere's own seam and by one more bound, a hole's round rim or a
/// point the face touches something at (#31933), keeps the axis the file gives it, which the seam
/// is a meridian of. Two round rims are latitudes of the sphere and turn its axis onto theirs;
/// turned onto a rim beside the seam, or onto the seam's own circle, the axis left the seam lying
/// across the sphere's parameters, and the face was refused.
#[test]
fn a_sphere_face_with_its_seam_and_one_more_bound_keeps_its_axis() {
    let (north, south) = ([0.0, 0.0, 10.5], [0.0, 0.0, -10.5]);
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    // The rim about +y and -y is on the axis of the seam's circle, the others are not.
    for d in [
        y,
        [0.0, -1.0, 0.0],
        [-1.0, 0.0, 0.0],
        [-0.6, 0.8, 0.0],
        [-0.48, 0.6, 0.64],
    ] {
        let (mut asm, bounds) = ball_with_pole_loop(north, &[(d, true)]);
        let [Bound::Vertex(top), rim] = bounds.as_slice() else {
            panic!("{bounds:?}")
        };
        let bottom = asm.add_vertex(south).unwrap();
        let touch = asm.add_vertex(d.map(|c| 10.5 * c)).unwrap();
        // The meridian through +x, from the south pole (angle -π/2) to the north.
        let circle = BCurve::Circle {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: x,
                y_axis: z,
            },
            radius: 10.5,
        };
        let quarter = std::f64::consts::FRAC_PI_2;
        let (e, along) = asm
            .add_edge(9, circle, [-quarter, quarter], [bottom, *top])
            .unwrap();
        let seam = Bound::Edges(vec![(e, along), (e, !along)]);
        let sphere = BSurface::Sphere {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: x,
                y_axis: y,
            },
            radius: 10.5,
        };
        for (case, bound) in [("a rim", rim.clone()), ("a point", Bound::Vertex(touch))] {
            let f = asm
                .add_face(2, sphere.clone(), vec![seam.clone(), bound], Some(0), true)
                .unwrap();
            assert_eq!(asm.faces[f as usize].surface, sphere, "{case} about {d:?}");
        }
    }
}

/// #40551: the detached seam from -z to +z through +x still belongs to the sphere when the
/// file writes its north pole just inside the +y opening and its south pole inside the -y
/// opening. It must reach the same frame-recovery rule as an attached seam, and regain its
/// outer mark before slit removal. This checks the dispatch and bound bookkeeping directly;
/// the STEP test with three blind bores checks the corresponding closed-form mass.
#[test]
fn a_separate_pole_to_pole_seam_recovers_its_safe_frame_and_outer_mark() {
    use std::f64::consts::FRAC_PI_2;
    let circle = BCurve::Circle {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 0.0, 1.0],
        },
        radius: 5.0,
    };
    check_separate_seam(circle, [-FRAC_PI_2, FRAC_PI_2]);
}

/// The same half circle as a rational spline of two quarters, on knots from 0.3 to 0.9. The end
/// of its last part comes out one rounding past the last knot, and the seam still counts.
#[test]
fn a_separate_spline_seam_whose_last_part_rounds_past_its_knots_recovers_its_frame() {
    let [lo, hi] = [0.3, 0.9];
    assert!(lo + (hi - lo) > hi, "the case needs the rounding");
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let homogeneous = vec![
        [0.0, 0.0, -5.0, 1.0],
        [5.0 * h, 0.0, -5.0 * h, h],
        [5.0, 0.0, 0.0, 1.0],
        [5.0 * h, 0.0, 5.0 * h, h],
        [0.0, 0.0, 5.0, 1.0],
    ];
    check_separate_seam(
        BCurve::RationalSpline {
            knots: vec![lo, lo, lo, 0.6, 0.6, hi, hi, hi],
            homogeneous,
        },
        [lo, hi],
    );
}

/// The ball of the two tests above, its seam along `meridian` from -z to +z through +x.
fn check_separate_seam(meridian: BCurve, interval: [f64; 2]) {
    let (x, z) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let mut asm = sphere_between_rims(&[
        ([-1.0, 0.0, 0.0], 24.0_f64.sqrt(), true),
        ([0.0, -1.0, 0.0], 21.0_f64.sqrt(), true),
        ([0.0, 1.0, 0.0], 24.0_f64.sqrt(), true),
    ]);
    let (south, north) = (
        asm.add_vertex([0.0, 0.0, -5.0]).unwrap(),
        asm.add_vertex([0.0, 0.0, 5.0]).unwrap(),
    );
    let (e, way) = asm
        .add_edge(10, meridian, interval, [south, north])
        .unwrap();
    let seam = Bound::Edges(vec![(e, way), (e, !way)]);
    let before: Vec<Bound> = std::iter::once(seam)
        .chain(asm.faces[0].loops.clone())
        .collect();
    asm.faces[0].loops = before.clone();
    asm.faces[0].outer = Some(0);
    let (s, c) = det::sin_cos(det::atan2(1.0, 24.0_f64.sqrt()) - 1e-3);
    let up = Vec3::new(0.0, c, s);
    let ey = up.cross(Vec3::from(x));
    asm.faces[0].surface = BSurface::Sphere {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: x,
            y_axis: [ey.x, ey.y, ey.z],
        },
        radius: 5.0,
    };
    asm.complete_slits().unwrap();
    assert_eq!(
        asm.faces[0].outer, None,
        "the seam is not a meridian of the written frame"
    );
    asm.complete_outsides(&[vec![(0, true)]]).unwrap();
    assert_eq!(
        asm.faces[0].loops, before,
        "recover the frame on the existing seam, retaining every rim"
    );
    assert_eq!(
        asm.faces[0].outer,
        Some(0),
        "the recovered seam must survive slit removal"
    );
    let BSurface::Sphere { frame, .. } = &asm.faces[0].surface else {
        panic!("sphere missing")
    };
    let axis = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis));
    assert!(
        axis.cross(Vec3::from(z)).len() < 1e-12,
        "the seam's poles define the safe axis"
    );
    assert_eq!(asm.drop_inner_slits(), Ok(0));
    assert_eq!(asm.faces[0].loops, before);
}

/// Add a full-turn horizontal circle edge of `radius` at height `z` about the z axis, with its
/// start/end vertex at angle `phase`.
fn add_circle_edge(
    asm: &mut Assembly<'_>,
    id: u64,
    radius: f64,
    z: f64,
    phase: f64,
) -> (u32, bool) {
    let (s, c) = det::sin_cos(phase);
    let v = asm.add_vertex([radius * c, radius * s, z]).unwrap();
    let circle = BCurve::Circle {
        frame: Frame {
            origin: [0.0, 0.0, z],
            x_axis: [c, s, 0.0],
            y_axis: [-s, c, 0.0],
        },
        radius,
    };
    asm.add_edge(id, circle, [0.0, std::f64::consts::TAU], [v, v])
        .unwrap()
}

/// #25900: a grooved shaft (r = 10, h = 20, groove rg = 6, g = 4 at z = 8..12) whose two outer
/// cylindrical lands are written as ONE face with four full-turn circle loops (in scrambled order,
/// and with shifted start angles on the upper land so `band_seam` splits a rim) splits into one
/// face per band and closes with the exact analytic volume π·r²·(h − g) + π·rg²·g = 1744π.
#[test]
fn a_grooved_shaft_with_two_lands_in_one_cylinder_face_splits_and_closes() {
    let mut asm = Assembly::new(1e-6, None);
    let (r, rg) = (10.0, 6.0);
    let (e0, a0) = add_circle_edge(&mut asm, 1, r, 0.0, 0.0);
    let (e1, a1) = add_circle_edge(&mut asm, 2, r, 8.0, 0.0);
    // Shifted vertex angle on the upper band exercises rim splitting on a split band face.
    let (e2, a2) = add_circle_edge(&mut asm, 3, r, 12.0, 0.0);
    let (e3, a3) = add_circle_edge(&mut asm, 4, r, 20.0, std::f64::consts::PI);
    let (eg0, ag0) = add_circle_edge(&mut asm, 5, rg, 8.0, 0.0);
    let (eg1, ag1) = add_circle_edge(&mut asm, 6, rg, 12.0, 0.0);

    let plane = |z: f64| BSurface::Plane {
        origin: [0.0, 0.0, z],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let cyl = |rad: f64| BSurface::Cylinder {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: rad,
    };

    // Loops on the single outer cylinder face given out of z order.
    let outer_loops = vec![
        Bound::Edges(vec![(e2, a2)]),
        Bound::Edges(vec![(e0, a0)]),
        Bound::Edges(vec![(e3, !a3)]),
        Bound::Edges(vec![(e1, !a1)]),
    ];
    let f_bot = asm
        .add_face(
            10,
            plane(0.0),
            vec![Bound::Edges(vec![(e0, a0)])],
            Some(0),
            false,
        )
        .unwrap();
    let f_top = asm
        .add_face(
            11,
            plane(20.0),
            vec![Bound::Edges(vec![(e3, a3)])],
            Some(0),
            true,
        )
        .unwrap();
    let f_g_lo = asm
        .add_face(
            12,
            plane(8.0),
            vec![
                Bound::Edges(vec![(e1, a1)]),
                Bound::Edges(vec![(eg0, !ag0)]),
            ],
            Some(0),
            true,
        )
        .unwrap();
    let f_g_hi = asm
        .add_face(
            13,
            plane(12.0),
            vec![
                Bound::Edges(vec![(e2, a2)]),
                Bound::Edges(vec![(eg1, !ag1)]),
            ],
            Some(0),
            false,
        )
        .unwrap();
    let f_g_fl = asm
        .add_face(
            14,
            cyl(rg),
            vec![
                Bound::Edges(vec![(eg0, ag0)]),
                Bound::Edges(vec![(eg1, !ag1)]),
            ],
            Some(0),
            true,
        )
        .unwrap();
    let f_outer = asm
        .add_face(15, cyl(r), outer_loops, Some(0), true)
        .unwrap();

    let shell = vec![
        (f_bot, true),
        (f_top, true),
        (f_g_lo, true),
        (f_g_hi, true),
        (f_g_fl, true),
        (f_outer, true),
    ];
    let solid = asm
        .finish(0, "grooved_shaft".into(), vec![shell], Kind::Solid)
        .unwrap();
    assert!(!solid.sheet, "must close as a solid");
    assert_eq!(
        solid.brep.faces.len(),
        7,
        "6 input faces become 7 after splitting the 2-band cylinder"
    );
    assert_eq!(
        solid.face_origin.iter().filter(|&&o| o == 15).count(),
        2,
        "both split bands keep face #15 origin"
    );
    assert!(
        solid
            .notes
            .iter()
            .any(|n| n.contains("1 faces on a periodic surface with several bands split")),
        "{:?}",
        solid.notes
    );
    let expected = std::f64::consts::PI * (r * r * 16.0 + rg * rg * 4.0);
    let vol = volume(&solid);
    assert!(
        (vol - expected).abs() <= 1e-6 * expected,
        "volume {vol} vs expected {expected}"
    );
}

/// The passes that measure every round face before its pcurves are made measure none once the read
/// is cancelled.
#[test]
fn a_cancelled_read_measures_no_round_face() {
    let mut asm = Assembly::new(1e-6, None);
    let rims = [0.0, 3.7].map(|z| add_circle_edge(&mut asm, 1, 2.3, z, 0.0));
    let frame = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    let loops = vec![
        Bound::Edges(vec![rims[0]]),
        Bound::Edges(vec![(rims[1].0, !rims[1].1)]),
    ];
    asm.add_face(
        1,
        BSurface::Cylinder { frame, radius: 2.3 },
        loops,
        Some(0),
        true,
    )
    .unwrap();
    let token = solidcore_ops::cancel::CancelToken::new();
    token.cancel();
    let cancelled = || "STEP import cancelled".to_owned();
    solidcore_ops::cancel::within(&token, || {
        assert_eq!(asm.add_seams(&mut [vec![(0, true)]]), Err(cancelled()));
        assert_eq!(
            (asm.split_long_wound_edges(), asm.turn_frames()),
            (Err(cancelled()), Err(cancelled()))
        );
    });
    assert_eq!(asm.add_seams(&mut [vec![(0, true)]]), Ok((1, 0)));
    assert_eq!(
        (asm.split_long_wound_edges(), asm.turn_frames()),
        (Ok(0), Ok(0))
    );
}

/// #25900: a three-band cylinder face with a rectangular window cutout inside the middle band
/// splits into three faces, assigns the window loop to the middle band alone, and adds a seam
/// clear of the window.
#[test]
fn a_three_band_cylinder_with_inner_window_assigns_window_to_its_band() {
    let mut asm = Assembly::new(1e-6, None);
    let r = 10.0;
    let (e0, a0) = add_circle_edge(&mut asm, 1, r, 0.0, 0.0);
    let (e1, a1) = add_circle_edge(&mut asm, 2, r, 4.0, 0.0);
    let (e2, a2) = add_circle_edge(&mut asm, 3, r, 6.0, 0.0);
    let (e3, a3) = add_circle_edge(&mut asm, 4, r, 10.0, 0.0);
    let (e4, a4) = add_circle_edge(&mut asm, 5, r, 12.0, 0.0);
    let (e5, a5) = add_circle_edge(&mut asm, 6, r, 16.0, 0.0);

    // A window on the middle band (z = 7..9, angle 0.5..1.0 rad), clockwise about the outward normal.
    let (t0, t1, z0, z1) = (0.5_f64, 1.0_f64, 7.0, 9.0);
    let pt = |t: f64, z: f64| {
        let (s, c) = det::sin_cos(t);
        [r * c, r * s, z]
    };
    let v00 = asm.add_vertex(pt(t0, z0)).unwrap();
    let v10 = asm.add_vertex(pt(t1, z0)).unwrap();
    let v11 = asm.add_vertex(pt(t1, z1)).unwrap();
    let v01 = asm.add_vertex(pt(t0, z1)).unwrap();
    let arc = |z: f64| BCurve::Circle {
        frame: Frame {
            origin: [0.0, 0.0, z],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: r,
    };
    let (w_bot, ab) = asm.add_edge(20, arc(z0), [t0, t1], [v00, v10]).unwrap();
    let (w_top, at) = asm.add_edge(21, arc(z1), [t0, t1], [v01, v11]).unwrap();
    let (w_lo, al) = asm
        .add_edge(
            22,
            BCurve::Line {
                start: pt(t0, z0),
                end: pt(t0, z1),
            },
            [0.0, 1.0],
            [v00, v01],
        )
        .unwrap();
    let (w_hi, ah) = asm
        .add_edge(
            23,
            BCurve::Line {
                start: pt(t1, z0),
                end: pt(t1, z1),
            },
            [0.0, 1.0],
            [v10, v11],
        )
        .unwrap();
    // Clockwise in (u, v): (t0,z0) -> (t0,z1) -> (t1,z1) -> (t1,z0) -> (t0,z0).
    let window = Bound::Edges(vec![(w_lo, al), (w_top, at), (w_hi, !ah), (w_bot, !ab)]);

    let cyl = BSurface::Cylinder {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: r,
    };
    let loops = vec![
        Bound::Edges(vec![(e0, a0)]),
        Bound::Edges(vec![(e1, !a1)]),
        Bound::Edges(vec![(e2, a2)]),
        Bound::Edges(vec![(e3, !a3)]),
        Bound::Edges(vec![(e4, a4)]),
        Bound::Edges(vec![(e5, !a5)]),
        window,
    ];
    let f = asm.add_face(1, cyl, loops, Some(0), true).unwrap();
    let solid = asm
        .finish(
            0,
            "three_bands".into(),
            vec![vec![(f, true)]],
            Kind::Open {
                voids: false,
                outer: true,
            },
        )
        .unwrap();
    assert_eq!(
        solid.brep.faces.len(),
        3,
        "three bands split into three faces"
    );
    let loop_counts: Vec<usize> = solid
        .brep
        .faces
        .iter()
        .map(|face| face.loops.len())
        .collect();
    assert_eq!(
        loop_counts,
        vec![1, 2, 1],
        "middle band carries the window hole, outer bands have 1 loop each"
    );
}

/// Faces with one circle each around a cylinder, which has no pole to close them at: one refusal
/// names all of them, and a band between two circles is not among them. One such face alone is
/// named as before.
#[test]
fn every_face_with_one_bound_around_an_open_surface_is_named_in_one_refusal() {
    let refusal = |faces: u64| {
        let mut asm = Assembly::new(1e-6, None);
        let cylinder = BSurface::Cylinder {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 3.0,
        };
        let (low, l) = add_circle_edge(&mut asm, 101, 3.0, -2.0, 0.0);
        let (high, h) = add_circle_edge(&mut asm, 102, 3.0, -1.0, 0.0);
        let band = vec![Bound::Edges(vec![(low, l)]), Bound::Edges(vec![(high, !h)])];
        let mut shell = vec![(
            asm.add_face(100, cylinder.clone(), band, None, true)
                .unwrap(),
            true,
        )];
        for k in 1..=faces {
            let (e, forward) = add_circle_edge(&mut asm, k, 3.0, k as f64, 0.0);
            shell.push((
                asm.add_face(
                    k,
                    cylinder.clone(),
                    vec![Bound::Edges(vec![(e, forward)])],
                    None,
                    true,
                )
                .unwrap(),
                true,
            ));
        }
        asm.add_seams(&mut [shell]).unwrap_err()
    };
    assert_eq!(
        refusal(1),
        "face #1: a face around an open surface of revolution with one bound"
    );
    let named = refusal(3);
    assert!(
        named.starts_with("face #1: a face around an open surface of revolution with one bound"),
        "{named}"
    );
    assert!(
        named.ends_with("(3 such faces: face #1, face #2, face #3)"),
        "{named}"
    );
}

/// The rim's winding and height range also come from its whole spline, even though it has no
/// analytic circle record. Construct it as the exact rational form of the upper circle.
#[test]
fn a_cone_band_with_a_rational_spline_rim_repairs_winding() {
    let mut asm = Assembly::new(1e-6, None);
    let (lower, lower_forward) = add_circle_edge(&mut asm, 1, 3.0, 0.0, 0.0);
    let (upper, upper_forward) = add_circle_edge(&mut asm, 2, 5.0, 2.0, 0.0);
    let edge = &mut asm.edges[upper as usize];
    let (curve, interval) = crate::kernel::form::curve(&edge.curve, edge.interval).unwrap();
    assert!(matches!(curve, BCurve::RationalSpline { .. }));
    edge.curve = curve;
    edge.interval = interval;

    let cone = BSurface::Cone {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius_at_origin: 3.0,
        half_angle: std::f64::consts::FRAC_PI_4,
    };
    let bounds = vec![
        Bound::Edges(vec![(lower, lower_forward)]),
        Bound::Edges(vec![(upper, upper_forward)]),
    ];
    let face = asm.add_face(3, cone, bounds, None, true).unwrap();
    assert_eq!(asm.add_seams(&mut [vec![(face, true)]]).unwrap(), (1, 0));
    assert_eq!(asm.inner_loops_turned, 1);
    assert_eq!(asm.faces[face as usize].loops.len(), 1);
}

/// #25900: a cone with an apex vertex loop and a mid-height groove (apex cap + upper band in one
/// conical face) splits into a pole cap and a band and closes with the exact analytic volume.
#[test]
fn a_grooved_cone_with_apex_cap_and_band_in_one_face_splits_and_closes() {
    let mut asm = Assembly::new(1e-6, None);
    // 45° cone opening along +z with apex at z = 0: radius(z) = z.
    // Apex cap z = 0..4, cylindrical groove z = 4..6 at r = 2, upper band z = 6..10.
    let rg = 2.0;
    let apex = asm.add_vertex([0.0, 0.0, 0.0]).unwrap();
    let (e4, a4) = add_circle_edge(&mut asm, 1, 4.0, 4.0, 0.0);
    let (e6, a6) = add_circle_edge(&mut asm, 2, 6.0, 6.0, 0.0);
    let (e10, a10) = add_circle_edge(&mut asm, 3, 10.0, 10.0, 0.0);
    let (eg4, ag4) = add_circle_edge(&mut asm, 4, rg, 4.0, 0.0);
    let (eg6, ag6) = add_circle_edge(&mut asm, 5, rg, 6.0, 0.0);

    let plane = |z: f64| BSurface::Plane {
        origin: [0.0, 0.0, z],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let cyl = BSurface::Cylinder {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: rg,
    };
    let cone = BSurface::Cone {
        frame: Frame {
            origin: [0.0, 0.0, 4.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius_at_origin: 4.0,
        half_angle: std::f64::consts::FRAC_PI_4,
    };

    let cone_loops = vec![
        Bound::Vertex(apex),
        Bound::Edges(vec![(e4, !a4)]),
        Bound::Edges(vec![(e6, a6)]),
        Bound::Edges(vec![(e10, !a10)]),
    ];
    let f_cone = asm.add_face(10, cone, cone_loops, Some(0), true).unwrap();
    let f_g_lo = asm
        .add_face(
            11,
            plane(4.0),
            vec![
                Bound::Edges(vec![(e4, a4)]),
                Bound::Edges(vec![(eg4, !ag4)]),
            ],
            Some(0),
            true,
        )
        .unwrap();
    let f_g_hi = asm
        .add_face(
            12,
            plane(6.0),
            vec![
                Bound::Edges(vec![(e6, a6)]),
                Bound::Edges(vec![(eg6, !ag6)]),
            ],
            Some(0),
            false,
        )
        .unwrap();
    let f_g_fl = asm
        .add_face(
            13,
            cyl,
            vec![
                Bound::Edges(vec![(eg4, ag4)]),
                Bound::Edges(vec![(eg6, !ag6)]),
            ],
            Some(0),
            true,
        )
        .unwrap();
    let f_top = asm
        .add_face(
            14,
            plane(10.0),
            vec![Bound::Edges(vec![(e10, a10)])],
            Some(0),
            true,
        )
        .unwrap();

    let shell = vec![
        (f_cone, true),
        (f_g_lo, true),
        (f_g_hi, true),
        (f_g_fl, true),
        (f_top, true),
    ];
    let solid = asm
        .finish(0, "grooved_cone".into(), vec![shell], Kind::Solid)
        .unwrap();
    assert!(!solid.sheet, "must close as a solid");
    assert_eq!(
        solid.brep.faces.len(),
        6,
        "5 input faces become 6 after splitting the cone into cap + band"
    );
    // Volume = cone(0..4) + cylinder(r=2, h=2) + frustum(r=6..10, h=4).
    let pi = std::f64::consts::PI;
    let expected = (pi / 3.0) * (64.0 + 4.0 * (36.0 + 60.0 + 100.0)) + pi * rg * rg * 2.0;
    let vol = volume(&solid);
    assert!(
        (vol - expected).abs() <= 1e-6 * expected,
        "volume {vol} vs expected {expected}"
    );
}

/// #25900: a torus face made of two bands around its axis — one of which wraps across v = 0 —
/// splits cleanly around its periodic tube parameter into two faces.
#[test]
fn a_torus_with_two_bands_in_one_face_splits_across_periodic_v() {
    let mut asm = Assembly::new(1e-6, None);
    let (major, minor) = (10.0, 3.0);
    let torus = BSurface::Torus {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        major_radius: major,
        minor_radius: minor,
        tube_start: 0.0,
    };
    let ring = |asm: &mut Assembly<'_>, id: u64, v: f64| {
        let (sv, cv) = det::sin_cos(v);
        add_circle_edge(asm, id, major + minor * cv, minor * sv, 0.0)
    };
    let q = std::f64::consts::FRAC_PI_4;
    // Band 0 wraps across v = 0: [-pi/4, +pi/4]. Band 1 is [3pi/4, 5pi/4].
    let (e0, a0) = ring(&mut asm, 1, -q);
    let (e1, a1) = ring(&mut asm, 2, q);
    let (e2, a2) = ring(&mut asm, 3, 3.0 * q);
    let (e3, a3) = ring(&mut asm, 4, 5.0 * q);
    let loops = vec![
        Bound::Edges(vec![(e0, a0)]),
        Bound::Edges(vec![(e1, !a1)]),
        Bound::Edges(vec![(e2, a2)]),
        Bound::Edges(vec![(e3, !a3)]),
    ];
    let f = asm.add_face(1, torus, loops, Some(0), true).unwrap();
    let solid = asm
        .finish(
            0,
            "torus_two_bands".into(),
            vec![vec![(f, true)]],
            Kind::Open {
                voids: false,
                outer: true,
            },
        )
        .unwrap();
    assert_eq!(
        solid.brep.faces.len(),
        2,
        "two torus bands split into two faces"
    );
    assert!(
        solid
            .notes
            .iter()
            .any(|n| n.contains("1 faces on a periodic surface with several bands split")),
        "{:?}",
        solid.notes
    );
}

/// #25900: overlapping, unpaired, mis-ordered, or ambiguous multi-band loop layouts keep their
/// typed `not supported yet: a face with several loops around its axis` refusal.
#[test]
fn invalid_multi_band_loop_layouts_are_refused() {
    let cyl = BSurface::Cylinder {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 10.0,
    };
    let run_circles = |spec: &[(f64, bool)]| -> R<Solid> {
        let mut asm = Assembly::new(1e-6, None);
        let mut loops = Vec::new();
        for (i, &(z, up)) in spec.iter().enumerate() {
            let (e, along) = add_circle_edge(&mut asm, i as u64 + 1, 10.0, z, 0.0);
            loops.push(Bound::Edges(vec![(e, if up { along } else { !along })]));
        }
        let f = asm.add_face(1, cyl.clone(), loops, Some(0), true)?;
        asm.finish(
            0,
            "bad".into(),
            vec![vec![(f, true)]],
            Kind::Open {
                voids: false,
                outer: true,
            },
        )
    };
    let check_refused = |label: &str, res: R<Solid>| {
        let err = res.expect_err(label);
        assert!(
            err.contains("not supported yet: a face with several loops around its axis"),
            "{label}: unexpected error: {err}"
        );
    };

    // Unpaired (+, -, +) on an open cylinder with no upper pole.
    check_refused(
        "unpaired +-+",
        run_circles(&[(0.0, true), (4.0, false), (6.0, true)]),
    );
    // Mis-ordered (+, +, -, -).
    check_refused(
        "mis-ordered ++--",
        run_circles(&[(0.0, true), (4.0, true), (6.0, false), (10.0, false)]),
    );
    // Leading - on open cylinder (-, +, -, +).
    check_refused(
        "leading - on cylinder",
        run_circles(&[(0.0, false), (4.0, true), (6.0, false), (10.0, true)]),
    );
    // Two same-sign loops (+, +) that nowhere meet bound one band (#36157); on one circle, none.
    assert_eq!(
        run_circles(&[(0.0, true), (10.0, true)])
            .unwrap()
            .brep
            .faces
            .len(),
        1
    );
    check_refused(
        "two +u loops on one circle",
        run_circles(&[(0.0, true), (0.0, true)]),
    );
    // Coincident rims at the same z = 4.
    check_refused(
        "coincident rims",
        run_circles(&[(0.0, true), (4.0, false), (4.0, true), (10.0, false)]),
    );

    // Overlapping v intervals: slanted ellipse rim z in [3, 7] overlapping next circle at z = 6.
    {
        let mut asm = Assembly::new(1e-6, None);
        let (e0, a0) = add_circle_edge(&mut asm, 1, 10.0, 0.0, 0.0);
        // Plane z = 5 + 0.2 * x cuts cylinder r = 10 in an ellipse with z in [3, 7].
        let s = det::sqrt(1.04_f64);
        let ex = [1.0 / s, 0.0, 0.2 / s];
        let ey = [0.0, 1.0, 0.0];
        let v_ell = asm.add_vertex([10.0, 0.0, 7.0]).unwrap();
        let ell = BCurve::Ellipse {
            frame: Frame {
                origin: [0.0, 0.0, 5.0],
                x_axis: ex,
                y_axis: ey,
            },
            radii: [10.0 * s, 10.0],
        };
        let (e1, a1) = asm
            .add_edge(2, ell, [0.0, std::f64::consts::TAU], [v_ell, v_ell])
            .unwrap();
        let (e2, a2) = add_circle_edge(&mut asm, 3, 10.0, 6.0, 0.0);
        let (e3, a3) = add_circle_edge(&mut asm, 4, 10.0, 10.0, 0.0);
        let loops = vec![
            Bound::Edges(vec![(e0, a0)]),
            Bound::Edges(vec![(e1, !a1)]),
            Bound::Edges(vec![(e2, a2)]),
            Bound::Edges(vec![(e3, !a3)]),
        ];
        let f = asm.add_face(1, cyl.clone(), loops, Some(0), true).unwrap();
        check_refused(
            "overlapping slanted rim",
            asm.finish(
                0,
                "overlap".into(),
                vec![vec![(f, true)]],
                Kind::Open {
                    voids: false,
                    outer: true,
                },
            ),
        );
    }

    // Non-winding hole lying in the groove [4.5, 5.5] or straddling a rim [3.5, 4.5].
    for (label, z0, z1) in [
        ("hole in groove", 4.5, 5.5),
        ("hole straddling rim", 3.5, 4.5),
    ] {
        let mut asm = Assembly::new(1e-6, None);
        let (e0, a0) = add_circle_edge(&mut asm, 1, 10.0, 0.0, 0.0);
        let (e1, a1) = add_circle_edge(&mut asm, 2, 10.0, 4.0, 0.0);
        let (e2, a2) = add_circle_edge(&mut asm, 3, 10.0, 6.0, 0.0);
        let (e3, a3) = add_circle_edge(&mut asm, 4, 10.0, 10.0, 0.0);
        let (t0, t1) = (0.5_f64, 1.0_f64);
        let pt = |t: f64, z: f64| {
            let (s, c) = det::sin_cos(t);
            [10.0 * c, 10.0 * s, z]
        };
        let v00 = asm.add_vertex(pt(t0, z0)).unwrap();
        let v10 = asm.add_vertex(pt(t1, z0)).unwrap();
        let v11 = asm.add_vertex(pt(t1, z1)).unwrap();
        let v01 = asm.add_vertex(pt(t0, z1)).unwrap();
        let arc = |z: f64| BCurve::Circle {
            frame: Frame {
                origin: [0.0, 0.0, z],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 10.0,
        };
        let (wb, ab) = asm.add_edge(10, arc(z0), [t0, t1], [v00, v10]).unwrap();
        let (wt, at) = asm.add_edge(11, arc(z1), [t0, t1], [v01, v11]).unwrap();
        let (wl, al) = asm
            .add_edge(
                12,
                BCurve::Line {
                    start: pt(t0, z0),
                    end: pt(t0, z1),
                },
                [0.0, 1.0],
                [v00, v01],
            )
            .unwrap();
        let (wh, ah) = asm
            .add_edge(
                13,
                BCurve::Line {
                    start: pt(t1, z0),
                    end: pt(t1, z1),
                },
                [0.0, 1.0],
                [v10, v11],
            )
            .unwrap();
        let hole = Bound::Edges(vec![(wl, al), (wt, at), (wh, !ah), (wb, !ab)]);
        let loops = vec![
            Bound::Edges(vec![(e0, a0)]),
            Bound::Edges(vec![(e1, !a1)]),
            Bound::Edges(vec![(e2, a2)]),
            Bound::Edges(vec![(e3, !a3)]),
            hole,
        ];
        let f = asm.add_face(1, cyl.clone(), loops, Some(0), true).unwrap();
        check_refused(
            label,
            asm.finish(
                0,
                "hole".into(),
                vec![vec![(f, true)]],
                Kind::Open {
                    voids: false,
                    outer: true,
                },
            ),
        );
    }
}

/// Two rims winding alike bound a band only where they are the face's only loops and apart
/// (#36157): otherwise the face keeps its typed refusal. On a cylinder, and on an elliptic spline
/// closed around u (semi-axes 3 and 2), above a rim at z = 0:
/// - a rim in the plane z = 1 - x/3, which touches the first at (3, 0, 0). Its vertex is a 32nd of
///   a turn on from there, so the 16 samples of its turn lie either side of the touch, none nearer
///   than 1 - cos(π/16) = 0.019;
/// - a rim half the tolerance above the first;
/// - a rim at z = 2 with a third one winding the same way between them.
#[test]
fn two_rims_winding_alike_that_meet_or_have_a_third_are_refused() {
    use std::f64::consts::{PI, TAU};
    let cylinder = BSurface::Cylinder {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 3.0,
    };
    let (mut oval, _) =
        crate::kernel::form::surface_within(&cylinder, [[0.0, TAU], [0.0, 2.0]], 0.0).unwrap();
    let BSurface::RationalSpline { homogeneous, .. } = &mut oval else {
        panic!("{oval:?}")
    };
    for point in homogeneous.iter_mut().flatten() {
        point[1] *= 2.0 / 3.0;
    }
    // A rim's height and its rise towards -x (over the semi-axis 3), and where its vertex is.
    let level = |z: f64| (z, 0.0, 0.0);
    let touching = (1.0, 1.0, PI / 16.0);
    for (wall, y) in [(&cylinder, 3.0), (&oval, 2.0)] {
        for forward in [true, false] {
            let seams = |rims: &[(f64, f64, f64)]| {
                let mut asm = Assembly::new(1e-6, None);
                let mut loops = Vec::new();
                for (i, &(z, rise, start)) in rims.iter().enumerate() {
                    let (s, c) = det::sin_cos(start);
                    let v = asm.add_vertex([3.0 * c, y * s, z - rise * c]).unwrap();
                    let long = det::sqrt(9.0 + rise * rise);
                    let frame = Frame {
                        origin: [0.0, 0.0, z],
                        x_axis: [3.0 / long, 0.0, -rise / long],
                        y_axis: [0.0, 1.0, 0.0],
                    };
                    let rim = BCurve::Ellipse {
                        frame,
                        radii: [long, y],
                    };
                    let (e, along) = asm
                        .add_edge(i as u64 + 1, rim, [start, start + TAU], [v, v])
                        .unwrap();
                    loops.push(Bound::Edges(vec![(e, along == forward)]));
                }
                let face = asm.add_face(9, wall.clone(), loops, None, true).unwrap();
                asm.add_seams(&mut [vec![(face, true)]])
            };
            assert_eq!(
                seams(&[level(0.0), level(2.0)]),
                Ok((1, 0)),
                "apart, forward {forward}"
            );
            for (what, rims) in [
                ("touching between samples", vec![level(0.0), touching]),
                ("within the tolerance", vec![level(0.0), level(5e-7)]),
                ("a third loop", vec![level(0.0), level(2.0), level(1.0)]),
            ] {
                let refused = seams(&rims).expect_err(what);
                assert!(
                    refused
                        .contains("not supported yet: a face with several loops around its axis"),
                    "{what}, forward {forward}: {refused}"
                );
            }
        }
    }
}

/// How far back along its line each edge of [`far_held_box`] is held: 1 km, as a producer that
/// measures a line's parameter from any point on it (OCCT, so FreeCAD) can hold a short edge.
const FAR: f64 = 1.0e6;

/// The 10 x 20 x 30 mm box, every edge on a line held from a point [`FAR`] back along it, at
/// parameters `[FAR, FAR + length]` with a unit direction: the line's `start` 1 km off the box
/// and its `end` 1 mm on from there. Assembled with [`Assembly::anchoring_lines`] (as the file
/// readers assemble) when `anchoring`, else as given.
fn far_held_box(anchoring: bool) -> R<Solid> {
    let tol = 1e-6;
    let mut asm = if anchoring {
        Assembly::new(tol, None).anchoring_lines()
    } else {
        Assembly::new(tol, None)
    };
    let mut vertices = Vec::new();
    for c in 0..8 {
        vertices.push(asm.add_vertex(corner(c))?);
    }
    let mut edges: HashMap<(usize, usize), u32> = HashMap::new();
    let mut faces = Vec::new();
    for (f, (corners, u_axis, v_axis)) in FACES.into_iter().enumerate() {
        let mut uses = Vec::new();
        for k in 0..4 {
            let (i, j) = (corners[k], corners[(k + 1) % 4]);
            let key = (i.min(j), i.max(j));
            let e = match edges.get(&key) {
                Some(e) => *e,
                None => {
                    let (p, q) = (corner(key.0), corner(key.1));
                    let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
                    let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    let unit = d.map(|x| x / length);
                    let start = [
                        p[0] - FAR * unit[0],
                        p[1] - FAR * unit[1],
                        p[2] - FAR * unit[2],
                    ];
                    let end = [start[0] + unit[0], start[1] + unit[1], start[2] + unit[2]];
                    let (e, along) = asm.add_edge(
                        key.0 as u64 * 8 + key.1 as u64,
                        BCurve::Line { start, end },
                        [FAR, FAR + length],
                        [vertices[key.0], vertices[key.1]],
                    )?;
                    assert!(along, "the far-held line runs from the edge's first vertex");
                    edges.insert(key, e);
                    e
                }
            };
            uses.push((e, i == key.0));
        }
        let plane = BSurface::Plane {
            origin: corner(corners[0]),
            u_axis,
            v_axis,
        };
        faces.push((
            asm.add_face(f as u64, plane, vec![Bound::Edges(uses)], Some(0), true)?,
            true,
        ));
    }
    asm.finish(0, "far".into(), vec![faces], Kind::Solid)
}

/// The rigid motion `p ↦ R p + t` of a turn by `angle` about the unit `axis` (Rodrigues).
fn turn(axis: [f64; 3], angle: f64, t: [f64; 3]) -> impl Fn([f64; 3]) -> [f64; 3] + Copy {
    let n = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    let [x, y, z] = axis.map(|a| a / n);
    let (s, c) = det::sin_cos(angle);
    let k = 1.0 - c;
    let r = [
        [c + x * x * k, x * y * k - z * s, x * z * k + y * s],
        [y * x * k + z * s, c + y * y * k, y * z * k - x * s],
        [z * x * k - y * s, z * y * k + x * s, c + z * z * k],
    ];
    move |p: [f64; 3]| {
        let q = r.map(|row| row[0] * p[0] + row[1] * p[1] + row[2] * p[2]);
        [q[0] + t[0], q[1] + t[1], q[2] + t[2]]
    }
}

/// `brep` moved by `point` (a rigid motion) as a placement moves a record: every point and
/// control point moved, every axis turned, every parameter, pcurve and tolerance kept. Only the
/// geometry a box of planes and lines has is moved; anything else fails the test.
fn moved(
    brep: &solidcore_record::brep::Brep,
    point: impl Fn([f64; 3]) -> [f64; 3] + Copy,
) -> solidcore_record::brep::Brep {
    let origin = point([0.0; 3]);
    let axis = |a: [f64; 3]| {
        let p = point(a);
        [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]]
    };
    let curve = |c: &BCurve| match c {
        BCurve::Line { start, end } => BCurve::Line {
            start: point(*start),
            end: point(*end),
        },
        BCurve::Spline { knots, points } => BCurve::Spline {
            knots: knots.clone(),
            points: points.iter().map(|p| point(*p)).collect(),
        },
        other => panic!("a box edge on {other:?}"),
    };
    let surface = |s: &BSurface| match s {
        BSurface::Plane {
            origin,
            u_axis,
            v_axis,
        } => BSurface::Plane {
            origin: point(*origin),
            u_axis: axis(*u_axis),
            v_axis: axis(*v_axis),
        },
        BSurface::Spline {
            u_knots,
            v_knots,
            points,
        } => BSurface::Spline {
            u_knots: u_knots.clone(),
            v_knots: v_knots.clone(),
            points: points
                .iter()
                .map(|row| row.iter().map(|p| point(*p)).collect())
                .collect(),
        },
        other => panic!("a box face on {other:?}"),
    };
    let mut out = brep.clone();
    for v in &mut out.vertices {
        v.point = point(v.point);
    }
    for e in &mut out.edges {
        e.curve = curve(&e.curve);
        e.nurbs = e.nurbs.as_deref().map(|n| curve(n).into());
    }
    for f in &mut out.faces {
        f.surface = surface(&f.surface);
        f.nurbs = f.nurbs.as_deref().map(|n| surface(n).into());
    }
    out
}

/// A small turn and a move, as a part of an assembly is placed: half a degree about (1, 2, 3),
/// which mixes every coordinate, and a move of the size a placement in a printer has.
fn placed(brep: &solidcore_record::brep::Brep) -> solidcore_record::brep::Brep {
    moved(
        brep,
        turn(
            [1.0, 2.0, 3.0],
            0.5f64.to_radians(),
            [148.881340961796, -122.572491537812, 169.47097972195],
        ),
    )
}

/// Regression (a FreeCAD motor of a Voron V0 dropped from its assembly on reopen): a box whose
/// edges lie on lines held from 1 km away, imported and then placed by a small turn, is still a
/// record its own check takes. Held from that far, each of the line's two points rounds by up to
/// ε · 1 km whenever the record is moved, and the parameter (10⁶) carries that rounding into the
/// edge: placed as assembled before the fix, the record's edges miss their vertices by about
/// 10⁻⁴ mm, a hundred times the 10⁻⁶ mm the record holds them to, and the reader refuses it.
/// Re-held from each edge's own start as it is added, the same placement keeps them within it.
#[test]
fn a_box_on_lines_held_from_1_km_still_agrees_with_itself_once_placed() {
    // As given (no anchoring), the defect: the record agrees with itself where it was made...
    let given = far_held_box(false).unwrap();
    solidcore_ops::record_check::validate(&given.brep).unwrap();
    solidcore_ops::record_check::agreement(&given.brep).unwrap();
    // ...and a small turn throws its edges off their vertices.
    solidcore_ops::record_check::agreement(&placed(&given.brep))
        .expect_err("placed, the far-held box's record disagrees");

    // As the readers assemble it, every edge is held from its own start...
    let read = far_held_box(true).unwrap();
    assert_eq!(
        (
            read.brep.faces.len(),
            read.brep.edges.len(),
            read.brep.vertices.len()
        ),
        (6, 12, 8)
    );
    for e in &read.brep.edges {
        let BCurve::Line { start, .. } = e.curve else {
            panic!("{:?}", e.curve)
        };
        let at = read.brep.vertices[e.vertices[0] as usize].point;
        assert!(
            (0..3)
                .map(|i| (start[i] - at[i]) * (start[i] - at[i]))
                .sum::<f64>()
                .sqrt()
                < 1e-9,
            "the line starts at the edge's first vertex: {start:?} {at:?}"
        );
        assert_eq!(e.interval[0], 0.0, "{:?}", e.interval);
        assert!(
            [10.0, 20.0, 30.0]
                .iter()
                .any(|l| (e.interval[1] - l).abs() < 1e-9),
            "the edge's length is its interval: {:?}",
            e.interval
        );
    }
    solidcore_ops::record_check::validate(&read.brep).unwrap();
    solidcore_ops::record_check::agreement(&read.brep).unwrap();
    // ...the box is the one given, corner for corner...
    for (a, b) in read.brep.vertices.iter().zip(&given.brep.vertices) {
        assert_eq!(a.point, b.point);
    }
    // ...and placed by the same turn its record still agrees with itself.
    let placed_read = placed(&read.brep);
    solidcore_ops::record_check::validate(&placed_read).unwrap();
    if let Err(e) = solidcore_ops::record_check::agreement(&placed_read) {
        panic!("placed, the re-held box's record disagrees: {e}");
    }
}

/// [`anchored_line`] re-holds only a line held so far off that a move would round it into the
/// edge: one held from its own start, one a few metres off, and any other curve stay as given.
#[test]
fn only_a_line_held_from_far_off_is_held_again() {
    let tol = 1e-6;
    let line = |s: [f64; 3], e: [f64; 3]| BCurve::Line { start: s, end: e };
    // Held from its start, and from 1 m back: as given.
    assert!(anchored_line(&line([0.0; 3], [1.0, 0.0, 0.0]), [0.0, 10.0], tol).is_none());
    assert!(anchored_line(
        &line([-1000.0, 0.0, 0.0], [-999.0, 0.0, 0.0]),
        [1000.0, 1010.0],
        tol
    )
    .is_none());
    // Not a line, or not a finite forward interval: as given.
    let circle = BCurve::Circle {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 5.0,
    };
    assert!(anchored_line(&circle, [FAR, FAR + 1.0], tol).is_none());
    assert!(anchored_line(
        &line([-FAR, 0.0, 0.0], [-FAR + 1.0, 0.0, 0.0]),
        [FAR, f64::INFINITY],
        tol
    )
    .is_none());
    assert!(anchored_line(
        &line([-FAR, 0.0, 0.0], [-FAR + 1.0, 0.0, 0.0]),
        [FAR + 1.0, FAR],
        tol
    )
    .is_none());
    // Held from 1 km back with a 2 mm direction (so t runs over half the length): held from the
    // point at t0, the same direction, over [0, t1 - t0].
    let (curve, interval) = anchored_line(
        &line([-2.0 * FAR, 5.0, 0.0], [-2.0 * FAR + 2.0, 5.0, 0.0]),
        [FAR, FAR + 5.0],
        tol,
    )
    .expect("held again");
    assert_eq!(interval, [0.0, 5.0]);
    assert_eq!(curve, line([0.0, 5.0, 0.0], [2.0, 5.0, 0.0]));
}

/// Held again, a line is the edge it was: on an oblique line at a negative parameter (as the
/// motor's edge was held, 705 m off) every point of the edge stays where the given line put it
/// and the direction is the given one. Where holding it again would itself round the edge past
/// the share it is for, it is kept as given: a parameter so large its direction rounds away, and
/// a direction so small against its points that its rounding grows across a long interval.
#[test]
fn a_line_held_again_keeps_its_points_or_is_kept_as_given() {
    let tol = 1e-6;
    let line = |s: [f64; 3], e: [f64; 3]| BCurve::Line { start: s, end: e };
    let at = |s: [f64; 3], d: [f64; 3], t: f64| -> [f64; 3] {
        [s[0] + d[0] * t, s[1] + d[1] * t, s[2] + d[2] * t]
    };
    let gap = |p: [f64; 3], q: [f64; 3]| {
        ((p[0] - q[0]) * (p[0] - q[0])
            + (p[1] - q[1]) * (p[1] - q[1])
            + (p[2] - q[2]) * (p[2] - q[2]))
            .sqrt()
    };
    let (s, d) = (
        [148.881340961796, -122.572491537812, 169.47097972195],
        [0.36, -0.48, 0.8],
    );
    let e = at(s, d, 1.0);
    let (t0, t1) = (-705703.881332668, -705703.881332668 + 0.14);
    let (curve, interval) = anchored_line(&line(s, e), [t0, t1], tol).expect("held again");
    let BCurve::Line {
        start: from,
        end: to,
    } = curve
    else {
        panic!("{curve:?}")
    };
    let held = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    // The direction is the given one up to the rounding of `from + direction` at `from`'s size.
    let reach = gap(from, [0.0; 3]);
    assert!(
        gap(held, [e[0] - s[0], e[1] - s[1], e[2] - s[2]]) <= 4.0 * f64::EPSILON * reach,
        "its direction: {held:?}"
    );
    assert!(
        (interval[1] - (t1 - t0)).abs() < 1e-12 && interval[0] == 0.0,
        "{interval:?}"
    );
    for k in 0..=4 {
        let u = interval[1] * f64::from(k) / 4.0;
        assert!(
            gap(
                at(from, held, u),
                at(s, [e[0] - s[0], e[1] - s[1], e[2] - s[2]], t0 + u)
            ) <= 0.01 * tol,
            "at {u}"
        );
    }
    // A 2 mm edge at t = 1e16 with a unit direction: from + direction rounds back onto from.
    assert!(anchored_line(&line([0.0; 3], [1.0, 0.0, 0.0]), [1e16, 1e16 + 2.0], tol).is_none());
    // A 1e-12 mm direction on points 1 km out over t up to 1.1e14: held again, its end would move
    // 0.05 mm.
    assert!(anchored_line(
        &line([0.0, 1e6, 0.0], [1e-12, 1e6, 0.0]),
        [1e14, 1.1e14],
        tol
    )
    .is_none());
    // Held at t ≈ −1e9, the rounded ends agree exactly with the given line's, yet the lines'
    // stored ends differ by 1.2e-8 and 1.4e-8 mm in exact arithmetic, past the 1e-8 share: the
    // bound, which counts every rounding of holding it anew, keeps it as given.
    let (s, e) = ([148.881340961796, 0.0, 0.0], [149.24134096179603, 0.0, 0.0]);
    assert!(anchored_line(&line(s, e), [-1e9, -999999999.86], tol).is_none());
    // The same line over the motor's interval is still held anew.
    assert!(anchored_line(&line(s, e), [t0, t1], tol).is_some());
}

/// A caller that gives pcurves on an edge's own parameters cannot give them on an edge whose
/// line was held again: those parameters are gone. The readers that hold lines again make every
/// pcurve after the edges are added; a caller giving pcurves is refused rather than misread.
#[test]
fn pcurves_are_not_taken_on_an_edge_whose_line_was_held_again() {
    let mut asm = Assembly::new(1e-6, None).anchoring_lines();
    let v: Vec<u32> = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ]
    .into_iter()
    .map(|p| asm.add_vertex(p).unwrap())
    .collect();
    let mut uses = Vec::new();
    let mut pcurves = Vec::new();
    for k in 0..4 {
        let (a, b) = (k, (k + 1) % 4);
        let (p, q) = (
            [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]][a],
            [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]][b],
        );
        let d = [(q[0] - p[0]) / 10.0, (q[1] - p[1]) / 10.0];
        let start = [p[0] - FAR * d[0], p[1] - FAR * d[1], 0.0];
        let curve = BCurve::Line {
            start,
            end: [start[0] + d[0], start[1] + d[1], 0.0],
        };
        let (e, along) = asm
            .add_edge(k as u64, curve, [FAR, FAR + 10.0], [v[a], v[b]])
            .unwrap();
        uses.push((e, along));
        pcurves.push(Some(Curve2::Spline {
            knots: vec![FAR, FAR, FAR + 10.0, FAR + 10.0],
            points: vec![p, q],
        }));
    }
    let plane = BSurface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let refused = asm
        .add_face_with_pcurves(
            0,
            plane,
            vec![Bound::Edges(uses)],
            Some(0),
            true,
            vec![pcurves],
        )
        .expect_err("pcurves on the old parameters");
    assert!(refused.contains("held from its own start"), "{refused}");
}

#[test]
fn whole_spline_refusals_leave_no_partial_seam_or_repair_note() {
    let tol = 1e-6;
    let patch = |height, drift| BSurface::Spline {
        u_knots: vec![2., 2., 3., 5., 6., 6.],
        v_knots: vec![-1., -1., 0., 1., 1.],
        points: vec![
            vec![[0., 0., 0.], [1., 0., 0.5], [0., 0., height]],
            vec![[drift, 0., 0.], [-1., 1., 0.5], [0., 0., height]],
            vec![[0., 0., 0.], [-1., -1., 0.5], [0., 0., height]],
            vec![[0., 0., 0.], [1. + tol / 2., 0., 0.5], [0., 0., height]],
        ],
    };
    let mut asm = Assembly::new(tol, None);
    let wrong = asm.add_vertex([1., 0., 0.5]).unwrap();
    for (s, bounds) in [
        (patch(1., 2. * tol), vec![]),
        (patch(0., 0.), vec![]),
        (patch(1., 0.), vec![Bound::Vertex(wrong)]),
    ] {
        assert!(asm.whole_spline(&s, &bounds).is_err());
        assert_eq!(
            (asm.vertices.len(), asm.edges.len(), asm.splines_closed),
            (1, 0, 0)
        );
        assert_eq!(asm.seam_repair_beyond_tolerance, 0.);
    }
    let (bounds, repaired) = asm.whole_spline(&patch(1., tol / 2.), &[]).unwrap();
    let face = asm
        .add_face(1, repaired.unwrap(), bounds, None, true)
        .unwrap();
    assert_eq!(asm.splines_closed, 1);
    assert_eq!(asm.edges[0].interval, [-1., 1.]);
    let BSurface::Spline { points, .. } = &asm.faces[face as usize].surface else {
        panic!("polynomial")
    };
    assert!(points.iter().all(|r| r[0] == [0.; 3]));
    assert_eq!(points.first(), points.last());
}

#[test]
fn spline_seam_counts_repairs_and_keeps_the_largest_bound_in_any_order() {
    let patch = |size: f64| {
        let mut rows = Vec::new();
        for (i, x) in [1., -1., 1.].into_iter().enumerate() {
            let w = if i == 2 { 1. + 5e-10 } else { 1. };
            rows.push(vec![
                [0., 0., 0., 1.],
                [size * x, 0., size, 1.],
                [0., 0., 2. * size * w, w],
            ]);
        }
        BSurface::RationalSpline {
            u_knots: vec![0., 0., 1., 2., 2.],
            v_knots: vec![0., 0., 1., 2., 2.],
            homogeneous: rows,
        }
    };
    for sizes in [[1., 2., 1000., 500.], [500., 1000., 2., 1.]] {
        let mut asm = Assembly::new(1e-7, None);
        for size in sizes {
            let (_, closed) = asm.whole_spline(&patch(size), &[]).unwrap();
            let (_, again) = asm.whole_spline(&closed.unwrap(), &[]).unwrap();
            assert!(again.is_none());
        }
        assert_eq!(asm.splines_closed, 2);
        // The stored pole also moves by the rounding residual of 2000*w divided by w.
        let w = 1.0_f64 + 5e-10;
        let residual = w.mul_add(2000., -(2000. * w)).abs() / w;
        let expected = 2000. * std::f64::consts::SQRT_2 * (w - 1.) + residual;
        let bound = asm.seam_repair_beyond_tolerance;
        assert!(
            bound >= expected && bound <= expected * (1. + 64. * f64::EPSILON),
            "{bound} vs {expected}"
        );
    }
}

#[test]
fn whole_spline_requires_all_sides_to_be_accounted_for() {
    // A piecewise linear square swept between two poles. Opening either end leaves
    // a rim, and opening the square leaves an unpaired side even with both poles.
    let mut asm = Assembly::new(1e-6, None);
    let surface = |open: bool, south: bool, north: bool| {
        let mut points = Vec::new();
        for i in [0, 1, 3, 2, usize::from(open)] {
            let [x, y, _] = corner(i);
            let end = |pole, z| if pole { [5.0, 5.0, z] } else { [x, y, z] };
            points.push(vec![end(south, -5.0), [x, y, 0.0], end(north, 5.0)]);
        }
        BSurface::Spline {
            u_knots: vec![0., 0., 1., 2., 3., 4., 4.],
            v_knots: vec![0., 0., 1., 2., 2.],
            points,
        }
    };
    for (open, south, north) in [
        (true, true, true),
        (false, false, true),
        (false, true, false),
        (false, false, false),
    ] {
        assert!(asm.whole_spline(&surface(open, south, north), &[]).is_err());
        assert!(asm.edges.is_empty() && asm.vertices.is_empty());
    }
    assert!(asm.whole_spline(&surface(false, true, true), &[]).is_ok());
    assert_eq!((asm.edges.len(), asm.vertices.len()), (1, 2));
}
