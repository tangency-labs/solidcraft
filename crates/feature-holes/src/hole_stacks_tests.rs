//! Tests for [`super`]: bores read from a record's faces, and the stacks among bodies' bores.
//! Every expected value is derived by hand from the fixture's geometry.

use cad_values::Vec3;
use solidcore_record::brep::{Brep, Curve, Curve2, Edge, Face, Frame, Loop, OrientedEdge, OrientedFace, Shell, Surface};

use super::{Bore, Options, Slot, bores, stacks};

/// A frame at `origin` with x and y the world's, so z is the world's +z.
fn frame(origin: [f64; 3]) -> Frame {
    Frame { origin, x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }
}

/// The face's use of `edge`, with a pcurve spanning `v0` to `v1` (a rim's, `v0 == v1`).
fn use_of(edge: u32, v0: f64, v1: f64) -> OrientedEdge {
    OrientedEdge { edge, forward: true, pcurve: Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0, v0], [0.0, v1]] } }
}

fn edge_of(curve: Curve, interval: [f64; 2]) -> Edge {
    Edge { curve, nurbs: None, interval, vertices: [0, 0], tolerance: 0.0, uses: Vec::new() }
}

fn line_edge(start: [f64; 3], end: [f64; 3]) -> Edge {
    edge_of(Curve::Line { start, end }, [0.0, 1.0])
}

/// A record of `edges` and `faces`, every face used by one shell against its natural normal
/// (the material outside its surface).
fn shelled(edges: Vec<Edge>, faces: Vec<Face>) -> Brep {
    let used = (0..faces.len() as u32).map(|face| OrientedFace { face, forward: false }).collect();
    Brep {
        version: 1,
        tolerance: 1e-6,
        regions: Vec::new(),
        shells: vec![Shell::Faces { faces: used, wires: Vec::new() }],
        faces,
        edges,
        vertices: Vec::new(),
    }
}

/// A circle of `radius` about `origin`'s z, from `interval`'s min to its max.
fn arc_edge(origin: [f64; 3], radius: f64, interval: [f64; 2]) -> Edge {
    edge_of(Curve::Circle { frame: frame(origin), radius }, interval)
}

/// A record of one round hole: a 2 mm plate with a Ø5 hole through it, the wall one cylinder
/// face with a seam (this face's loop uses it twice) and closed rims.
fn round_hole() -> Brep {
    let seam = line_edge([2.5, 0.0, 0.0], [2.5, 0.0, 2.0]);
    let bottom = arc_edge([0.0, 0.0, 0.0], 2.5, [0.0, std::f64::consts::TAU]);
    let top = arc_edge([0.0, 0.0, 2.0], 2.5, [0.0, std::f64::consts::TAU]);
    let face = Face {
        nurbs: None,
        surface: Surface::Cylinder { frame: frame([0.0, 0.0, 0.0]), radius: 2.5 },
        domain: [[0.0, std::f64::consts::TAU * 2.5], [0.0, 2.0]],
        loops: vec![Loop::Edges { edges: vec![use_of(1, 0.0, 0.0), use_of(0, 0.0, 2.0), use_of(2, 2.0, 2.0), use_of(0, 0.0, 2.0)] }],
    };
    shelled(vec![seam, bottom, top], vec![face])
}

#[test]
fn circular_rims_give_depth_in_either_face_parameter_order() {
    let mut record = round_hole();
    for swapped in [false, true] {
        let holes = bores(&record).unwrap();
        assert_eq!(holes.len(), 1, "{holes:?}");
        assert_eq!(holes[0].t, [0.0, 2.0], "swapped={swapped}: {holes:?}");
        let f = &mut record.faces[0];
        f.domain.swap(0, 1);
        for lp in &mut f.loops {
            let Loop::Edges { edges } = lp else { continue };
            for edge in edges {
                if let Curve2::Spline { points, .. } = &mut edge.pcurve {
                    for point in points {
                        point.swap(0, 1);
                    }
                }
            }
        }
    }
}

/// A record of one obround slot: two half-cylinder ends, Ø6 and 3 mm thick, their centres 6 mm
/// apart along +y, so the slot is 12 mm long overall. The end at the origin bulges −y, the end
/// at (0, 6, 0) bulges +y.
fn slot() -> Brep {
    let face = |origin: [f64; 3], uses: [u32; 4]| Face {
        nurbs: None,
        surface: Surface::Cylinder { frame: frame(origin), radius: 3.0 },
        domain: [[0.0, std::f64::consts::PI * 3.0], [0.0, 3.0]],
        loops: vec![Loop::Edges {
            edges: vec![use_of(uses[0], 0.0, 3.0), use_of(uses[1], 0.0, 3.0), use_of(uses[2], 0.0, 0.0), use_of(uses[3], 3.0, 3.0)],
        }],
    };
    shelled(
        vec![
            // The end at the origin, bulging −y: sides at angles 0 and π, arcs from π to 2π.
            line_edge([3.0, 0.0, 0.0], [3.0, 0.0, 3.0]),
            line_edge([-3.0, 0.0, 0.0], [-3.0, 0.0, 3.0]),
            arc_edge([0.0, 0.0, 0.0], 3.0, [std::f64::consts::PI, std::f64::consts::TAU]),
            arc_edge([0.0, 0.0, 3.0], 3.0, [std::f64::consts::PI, std::f64::consts::TAU]),
            // The end at (0, 6, 0), bulging +y: arcs from 0 to π.
            line_edge([3.0, 6.0, 0.0], [3.0, 6.0, 3.0]),
            line_edge([-3.0, 6.0, 0.0], [-3.0, 6.0, 3.0]),
            arc_edge([0.0, 6.0, 0.0], 3.0, [0.0, std::f64::consts::PI]),
            arc_edge([0.0, 6.0, 3.0], 3.0, [0.0, std::f64::consts::PI]),
        ],
        vec![face([0.0, 0.0, 0.0], [0, 1, 2, 3]), face([0.0, 6.0, 0.0], [4, 5, 6, 7])],
    )
}

/// A record of one countersunk hole: the wall (Ø5) from z = 0 to 0.5, and above it a 90°
/// countersink from Ø5 to Ø8 at the top face z = 2, which the wall's extent runs through.
fn countersink() -> Brep {
    let seam = line_edge([2.5, 0.0, 0.0], [2.5, 0.0, 0.5]);
    let bottom = arc_edge([0.0, 0.0, 0.0], 2.5, [0.0, std::f64::consts::TAU]);
    let mid = arc_edge([0.0, 0.0, 0.5], 2.5, [0.0, std::f64::consts::TAU]);
    let wall = Face {
        nurbs: None,
        surface: Surface::Cylinder { frame: frame([0.0, 0.0, 0.0]), radius: 2.5 },
        domain: [[0.0, std::f64::consts::TAU * 2.5], [0.0, 0.5]],
        loops: vec![Loop::Edges { edges: vec![use_of(1, 0.0, 0.0), use_of(0, 0.0, 0.5), use_of(2, 0.5, 0.5), use_of(0, 0.0, 0.5)] }],
    };
    // The cone: its frame at the top face with z the world's −z, radius 4 there, closing by 45°
    // a half turn to the wall's 2.5 at z = 0.5 (1.5 along its axis).
    let cone = Face {
        nurbs: None,
        surface: Surface::Cone {
            frame: Frame { origin: [0.0, 0.0, 2.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, -1.0, 0.0] },
            radius_at_origin: 4.0,
            half_angle: -std::f64::consts::FRAC_PI_4,
        },
        domain: [[0.0, std::f64::consts::TAU * 4.0], [0.0, 1.5]],
        loops: vec![],
    };
    shelled(vec![seam, bottom, mid], vec![wall, cone])
}

/// A record whose one cylinder face has two sides that are not on one diameter (a hole another
/// feature has bitten into), and no seam: not a bore.
fn bitten() -> Brep {
    let edges = vec![
        line_edge([3.0, 0.0, 0.0], [3.0, 0.0, 2.0]),
        line_edge([0.0, 3.0, 0.0], [0.0, 3.0, 2.0]),
        arc_edge([0.0, 0.0, 0.0], 3.0, [0.0, std::f64::consts::FRAC_PI_2]),
        arc_edge([0.0, 0.0, 2.0], 3.0, [0.0, std::f64::consts::FRAC_PI_2]),
    ];
    let face = Face {
        nurbs: None,
        surface: Surface::Cylinder { frame: frame([0.0, 0.0, 0.0]), radius: 3.0 },
        domain: [[0.0, std::f64::consts::FRAC_PI_2 * 3.0], [0.0, 2.0]],
        loops: vec![Loop::Edges { edges: vec![use_of(0, 0.0, 2.0), use_of(1, 0.0, 2.0), use_of(2, 0.0, 0.0), use_of(3, 2.0, 2.0)] }],
    };
    shelled(edges, vec![face])
}

fn hole(point: [f64; 3], t: [f64; 2], d: f64) -> Bore {
    Bore { point: Vec3::from(point), axis: Vec3::new(0.0, 0.0, 1.0), d, t, slot: None, faces: Vec::new(), rims: Vec::new() }
}

fn opts() -> Options {
    Options { touching: 0.05, axis_tolerance: 0.1 }
}

/// A record of one hole whose wall comes as two half faces on one cylinder, the way the sheet
/// model cuts it: no seam, two sides on one diameter per half, the halves' openings opposed.
fn split_hole() -> Brep {
    let half = |base: u32| -> Face {
        Face {
            nurbs: None,
            surface: Surface::Cylinder { frame: frame([0.0, 0.0, 0.0]), radius: 2.5 },
            domain: [[0.0, std::f64::consts::PI * 2.5], [0.0, 2.5]],
            loops: vec![Loop::Edges {
                edges: vec![use_of(base, 0.0, 2.5), use_of(base + 1, 0.0, 2.5), use_of(base + 2, 0.0, 0.0), use_of(base + 3, 2.5, 2.5)],
            }],
        }
    };
    shelled(
        vec![
            line_edge([2.5, 0.0, 0.0], [2.5, 0.0, 2.5]),
            line_edge([-2.5, 0.0, 0.0], [-2.5, 0.0, 2.5]),
            arc_edge([0.0, 0.0, 0.0], 2.5, [0.0, std::f64::consts::PI]),
            arc_edge([0.0, 0.0, 2.5], 2.5, [0.0, std::f64::consts::PI]),
            line_edge([2.5, 0.0, 0.0], [2.5, 0.0, 2.5]),
            line_edge([-2.5, 0.0, 0.0], [-2.5, 0.0, 2.5]),
            arc_edge([0.0, 0.0, 0.0], 2.5, [std::f64::consts::PI, std::f64::consts::TAU]),
            arc_edge([0.0, 0.0, 2.5], 2.5, [std::f64::consts::PI, std::f64::consts::TAU]),
        ],
        vec![half(0), half(4)],
    )
}

#[test]
fn two_halves_of_one_cylinder_close_into_one_round_hole() {
    let b = bores(&split_hole()).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].d, 5.0);
    assert_eq!(b[0].t, [0.0, 2.5]);
    assert_eq!(b[0].slot, None, "{b:?}");
}

#[test]
fn a_round_hole_is_one_bore_with_its_extent() {
    let b = bores(&round_hole()).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].point, Vec3::ZERO);
    assert_eq!(b[0].axis, Vec3::new(0.0, 0.0, 1.0));
    assert_eq!(b[0].d, 5.0);
    assert_eq!(b[0].t, [0.0, 2.0]);
    assert_eq!(b[0].slot, None);
}

#[test]
fn a_boss_is_not_a_bore() {
    let mut r = round_hole();
    if let Some(Shell::Faces { faces, .. }) = r.shells.first_mut()
        && let Some(f) = faces.first_mut()
    {
        f.forward = true;
    }
    assert!(bores(&r).unwrap_or_default().is_empty());
}

#[test]
fn two_facing_half_walls_are_one_slot() {
    let b = bores(&slot()).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    let s = b[0].slot.expect("one slot");
    assert!((b[0].point.x - 0.0).abs() < 1e-9 && (b[0].point.y - 3.0).abs() < 1e-9 && (b[0].point.z - 0.0).abs() < 1e-9, "{b:?}");
    assert_eq!(b[0].d, 6.0);
    assert_eq!(b[0].t, [0.0, 3.0]);
    assert!((s.length - 12.0).abs() < 1e-9, "{s:?}");
    assert!((s.along.y - 1.0).abs() < 1e-9, "{s:?}");
}

#[test]
fn a_countersink_extends_the_walls_extent() {
    let b = bores(&countersink()).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].d, 5.0);
    assert_eq!(b[0].t, [0.0, 2.0], "{b:?}");
}

#[test]
fn a_drill_point_does_not_extend_the_wall() {
    // A cone below the wall whose rim matches but which narrows away from it is the bore's
    // own closed tip, not an opening: the wall keeps its own extent.
    let mut r = countersink();
    if let Some(f) = r.faces.iter_mut().find(|f| matches!(f.surface, Surface::Cone { .. })) {
        if let Surface::Cone { radius_at_origin, .. } = &mut f.surface {
            // Rim 2.5 at the wall's bottom (z=0, 2.0 along the cone's axis from its origin
            // at z=2), narrowing to 2.0 at z=-0.5 (2.5 along).
            *radius_at_origin = 4.5;
        }
        f.domain[1] = [2.0, 2.5];
    }
    let b = bores(&r).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    assert!((b[0].t[0] - 0.0).abs() < 1e-9 && (b[0].t[1] - 0.5).abs() < 1e-9, "{b:?}");
}

#[test]
fn a_bitten_wall_is_not_a_bore() {
    assert!(bores(&bitten()).unwrap_or_default().is_empty());
}

/// A record of one wall that covers the angles `from` to `to` (counterclockwise, radians) of a Ø6
/// cylinder 2 mm tall about the world's z, as a plate's hole with a keyway or notch cut from
/// `to` round to `from` leaves it: two sides along the axis, a bottom and a top arc. `swap`
/// numbers the sides the other way round, so the wall is read from either side first.
fn partial_wall(from: f64, to: f64, swap: bool) -> Brep {
    let (a, b) = if swap { (to, from) } else { (from, to) };
    let side = |angle: f64| {
        let p = [3.0 * angle.cos(), 3.0 * angle.sin()];
        line_edge([p[0], p[1], 0.0], [p[0], p[1], 2.0])
    };
    let face = Face {
        nurbs: None,
        surface: Surface::Cylinder { frame: frame([0.0, 0.0, 0.0]), radius: 3.0 },
        domain: [[0.0, (to - from) * 3.0], [0.0, 2.0]],
        loops: vec![Loop::Edges { edges: vec![use_of(0, 0.0, 2.0), use_of(1, 0.0, 2.0), use_of(2, 0.0, 0.0), use_of(3, 2.0, 2.0)] }],
    };
    shelled(vec![side(a), side(b), arc_edge([0.0, 0.0, 0.0], 3.0, [from, to]), arc_edge([0.0, 0.0, 2.0], 3.0, [from, to])], vec![face])
}

/// A wall of radius `radius` closed round the axis (one seam, two rims) from `z0` up `height`,
/// its edges numbered from `base`: the seam, the bottom rim, the top rim.
fn seamed(radius: f64, z0: f64, height: f64, base: u32) -> (Vec<Edge>, Face) {
    let edges = vec![
        line_edge([radius, 0.0, z0], [radius, 0.0, z0 + height]),
        arc_edge([0.0, 0.0, z0], radius, [0.0, std::f64::consts::TAU]),
        arc_edge([0.0, 0.0, z0 + height], radius, [0.0, std::f64::consts::TAU]),
    ];
    let face = Face {
        nurbs: None,
        surface: Surface::Cylinder { frame: frame([0.0, 0.0, z0]), radius },
        domain: [[0.0, std::f64::consts::TAU * radius], [0.0, height]],
        loops: vec![Loop::Edges {
            edges: vec![use_of(base + 1, 0.0, 0.0), use_of(base, 0.0, height), use_of(base + 2, height, height), use_of(base, 0.0, height)],
        }],
    };
    (edges, face)
}

#[test]
fn a_round_hole_names_its_wall_and_its_two_rims() {
    // `round_hole` has edge 0 the seam (along the axis, used twice), edges 1 and 2 the circles
    // at z = 0 and z = 2 (each ends where it starts, at one height): the rims. One face.
    let b = bores(&round_hole()).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].faces, vec![0], "{b:?}");
    assert_eq!(b[0].rims, vec![1, 2], "{b:?}");
}

#[test]
fn two_half_walls_name_both_faces_and_all_four_arcs() {
    // `split_hole`: faces 0 and 1 are the halves; edges 0, 1, 4, 5 run along the axis (sides),
    // edges 2, 3, 6, 7 are the half circles at z = 0 and z = 2.
    let b = bores(&split_hole()).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].faces, vec![0, 1], "{b:?}");
    assert_eq!(b[0].rims, vec![2, 3, 6, 7], "{b:?}");
}

#[test]
fn a_slot_names_both_ends() {
    // `slot`: the two ends are faces 0 and 1; arcs are edges 2, 3 and 6, 7.
    let b = bores(&slot()).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].faces, vec![0, 1], "{b:?}");
    assert_eq!(b[0].rims, vec![2, 3, 6, 7], "{b:?}");
}

/// [`partial_wall`] with its first side split at mid-height into two collinear edges, numbered 0
/// and 1 so they come first in the face's edges; the other side moves to edge 4.
fn split_side_wall(from: f64, to: f64, swap: bool) -> Brep {
    let mut brep = partial_wall(from, to, swap);
    let (a, _) = if swap { (to, from) } else { (from, to) };
    let p = [3.0 * a.cos(), 3.0 * a.sin()];
    if let Some(other) = brep.edges.get(1).cloned() {
        brep.edges.push(other);
    }
    brep.edges[0] = line_edge([p[0], p[1], 0.0], [p[0], p[1], 1.0]);
    brep.edges[1] = line_edge([p[0], p[1], 1.0], [p[0], p[1], 2.0]);
    brep.faces[0].loops =
        vec![Loop::Edges { edges: vec![use_of(0, 0.0, 1.0), use_of(1, 1.0, 2.0), use_of(4, 0.0, 2.0), use_of(2, 0.0, 0.0), use_of(3, 2.0, 2.0)] }];
    brep
}

#[test]
fn a_corner_fillet_with_a_side_split_in_two_is_not_a_bore() {
    // A quarter turn (a plate's 90° corner fillet, R3) whose side at the first angle is two
    // collinear edges: it has two distinct sides, a quarter turn apart, so it covers π/2 and is
    // no bore. Reading only the first two edges took the two pieces of one side for both sides,
    // no angle between them, and the whole turn for the wall. Either side may be the split one.
    let quarter = std::f64::consts::FRAC_PI_2;
    for swap in [false, true] {
        let b = bores(&split_side_wall(0.0, quarter, swap));
        assert_eq!(b.as_ref().map(Vec::len).ok(), Some(0), "swap {swap}: {b:?}");
    }
    // The same split on a keyway hole's wall leaves it the one bore it was.
    let tau = std::f64::consts::TAU;
    for swap in [false, true] {
        let b = bores(&split_side_wall(0.3, tau - 0.3, swap)).unwrap_or_default();
        assert_eq!(b.len(), 1, "swap {swap}: {b:?}");
        assert_eq!(b[0].d, 6.0);
        assert_eq!(b[0].rims, vec![2, 3]);
    }
}

#[test]
fn a_keyway_hole_is_a_bore_with_its_arcs() {
    // The wall covers 0.3 to 2π − 0.3 rad: a keyway of 0.6 rad is cut out of it, so it covers
    // 2π − 0.6 = 5.683 rad, over π + 0.1 = 3.2416. Its arcs are edges 2 and 3, its sides 0 and 1.
    // Numbering the sides either way round gives the same answer: the rim's middle (π) sits
    // in the covered arc, so counterclockwise from side a to side b is the wall, or the other
    // way round.
    let tau = std::f64::consts::TAU;
    for swap in [false, true] {
        let b = bores(&partial_wall(0.3, tau - 0.3, swap)).unwrap_or_default();
        assert_eq!(b.len(), 1, "swap {swap}: {b:?}");
        assert_eq!(b[0].d, 6.0);
        assert_eq!(b[0].point, Vec3::ZERO);
        assert_eq!(b[0].t, [0.0, 2.0]);
        assert_eq!(b[0].slot, None);
        assert_eq!(b[0].faces, vec![0]);
        assert_eq!(b[0].rims, vec![2, 3]);
    }
}

/// Two records' walls as one record: `b`'s edge numbers move up past `a`'s edges.
fn joined(a: Brep, b: Brep) -> Brep {
    let shift = a.edges.len() as u32;
    let mut edges = a.edges;
    edges.extend(b.edges);
    let mut faces = a.faces;
    for mut face in b.faces {
        for l in &mut face.loops {
            if let Loop::Edges { edges: uses } = l {
                for u in uses {
                    u.edge += shift;
                }
            }
        }
        faces.push(face);
    }
    shelled(edges, faces)
}

#[test]
fn a_keyway_that_cuts_the_wall_in_two_pieces_is_one_bore_when_they_reach_over_half_a_turn() {
    // The Ø6 wall with a keyway 0.4 rad wide (5.94 to 0.34 + 2π) is held as two faces: one from
    // 0.34 to 3.74 (3.4 rad) and one from 3.74 to 5.94 (2.2 rad). Together 5.6 rad, over
    // π + 0.1 = 3.2416, so one bore with both faces and all four arcs (edges 2, 3 and 6, 7).
    let (p1, p2) = (partial_wall(0.34, 3.74, false), partial_wall(3.74, 5.94, false));
    let b = bores(&joined(p1, p2)).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].faces, vec![0, 1]);
    assert_eq!(b[0].rims, vec![2, 3, 6, 7]);
    // Pieces of 1.0 and 1.2 rad (2.2 in all, under half a turn) are no bore, and neither is
    // one piece of 3.2 rad by itself (its two sides sit on one diameter, so it reads as a
    // slot's end, and an unpaired end is no bore).
    let few = bores(&joined(partial_wall(0.3, 1.3, false), partial_wall(1.3, 2.5, false))).unwrap_or_default();
    assert!(few.is_empty(), "{few:?}");
    assert!(bores(&partial_wall(0.3, 3.5, false)).unwrap_or_default().is_empty());
}

#[test]
fn a_split_keyway_wall_with_a_piece_of_about_half_a_turn_is_one_bore() {
    // Pieces of 0 to 3.2 rad and 3.2 to 5.2 rad on the Ø6 wall: together 3.2 + 2.0 = 5.2 rad,
    // over π + 0.1 = 3.2416. The 3.2 rad piece alone looks like a slot's end (its sides are
    // 3.2 apart, within 0.6 of π, and it covers no more than π + 0.1) but has no partner, so it
    // joins the 2.0 rad piece: one bore, faces [0, 1], arcs 2, 3 and 6, 7.
    let b = bores(&joined(partial_wall(0.0, 3.2, false), partial_wall(3.2, 5.2, false))).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].faces, vec![0, 1]);
    assert_eq!(b[0].rims, vec![2, 3, 6, 7]);
    // Split at exactly π: the first piece covers π (a slot's end shape), the second π to 5.2
    // is 5.2 - π = 2.0584 rad. In all 5.2 rad, over π + 0.1: one bore with both faces.
    let pi = std::f64::consts::PI;
    let b = bores(&joined(partial_wall(0.0, pi, false), partial_wall(pi, 5.2, false))).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].faces, vec![0, 1]);
    assert_eq!(b[0].rims, vec![2, 3, 6, 7]);
    // A slot-end shape piece of 3.2 rad with a 0.04 rad piece beside it is 3.24 rad, still
    // under π + 0.1 = 3.2416: no bore.
    let few = bores(&joined(partial_wall(0.0, 3.2, false), partial_wall(3.2, 3.24, false))).unwrap_or_default();
    assert!(few.is_empty(), "{few:?}");
}

#[test]
fn a_wall_of_half_a_turn_or_a_little_over_is_no_bore() {
    // A single wall of exactly π, and one of π + 0.05 (under π + 0.1), have no other half to
    // make a slot with: neither is a bore.
    let pi = std::f64::consts::PI;
    for span in [pi, pi + 0.05] {
        let b = bores(&partial_wall(0.0, span, false)).unwrap_or_default();
        assert!(b.is_empty(), "span {span}: {b:?}");
    }
    // π + 0.15 is over the line, so the wall is a hole with a keyway 2π − (π + 0.15) = 2.99 wide.
    let b = bores(&partial_wall(0.0, pi + 0.15, false)).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].faces, vec![0]);
}

#[test]
fn a_counterbore_is_two_bores_each_with_its_own_face_and_rims() {
    // A Ø5 wall from z = 0 up 0.8 (edges 0-2, face 0) under a Ø9 wall from z = 0.8 up 1.2
    // (edges 3-5, face 1): two bores, the narrow one first.
    let (mut edges, narrow) = seamed(2.5, 0.0, 0.8, 0);
    let (more, wide) = seamed(4.5, 0.8, 1.2, 3);
    edges.extend(more);
    let r = shelled(edges, vec![narrow, wide]);
    let b = bores(&r).unwrap_or_default();
    assert_eq!(b.len(), 2, "{b:?}");
    assert_eq!((b[0].d, b[0].t), (5.0, [0.0, 0.8]));
    assert_eq!((b[0].faces.clone(), b[0].rims.clone()), (vec![0], vec![1, 2]));
    assert_eq!((b[1].d, b[1].t), (9.0, [0.0, 1.2]));
    assert_eq!(b[1].point, Vec3::new(0.0, 0.0, 0.8));
    assert_eq!((b[1].faces.clone(), b[1].rims.clone()), (vec![1], vec![4, 5]));
}

#[test]
fn a_countersink_cone_joins_the_bore_with_its_rims() {
    // `countersink` with the cone given its two circles: its top at z = 2 (new edge 3) and its
    // bottom, which is the wall's top rim (edge 2). The bore is faces 0 and 1, rims 1, 2, 3.
    let mut r = countersink();
    r.edges.push(arc_edge([0.0, 0.0, 2.0], 4.0, [0.0, std::f64::consts::TAU]));
    if let Some(f) = r.faces.get_mut(1) {
        f.loops = vec![Loop::Edges { edges: vec![use_of(3, 0.0, 0.0), use_of(2, 1.5, 1.5)] }];
    }
    let b = bores(&r).unwrap_or_default();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].t, [0.0, 2.0]);
    assert_eq!(b[0].faces, vec![0, 1]);
    assert_eq!(b[0].rims, vec![1, 2, 3]);
}

#[test]
fn a_body_of_too_many_faces_is_refused() {
    let mut r = round_hole();
    r.faces.resize_with(super::MAX_FACES + 1, || Face {
        nurbs: None,
        surface: Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] },
        domain: [[0.0, 1.0], [0.0, 1.0]],
        loops: vec![],
    });
    // Refused, not an empty answer: an empty answer would read as a body without holes.
    let e = bores(&r).err();
    assert!(e.is_some(), "expected a refusal");
}

#[test]
fn three_coaxial_holes_are_one_stack() {
    let (a, b, c) = (hole([20.0, 15.0, 0.0], [0.0, 2.0], 5.2), hole([20.0, 15.0, 2.0], [0.0, 3.0], 5.2), hole([20.0, 15.0, 5.0], [0.0, 2.0], 5.2));
    let s = stacks(&[&[a], &[b], &[c]], &opts()).unwrap();
    assert_eq!(s.stacks.len(), 1, "{s:?}");
    let st = &s.stacks[0];
    // From the top down: −z, starting on the top plate's top face.
    assert_eq!(st.axis, Vec3::new(0.0, 0.0, -1.0));
    assert!((st.start.x - 20.0).abs() < 1e-9 && (st.start.y - 15.0).abs() < 1e-9 && (st.start.z - 7.0).abs() < 1e-9, "{st:?}");
    assert!((st.grip - 7.0).abs() < 1e-9, "{st:?}");
    assert_eq!(st.layers.iter().map(|l| l.body).collect::<Vec<_>>(), vec![2, 1, 0]);
    assert_eq!(st.layers[0].t, [0.0, 2.0]);
    assert_eq!(st.layers[1].t, [2.0, 5.0]);
    assert_eq!(st.layers[2].t, [5.0, 7.0]);
    assert!(s.lone.is_empty(), "{s:?}");
}

#[test]
fn a_hole_two_tenths_off_is_no_stack() {
    let (a, b) = (hole([0.0, 0.0, 0.0], [0.0, 2.0], 5.0), hole([0.2, 0.0, 2.0], [0.0, 2.0], 5.0));
    let s = stacks(&[std::slice::from_ref(&a), std::slice::from_ref(&b)], &opts()).unwrap();
    assert!(s.stacks.is_empty(), "{s:?}");
    assert_eq!(s.lone.iter().map(|h| (h.body, h.d)).collect::<Vec<_>>(), vec![(0, 5.0), (1, 5.0)]);
    let loose = Options { touching: 0.05, axis_tolerance: 0.3 };
    let s = stacks(&[&[a], &[b]], &loose).unwrap();
    assert_eq!(s.stacks.len(), 1, "{s:?}");
}

#[test]
fn a_counterbore_and_its_hole_are_one_layer_of_their_narrowest_opening() {
    let through = hole([0.0, 0.0, 0.0], [0.0, 0.8], 5.0);
    let cbore = hole([0.0, 0.0, 0.8], [0.0, 1.2], 9.0);
    let plate = hole([0.0, 0.0, 2.0], [0.0, 2.0], 5.5);
    let s = stacks(&[&[through, cbore], &[plate]], &opts()).unwrap();
    assert_eq!(s.stacks.len(), 1, "{s:?}");
    let st = &s.stacks[0];
    assert!((st.grip - 4.0).abs() < 1e-9, "{st:?}");
    assert_eq!(st.layers.len(), 2, "{st:?}");
    assert_eq!(st.layers[0].d, 5.5);
    assert_eq!(st.layers[0].t, [0.0, 2.0]);
    assert_eq!(st.layers[1].d, 5.0);
    assert_eq!(st.layers[1].t, [2.0, 4.0]);
    assert!(s.lone.is_empty(), "{s:?}");
}

#[test]
fn plates_a_millimetre_apart_are_no_stack() {
    let (a, b) = (hole([0.0, 0.0, 0.0], [0.0, 2.0], 5.0), hole([0.0, 0.0, 3.0], [0.0, 2.0], 5.0));
    let s = stacks(&[std::slice::from_ref(&a), std::slice::from_ref(&b)], &opts()).unwrap();
    assert!(s.stacks.is_empty(), "{s:?}");
    assert_eq!(s.lone.len(), 2);
    let wide = Options { touching: 1.0, axis_tolerance: 0.1 };
    let s = stacks(&[&[a], &[b]], &wide).unwrap();
    assert_eq!(s.stacks.len(), 1, "{s:?}");
}

#[test]
fn two_stacks_on_one_axis() {
    let (a, b, c, d) = (
        hole([0.0, 0.0, 0.0], [0.0, 2.0], 5.0),
        hole([0.0, 0.0, 2.0], [0.0, 2.0], 5.0),
        hole([0.0, 0.0, 10.0], [0.0, 2.0], 5.0),
        hole([0.0, 0.0, 12.0], [0.0, 2.0], 5.0),
    );
    let s = stacks(&[&[a, c], &[b, d]], &opts()).unwrap();
    assert_eq!(s.stacks.len(), 2, "{s:?}");
    assert!(s.stacks.iter().all(|st| (st.grip - 4.0).abs() < 1e-9), "{s:?}");
}

#[test]
fn a_round_hole_over_a_slot_is_a_stack() {
    let sl = Bore {
        point: Vec3::new(20.0, 15.0, 0.0),
        axis: Vec3::new(0.0, 0.0, 1.0),
        d: 6.0,
        t: [0.0, 3.0],
        slot: Some(Slot { length: 12.0, along: Vec3::new(0.0, 1.0, 0.0) }),
        faces: Vec::new(),
        rims: Vec::new(),
    };
    // The round hole sits 2 mm off the slot's centre, over its length.
    let round = hole([20.0, 17.0, 3.0], [0.0, 2.0], 6.0);
    let s = stacks(&[&[sl], &[round]], &opts()).unwrap();
    assert_eq!(s.stacks.len(), 1, "{s:?}");
    let st = &s.stacks[0];
    assert!((st.grip - 5.0).abs() < 1e-9, "{st:?}");
    assert_eq!(st.layers.len(), 2, "{st:?}");
    assert!(st.layers[0].slot.is_none(), "{st:?}");
    assert!(st.layers[1].slot.is_some(), "{st:?}");
}

#[test]
fn slots_on_one_centre_line_stack_through_their_shared_middle() {
    let sl = |x: f64| Bore {
        point: Vec3::new(x, 10.0, 0.0),
        axis: Vec3::new(0.0, 0.0, 1.0),
        d: 6.0,
        t: [0.0, 3.0],
        slot: Some(Slot { length: 12.0, along: Vec3::new(1.0, 0.0, 0.0) }),
        faces: Vec::new(),
        rims: Vec::new(),
    };
    let s = stacks(&[&[sl(10.0)], &[sl(11.0)]], &opts()).unwrap();
    assert_eq!(s.stacks.len(), 1, "{s:?}");
    assert!((s.stacks[0].grip - 3.0).abs() < 1e-9, "{s:?}");
    assert_eq!(s.stacks[0].layers.len(), 2, "{s:?}");
    // Through the middle of the length they share ([8, 13] in x): the first slot's own
    // centre (x=10) would be the wrong answer.
    let st = &s.stacks[0];
    assert!((st.start.x - 10.5).abs() < 1e-9 && (st.start.y - 10.0).abs() < 1e-9 && (st.start.z - 3.0).abs() < 1e-9, "{st:?}");
    assert!(st.axis.z < -0.999, "{st:?}");
}

#[test]
fn a_chain_of_slots_past_its_own_start_stacks_in_runs() {
    // Four slots, each centred 5 mm from the last: every pair meets its neighbour, but the
    // first and last share nothing, so no one axis runs through all four. Two bodies carry
    // the same chain: it answers two stacks (the runs [0, 5] and [10, 15]), not one on the
    // first slot's centre.
    let sl = |x: f64| Bore {
        point: Vec3::new(x, 10.0, 0.0),
        axis: Vec3::new(0.0, 0.0, 1.0),
        d: 6.0,
        t: [0.0, 3.0],
        slot: Some(Slot { length: 12.0, along: Vec3::new(1.0, 0.0, 0.0) }),
        faces: Vec::new(),
        rims: Vec::new(),
    };
    let a = [sl(0.0), sl(5.0), sl(10.0), sl(15.0)];
    let b = a.clone();
    let s = stacks(&[&a, &b], &opts()).unwrap();
    assert_eq!(s.stacks.len(), 2, "{s:?}");
    assert_eq!(s.lone.len(), 0, "{s:?}");
    // The runs' axes: through the middle of what each shares (x = 2.5 and 12.5).
    let starts: Vec<f64> = s.stacks.iter().map(|st| st.start.x).collect();
    assert!(starts.iter().any(|x| (x - 2.5).abs() < 1e-9) && starts.iter().any(|x| (x - 12.5).abs() < 1e-9), "{s:?}");
}

#[test]
fn a_bore_far_along_the_axis_holds_no_slot() {
    // A round bore a hundred millimetres along the slots' axis, within the axis tolerance of
    // the lower slot but past it from the upper: it never runs with either, so the slots
    // still stack with each other and the bore answers lone.
    let sl = |y: f64, z0: f64| Bore {
        point: Vec3::new(0.0, y, z0),
        axis: Vec3::new(0.0, 0.0, 1.0),
        d: 6.0,
        t: [0.0, 2.0],
        slot: Some(Slot { length: 12.0, along: Vec3::new(1.0, 0.0, 0.0) }),
        faces: Vec::new(),
        rims: Vec::new(),
    };
    // Across the slots' length (their centre segments swallow any offset along it): the
    // bore 0.06 from the lower slot and 0.15 from the upper, the slots 0.09 apart.
    let a = [sl(10.0, 0.0), hole([0.0, 9.94, 100.0], [0.0, 2.0], 6.0)];
    let b = [sl(10.09, 2.0)];
    let s = stacks(&[&a, &b], &opts()).unwrap();
    assert_eq!(s.stacks.len(), 1, "{s:?}");
    assert_eq!(s.stacks[0].layers.len(), 2, "{s:?}");
    assert_eq!(s.lone.len(), 1, "{s:?}");
}

#[test]
fn too_many_nearly_coaxial_holes_refuse() {
    let far: Vec<Bore> = (0..2000).map(|i| hole([0.0, 0.0, f64::from(i)], [0.0, 0.1], 5.0)).collect();
    let near: Vec<Bore> = (0..2000).map(|i| hole([0.1, 0.0, f64::from(i)], [0.0, 0.1], 5.0)).collect();
    assert!(stacks(&[&far, &near], &opts()).is_err());
}
