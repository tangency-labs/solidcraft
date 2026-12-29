//! Tests for [`super`]: bores read from a record's faces, and the stacks among bodies' bores.
//! Every expected value is derived by hand from the fixture's geometry.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use solidcraft_kernel::api::record::brep::{Brep, Curve, Curve2, Edge, Face, Frame, Loop, OrientedEdge, OrientedFace, Shell, Surface};

use super::{Bore, Options, Slot, bores, stacks};

/// A frame at `origin` with x and y the world's, so z is the world's +z.
fn frame(origin: [f64; 3]) -> Frame {
    Frame { origin, x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }
}

/// The face's use of `edge`, with a pcurve spanning `v0` to `v1` (a rim's, `v0 == v1`).
fn use_of(edge: u32, v0: f64, v1: f64) -> OrientedEdge {
    OrientedEdge { edge, forward: true, pcurve: Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0, v0], [0.0, v1]] }.into() }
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
                if let Curve2::Spline { points, .. } = &mut *edge.pcurve {
                    for point in points {
                        point.swap(0, 1);
                    }
                }
            }
        }
    }
}

/// A wall whose form puts the angle in `v` and whose top rim is not one whole circle (two half
/// circles, as a cut across the rim leaves it) is as high as its edges reach, 2 mm: its `v`
/// domain then spans its circumference (2π × 2.5), not its height.
#[test]
fn a_wall_with_its_angle_in_v_and_a_split_rim_measures_its_height() {
    let mut record = round_hole();
    record.edges[2] = arc_edge([0.0, 0.0, 2.0], 2.5, [0.0, std::f64::consts::PI]);
    record.edges.push(arc_edge([0.0, 0.0, 2.0], 2.5, [std::f64::consts::PI, std::f64::consts::TAU]));
    record.faces[0].loops =
        vec![Loop::Edges { edges: vec![use_of(1, 0.0, 0.0), use_of(0, 0.0, 2.0), use_of(2, 2.0, 2.0), use_of(3, 2.0, 2.0), use_of(0, 0.0, 2.0)] }];
    for swapped in [false, true] {
        let holes = bores(&record).unwrap();
        assert_eq!(holes.len(), 1, "swapped={swapped}: {holes:?}");
        let [lo, hi] = holes[0].t;
        assert!(lo.abs() < 1e-9 && (hi - 2.0).abs() < 1e-9, "swapped={swapped}: {holes:?}");
        let f = &mut record.faces[0];
        f.domain.swap(0, 1);
        for lp in &mut f.loops {
            let Loop::Edges { edges } = lp else { continue };
            for edge in edges {
                if let Curve2::Spline { points, .. } = &mut *edge.pcurve {
                    for point in points {
                        point.swap(0, 1);
                    }
                }
            }
        }
    }
}

/// A radius-100 cylinder wall with angle in `v`, bottom z = 0 and an elliptical top rim
/// `p(t) = (100 cos t, 100 sin t, 200 - 20 sin t)` reaches z = 220 at `t = 3π/2`. Tested with
/// a 3-arc rational NURBS rim (so `z = 220` is strictly inside the third arc, neither an endpoint
/// nor its midpoint) and with a `Curve::Ellipse` rim.
#[test]
fn a_wall_with_its_angle_in_v_and_an_elliptical_rim_reaches_its_peak() {
    let swapped_use = |edge: u32, u0: f64, u1: f64| OrientedEdge {
        edge,
        forward: true,
        pcurve: Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[u0, 0.0], [u1, 0.0]] }.into(),
    };
    let seam = line_edge([100.0, 0.0, 0.0], [100.0, 0.0, 200.0]);
    let bottom = arc_edge([0.0, 0.0, 0.0], 100.0, [0.0, std::f64::consts::TAU]);
    // Exact 3-arc (120 deg each) rational quadratic NURBS of (100 cos t, 100 sin t, 200 - 20 sin t).
    const SQRT3: f64 = 1.732_050_807_568_877_2;
    let pt = |x: f64, y: f64, w: f64| [x * w, y * w, (200.0 - 0.2 * y) * w, w];
    let nurbs_top = edge_of(
        Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 3.0],
            homogeneous: vec![
                pt(100.0, 0.0, 1.0),
                pt(100.0, 100.0 * SQRT3, 0.5),
                pt(-50.0, 50.0 * SQRT3, 1.0),
                pt(-200.0, 0.0, 0.5),
                pt(-50.0, -50.0 * SQRT3, 1.0),
                pt(100.0, -100.0 * SQRT3, 0.5),
                pt(100.0, 0.0, 1.0),
            ],
        },
        [0.0, 3.0],
    );
    let face = Face {
        nurbs: None,
        surface: Surface::Cylinder { frame: frame([0.0, 0.0, 0.0]), radius: 100.0 },
        domain: [[0.0, 220.0], [0.0, std::f64::consts::TAU * 100.0]],
        loops: vec![Loop::Edges {
            edges: vec![swapped_use(1, 0.0, 0.0), swapped_use(0, 0.0, 200.0), swapped_use(2, 200.0, 220.0), swapped_use(0, 0.0, 200.0)],
        }],
    };
    let record = shelled(vec![seam.clone(), bottom.clone(), nurbs_top], vec![face.clone()]);
    let holes = bores(&record).unwrap();
    assert_eq!(holes.len(), 1, "{holes:?}");
    let [lo, hi] = holes[0].t;
    assert!(lo.abs() < 1e-9 && (hi - 220.0).abs() <= 1e-5, "{holes:?}");

    // Same rim as a Curve::Ellipse over [0, 2π] (unit y_axis with radii [100, sqrt(10400)]).
    const RY: f64 = 101.980_390_271_855_7;
    let ellipse_top = edge_of(
        Curve::Ellipse {
            frame: Frame { origin: [0.0, 0.0, 200.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 100.0 / RY, -20.0 / RY] },
            radii: [100.0, RY],
        },
        [0.0, std::f64::consts::TAU],
    );
    let record_ellipse = shelled(vec![seam, bottom, ellipse_top], vec![face]);
    let holes = bores(&record_ellipse).unwrap();
    assert_eq!(holes.len(), 1, "{holes:?}");
    let [lo, hi] = holes[0].t;
    assert!(lo.abs() < 1e-9 && (hi - 220.0).abs() < 1e-9, "{holes:?}");
}

/// When the kernel's cylinder axial-extent query hits its subdivision budget before meeting `SAG`
/// (`within_tolerance == false`), `wall` does not treat the capped extent as exact.
#[test]
fn a_wall_with_a_capped_boundary_extent_is_not_accepted_as_exact() {
    let swapped_use = |edge: u32, u0: f64, u1: f64| OrientedEdge {
        edge,
        forward: true,
        pcurve: Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[u0, 0.0], [u1, 0.0]] }.into(),
    };
    let seam = line_edge([10.0, 0.0, 0.0], [10.0, 0.0, 10.0]);
    let bottom = arc_edge([0.0, 0.0, 0.0], 10.0, [0.0, std::f64::consts::TAU]);
    // 4000 asymmetric quadratic Bézier arches exceeding the kernel's halving budget at 1e-5 mm.
    let spans = 4000usize;
    let mut knots = vec![0.0, 0.0, 0.0];
    for i in 1..spans {
        knots.push(i as f64);
        knots.push(i as f64);
    }
    knots.extend([spans as f64, spans as f64, spans as f64]);
    let mut points = vec![[10.0, 0.0, 10.0]];
    for i in 0..spans {
        let end_z = if i % 2 == 0 { 10.5 } else { 10.0 };
        points.push([10.0, 0.0, 12.0]);
        points.push([10.0, 0.0, end_z]);
    }
    let capped_top = edge_of(Curve::Spline { knots, points }, [0.0, spans as f64]);
    let face = Face {
        nurbs: None,
        surface: Surface::Cylinder { frame: frame([0.0, 0.0, 0.0]), radius: 10.0 },
        domain: [[0.0, 12.0], [0.0, std::f64::consts::TAU * 10.0]],
        loops: vec![Loop::Edges {
            edges: vec![swapped_use(1, 0.0, 0.0), swapped_use(0, 0.0, 10.0), swapped_use(2, 10.0, 12.0), swapped_use(0, 0.0, 10.0)],
        }],
    };
    let record = shelled(vec![seam, bottom, capped_top], vec![face]);
    let holes = bores(&record).unwrap();
    assert!(holes.is_empty(), "capped boundary extent must not be taken as exact: {holes:?}");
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

/// A round hole whose wall is held on a NURBS form, as a body mirror leaves it: the form's `v` is
/// the height above z = 0 (0 to 2), but its label runs the other way, down −z from z = 10, and its
/// top rim is no whole circle, so the extent comes from the form, not from the rims' centres. The
/// wall reaches from 8 to 10 down the label's axis (the plate's z = 2 to 0), not from 0 to 2.
#[test]
fn a_wall_whose_form_runs_against_its_label_is_measured_along_the_label() {
    let mut record = round_hole();
    let (r, s) = (2.5, std::f64::consts::FRAC_1_SQRT_2);
    // A rational quadratic circle of radius r about z, counter-clockwise, in u; z = v.
    let ring = [(r, 0.0, 1.0), (r, r, s), (0.0, r, 1.0), (-r, r, s), (-r, 0.0, 1.0), (-r, -r, s), (0.0, -r, 1.0), (r, -r, s), (r, 0.0, 1.0)];
    let homogeneous = ring.iter().map(|&(x, y, w)| [0.0, 2.0].map(|z| [x * w, y * w, z * w, w]).to_vec()).collect();
    let face = &mut record.faces[0];
    face.nurbs = Some(
        (Surface::RationalSpline {
            u_knots: vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 2.0, 2.0],
            homogeneous,
        })
        .into(),
    );
    face.surface = Surface::Cylinder { frame: Frame { origin: [0.0, 0.0, 10.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, -1.0, 0.0] }, radius: 2.5 };
    face.domain = [[0.0, 1.0], [0.0, 2.0]];
    record.edges[2] = line_edge([2.5, 0.0, 2.0], [-2.5, 0.0, 2.0]);
    let b = bores(&record).unwrap();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].point, Vec3::new(0.0, 0.0, 10.0), "{b:?}");
    let [lo, hi] = b[0].t;
    assert!((lo - 8.0).abs() < 1e-9 && (hi - 10.0).abs() < 1e-9, "{b:?}");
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
        let p = [3.0 * angle.det_cos(), 3.0 * angle.det_sin()];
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
    let p = [3.0 * a.det_cos(), 3.0 * a.det_sin()];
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
fn a_slot_under_a_slot_under_a_round_hole_stacks_in_either_body_order() {
    // Three touching 2 mm plates on one bolt line: a round hole in the top plate (z 4…6) and a
    // slot in each plate under it (z 2…4 and z 0…2). The bottom slot touches no round hole,
    // only the slot between, so it is on the bolt whichever slotted plate the call lists
    // first: three layers and a 6 mm grip.
    let sl = |z0: f64| Bore {
        point: Vec3::new(0.0, 0.0, z0),
        axis: Vec3::new(0.0, 0.0, 1.0),
        d: 6.0,
        t: [0.0, 2.0],
        slot: Some(Slot { length: 12.0, along: Vec3::new(1.0, 0.0, 0.0) }),
        faces: Vec::new(),
        rims: Vec::new(),
    };
    let round = hole([0.0, 0.0, 4.0], [0.0, 2.0], 6.0);
    for (first, second) in [(sl(2.0), sl(0.0)), (sl(0.0), sl(2.0))] {
        let s = stacks(&[std::slice::from_ref(&round), &[first], &[second]], &opts()).unwrap();
        assert_eq!(s.stacks.len(), 1, "{s:?}");
        assert_eq!(s.stacks[0].layers.len(), 3, "{s:?}");
        assert!((s.stacks[0].grip - 6.0).abs() < 1e-9, "{s:?}");
        assert!(s.lone.is_empty(), "{s:?}");
    }
    // 2,000 slotted plates under the round hole, the farthest listed first: each slot reaches
    // the hole only through all the slots above it.
    let plates: Vec<Vec<Bore>> =
        std::iter::once(vec![hole([0.0, 0.0, 4000.0], [0.0, 2.0], 6.0)]).chain((0..2000).map(|k| vec![sl(2.0 * f64::from(k))])).collect();
    let bodies: Vec<&[Bore]> = plates.iter().map(Vec::as_slice).collect();
    let s = stacks(&bodies, &opts()).unwrap();
    assert_eq!((s.stacks.len(), s.lone.len()), (1, 0));
    assert_eq!(s.stacks[0].layers.len(), 2001);
    assert!((s.stacks[0].grip - 4002.0).abs() < 1e-9, "{}", s.stacks[0].grip);
}

#[test]
fn too_many_nearly_coaxial_holes_refuse() {
    let far: Vec<Bore> = (0..2000).map(|i| hole([0.0, 0.0, f64::from(i)], [0.0, 0.1], 5.0)).collect();
    let near: Vec<Bore> = (0..2000).map(|i| hole([0.1, 0.0, f64::from(i)], [0.0, 0.1], 5.0)).collect();
    assert!(stacks(&[&far, &near], &opts()).is_err());
}

/// Parity of the indexed pairing and stacks passes with the all-pairs ones they replaced
/// (`reference`), on seeded random inputs and on the inputs the indexes must not trust, and the
/// counts of the comparisons the indexes save.
mod parity {
    use cad_geom::det::DetMath;
    use cad_values::Vec3;
    use solidcraft_math::prelude::*;

    use super::super::{
        COAXIAL, MAX_CROSSES, NEAR, Wall, join_reached_slots, pair_walls, probe,
        reference::{join_reached_slots_ref, pair_walls_ref, stacks_ref},
    };
    use super::{Bore, Options, Slot, stacks};

    /// A small xorshift generator: the fixed seeds make every run the same.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn unit(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }

        fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
            xs[self.below(xs.len())]
        }

        fn shuffle<T>(&mut self, xs: &mut [T]) {
            for i in (1..xs.len()).rev() {
                let j = self.below(i + 1);
                xs.swap(i, j);
            }
        }
    }

    fn z() -> Vec3 {
        Vec3::new(0.0, 0.0, 1.0)
    }

    /// The unit axis tilted by `slope` from +z.
    fn tilt(slope: f64) -> Vec3 {
        Vec3::new(slope, 0.0, 1.0).normalized().unwrap_or(z())
    }

    /// Two unit vectors across `axis`, at right angles.
    fn across(axis: Vec3) -> (Vec3, Vec3) {
        let helper = if axis.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) };
        let e1 = axis.cross(helper).normalized().unwrap_or(Vec3::new(1.0, 0.0, 0.0));
        (e1, axis.cross(e1))
    }

    fn wall(point: Vec3, axis: Vec3, radius: f64, t: [f64; 2], opening: Option<Vec3>, piece: bool, covered: f64) -> Wall {
        Wall { point, axis, radius, t, opening, faces: Vec::new(), rims: Vec::new(), covered, piece }
    }

    /// Walls shaped like a sheet-metal record's: `holes` round holes cut as two half faces (a few
    /// a hair off coaxial, a few a hair off in radius or extent), `slots` obround slots as two
    /// end faces, `pieces` keyway pieces and `whole` closed walls, on a lattice with repeats, in
    /// random order. `hostile` also plants values the index must not trust.
    fn walls(rng: &mut Rng, holes: usize, slots: usize, pieces: usize, whole: usize, hostile: bool) -> Vec<Wall> {
        let axes = [z(), z(), z(), Vec3::new(0.0, 0.0, -1.0), tilt(1e-3), tilt(4e-3), tilt(6e-3), Vec3::new(1.0, 0.0, 0.0)];
        let radii = [1.5, 2.5, 2.5, 3.0];
        let radius_gap = [0.0, 0.0, 0.0, NEAR, -NEAR, 1.01e-6, 3e-6];
        let lengths = [2.0, 2.0, 3.0, 5.0];
        let perp = [0.0, 0.0, 5e-4, COAXIAL, COAXIAL * 1.000_001, 1.1e-3, 0.02];
        let extent_gap = [0.0, 0.0, 5e-4, COAXIAL, 1.1e-3];
        let shifts = [0.0, 0.0, 1.5, -2.0, 40.0];
        let turn = [0.0f64, 0.05, 0.4, 0.5];
        let mut out = Vec::new();
        let site = |rng: &mut Rng| {
            let (x, y, h) = (rng.below(30), rng.below(30), rng.below(3));
            Vec3::new(x as f64 * 8.0, y as f64 * 8.0, h as f64 * 0.5)
        };
        let pair = |out: &mut Vec<Wall>, rng: &mut Rng, slot: bool| {
            let axis = rng.pick(&axes);
            let (e1, e2) = across(axis);
            let r = rng.pick(&radii);
            let len = rng.pick(&lengths);
            let t = [0.0, len];
            let p = site(rng);
            let theta = rng.unit() * std::f64::consts::TAU;
            let dir = e1 * theta.det_cos() + e2 * theta.det_sin();
            let (disp, oa) = if slot { (rng.pick(&[3.0, 10.0, 25.0, 25.0]), dir) } else { (rng.pick(&perp), dir) };
            let shift = rng.pick(&shifts);
            let flip = rng.below(4) == 0;
            let bt = if flip { [shift - t[1] - rng.pick(&extent_gap), shift - t[0]] } else { [t[0] - shift, t[1] - shift + rng.pick(&extent_gap)] };
            let baxis = if flip { Vec3::new(-axis.x, -axis.y, -axis.z) } else { axis };
            let angle = rng.pick(&turn);
            let ob = (oa * -1.0) * angle.det_cos() + axis.cross(oa) * angle.det_sin();
            out.push(wall(p, axis, r, t, Some(oa), false, std::f64::consts::PI));
            out.push(wall(p + axis * shift + dir * disp, baxis, r + rng.pick(&radius_gap), bt, Some(ob), false, std::f64::consts::PI));
        };
        for _ in 0..holes {
            pair(&mut out, rng, false);
        }
        for _ in 0..slots {
            pair(&mut out, rng, true);
        }
        for _ in 0..pieces {
            let (p, r, len) = (site(rng), rng.pick(&radii), rng.pick(&lengths));
            let covered = rng.pick(&[1.0, 2.0, 2.9, 3.3, 4.0]);
            out.push(wall(p, z(), r, [0.0, len], None, true, covered));
            // Its sibling piece on the same cylinder, closing the hole.
            out.push(wall(p, z(), r, [0.0, len], None, true, covered));
        }
        for _ in 0..whole {
            let (p, r, len) = (site(rng), rng.pick(&radii), rng.pick(&lengths));
            out.push(wall(p, z(), r, [0.0, len], None, false, std::f64::consts::TAU));
        }
        if hostile {
            let bad = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300];
            for _ in 0..3 {
                let k = rng.below(out.len().max(1));
                if let Some(w) = out.get_mut(k) {
                    let v = rng.pick(&bad);
                    match rng.below(5) {
                        0 => w.point.x = v,
                        1 => w.t[1] = v,
                        2 => w.radius = v,
                        3 => w.axis = Vec3::new(0.0, 0.0, 0.0),
                        _ => w.point.z = v,
                    }
                }
            }
        }
        rng.shuffle(&mut out);
        for (i, w) in out.iter_mut().enumerate() {
            w.faces = vec![i];
        }
        out
    }

    fn same_walls(w: &[Wall]) {
        assert_eq!(format!("{:?}", pair_walls(w)), format!("{:?}", pair_walls_ref(w)));
    }

    #[test]
    fn indexed_pairing_matches_the_all_pairs_pairing_on_random_walls() {
        for seed in 1..=40u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let (holes, slots, pieces, whole) = (rng.below(120), rng.below(60), rng.below(12), rng.below(10));
            same_walls(&walls(&mut rng, holes, slots, pieces, whole, false));
        }
    }

    #[test]
    fn indexed_pairing_matches_with_values_the_index_cannot_trust() {
        for seed in 1..=40u64 {
            let mut rng = Rng(seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1);
            same_walls(&walls(&mut rng, 60, 20, 4, 4, true));
        }
    }

    #[test]
    fn indexed_pairing_matches_at_the_tolerance_edges_duplicates_and_degenerate_walls() {
        let mut v = Vec::new();
        let edge = [COAXIAL, COAXIAL * (1.0 + f64::EPSILON), COAXIAL * (1.0 - f64::EPSILON), 0.0];
        for (k, e) in edge.iter().cycle().take(40).enumerate() {
            // Half pairs at the coaxial edge, a radius exactly NEAR apart, extents exactly COAXIAL apart.
            let p = Vec3::new((k % 5) as f64 * 8.0, (k / 5) as f64 * 8.0, 0.0);
            v.push(wall(p, z(), 2.5, [0.0, 2.0], Some(Vec3::new(1.0, 0.0, 0.0)), false, std::f64::consts::PI));
            v.push(wall(
                p + Vec3::new(0.0, *e, 0.0),
                z(),
                2.5 + NEAR,
                [COAXIAL, 2.0 - COAXIAL],
                Some(Vec3::new(-1.0, 0.0, 0.0)),
                false,
                std::f64::consts::PI,
            ));
        }
        // Duplicates of one wall, zero-length extents, zero radius.
        for _ in 0..8 {
            v.push(wall(Vec3::new(0.5, 0.0, 0.0), z(), 2.5, [0.0, 2.0], Some(Vec3::new(1.0, 0.0, 0.0)), false, std::f64::consts::PI));
        }
        v.push(wall(Vec3::new(9.0, 9.0, 0.0), z(), 2.5, [1.0, 1.0], Some(Vec3::new(1.0, 0.0, 0.0)), false, std::f64::consts::PI));
        v.push(wall(Vec3::new(9.0, 9.0, 0.0), z(), 0.0, [0.0, 2.0], Some(Vec3::new(-1.0, 0.0, 0.0)), false, std::f64::consts::PI));
        for (i, w) in v.iter_mut().enumerate() {
            w.faces = vec![i];
        }
        same_walls(&v);
        v.reverse();
        same_walls(&v);
    }

    /// One bore of a round hole: `x`, `y` across, the extent `t`, along `axis`.
    fn round(x: f64, y: f64, axis: Vec3, t: [f64; 2], d: f64) -> Bore {
        Bore { point: Vec3::new(x, y, 0.0), axis, d, t, slot: None, faces: Vec::new(), rims: Vec::new() }
    }

    fn slot_at(x: f64, y: f64, axis: Vec3, t: [f64; 2], d: f64, length: f64, along: Vec3) -> Bore {
        Bore { point: Vec3::new(x, y, 0.0), axis, d, t, slot: Some(Slot { length, along }), faces: Vec::new(), rims: Vec::new() }
    }

    /// Bodies of round holes and slots on a lattice, offsets at the tolerance's edges. `hostile`
    /// plants values the index must not trust.
    fn bodies(rng: &mut Rng, count: usize, holes: usize, slots: usize, tol: f64, hostile: bool) -> Vec<Vec<Bore>> {
        let axes = [z(), z(), z(), Vec3::new(0.0, 0.0, -1.0), tilt(1e-3), tilt(4e-3), tilt(6e-3)];
        let jitter = [0.0, 0.0, tol * 0.5, tol, tol * (1.0 + 1e-9), tol * (1.0 - 1e-9), tol * 2.0, 0.07];
        let alongs = [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2, 0.0),
            Vec3::new(1.0, 1e-5, 0.0),
            Vec3::new(1.0, 1e-3, 0.0),
        ];
        let mut out: Vec<Vec<Bore>> = (0..count).map(|_| Vec::new()).collect();
        for _ in 0..holes {
            let (x, y) = (rng.below(25) as f64 * 5.0, rng.below(25) as f64 * 5.0);
            let body = rng.below(count);
            let z0 = body as f64 * 3.0 + rng.pick(&[0.0, 0.0, 0.04, 0.05, 0.06]);
            let axis = rng.pick(&axes);
            if let Some(b) = out.get_mut(body) {
                b.push(round(x + rng.pick(&jitter), y + rng.pick(&jitter), axis, [z0, z0 + 3.0], rng.pick(&[3.0, 4.0, 6.0])));
            }
        }
        for _ in 0..slots {
            let (x, y) = (rng.below(25) as f64 * 5.0, rng.below(25) as f64 * 5.0);
            let body = rng.below(count);
            let z0 = body as f64 * 3.0 + rng.pick(&[0.0, 0.0, 0.05]);
            let axis = rng.pick(&axes);
            let (d, length) = (4.0, rng.pick(&[4.0, 8.0, 16.0]));
            let (jx, jy) = (rng.pick(&jitter), rng.pick(&jitter));
            if let Some(b) = out.get_mut(body) {
                b.push(slot_at(x + jx, y + jy, axis, [z0, z0 + 3.0], d, length, rng.pick(&alongs)));
            }
        }
        if hostile {
            let bad = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300];
            for _ in 0..3 {
                let body = rng.below(count);
                if let Some(b) = out.get_mut(body)
                    && !b.is_empty()
                {
                    let k = rng.below(b.len());
                    let v = rng.pick(&bad);
                    if let Some(h) = b.get_mut(k) {
                        match rng.below(5) {
                            0 => h.point.x = v,
                            1 => h.t[1] = v,
                            2 => h.d = v,
                            3 => h.axis = Vec3::new(2.0, 0.0, 0.0),
                            _ => {
                                if let Some(s) = h.slot.as_mut() {
                                    s.length = v;
                                } else {
                                    h.point.y = v;
                                }
                            }
                        }
                    }
                }
            }
        }
        out
    }

    fn same_stacks(bodies: &[Vec<Bore>], o: &Options) {
        let refs: Vec<&[Bore]> = bodies.iter().map(Vec::as_slice).collect();
        assert_eq!(format!("{:?}", stacks(&refs, o)), format!("{:?}", stacks_ref(&refs, o)));
    }

    #[test]
    fn indexed_stacks_match_the_all_pairs_stacks_on_random_bodies() {
        for seed in 1..=40u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let tol = *[0.1, 0.1, 0.0, 0.5, 1e-9].get(rng.below(5)).unwrap_or(&0.1);
            let o = Options { touching: *[0.05, 0.0, 1.0].get(rng.below(3)).unwrap_or(&0.05), axis_tolerance: tol };
            let (n, holes, slots) = (1 + rng.below(4), rng.below(150), rng.below(120));
            same_stacks(&bodies(&mut rng, n, holes, slots, tol, false), &o);
        }
    }

    #[test]
    fn indexed_stacks_match_with_values_the_index_cannot_trust() {
        for seed in 1..=40u64 {
            let mut rng = Rng(seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1);
            let o = Options { touching: 0.05, axis_tolerance: 0.1 };
            same_stacks(&bodies(&mut rng, 3, 60, 60, 0.1, true), &o);
        }
        // A tolerance that is not a number, negative or huge keeps the full scan.
        for tol in [f64::NAN, -1.0, 1e300, f64::INFINITY] {
            let mut rng = Rng(7);
            same_stacks(&bodies(&mut rng, 3, 40, 40, 0.1, false), &Options { touching: 0.05, axis_tolerance: tol });
        }
    }

    #[test]
    fn slots_join_a_line_by_one_sort_as_they_do_pass_by_pass() {
        // Stretches scattered along a line, short against the gaps or long, so that some
        // slots chain to a member's stretch through other slots and some reach none; a few
        // that are not numbers or have no end.
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let mut chained = 0;
        for case in 0..2000usize {
            let (span, long) = (rng.pick(&[5.0, 40.0, 400.0]), rng.pick(&[0.5, 3.0, 30.0]));
            let touching = rng.pick(&[0.0, 0.05, 1.0]);
            let stretch = |rng: &mut Rng| {
                let t0 = (rng.unit() * span * 4.0).round() / 4.0;
                match rng.below(60) {
                    0 => (f64::NAN, t0),
                    1 => (t0, f64::INFINITY),
                    2 => (f64::NEG_INFINITY, t0),
                    _ => (t0, t0 + (rng.unit() * long * 4.0).round() / 4.0),
                }
            };
            let stretches: Vec<(f64, f64)> = (0..rng.below(4)).map(|_| stretch(&mut rng)).collect();
            let taken: Vec<(usize, (f64, f64))> = (0..rng.below(40)).map(|k| (stretches.len() + k, stretch(&mut rng))).collect();
            let run = |ours: bool| {
                let mut members: Vec<usize> = (0..stretches.len()).collect();
                let mut threaded = vec![false; stretches.len() + taken.len()];
                if ours {
                    join_reached_slots(&mut members, &mut threaded, &taken, |m| stretches.get(m).copied(), touching);
                } else {
                    join_reached_slots_ref(&mut members, &mut threaded, &taken, |m| stretches.get(m).copied(), touching);
                }
                (members, threaded)
            };
            let (new, old) = (run(true), run(false));
            assert_eq!(new, old, "case {case}: stretches {stretches:?}, slots {taken:?}, touching {touching}");
            chained += usize::from(new.0.len() > stretches.len());
        }
        assert!(chained > 300, "only {chained} cases joined a slot");
    }

    /// `lines` lines of two round holes (one per body) at 1 mm, with `slots` slots each along one
    /// of the lines (so none is free), every comparison between lines and slots counted.
    fn lines_and_slots(lines: usize, slots: usize) -> Vec<Vec<Bore>> {
        let holes =
            |body: usize| -> Vec<Bore> { (0..lines).map(|i| round(i as f64, 0.0, z(), [body as f64 * 3.0, body as f64 * 3.0 + 3.0], 4.0)).collect() };
        let on_lines: Vec<Bore> = (0..slots).map(|i| slot_at(i as f64, 0.0, z(), [0.0, 3.0], 4.0, 8.0, Vec3::new(0.0, 1.0, 0.0))).collect();
        vec![holes(0), holes(1), on_lines]
    }

    #[test]
    fn the_refusal_comes_at_the_same_comparison_count_as_before() {
        let o = Options { touching: 0.05, axis_tolerance: 0.1 };
        // The pairs of round holes (one per line), then lines x slots: exactly the ceiling is
        // still an answer, one slot more is the refusal.
        for (slots, refused) in [(1999usize, false), (2000, true)] {
            let b = lines_and_slots(2000, slots);
            let refs: Vec<&[Bore]> = b.iter().map(Vec::as_slice).collect();
            let (new, old) = (stacks(&refs, &o), stacks_ref(&refs, &o));
            assert_eq!(new.is_err(), refused);
            assert_eq!(format!("{new:?}"), format!("{old:?}"));
        }
        assert_eq!(2000 + 2000 * 1999, MAX_CROSSES);
        // Free slots: every pair counts once, F(F-1)/2 ≤ the ceiling at 2828 slots and over it at 2829.
        for (free, refused) in [(2828usize, false), (2829, true)] {
            let one: Vec<Bore> = (0..free).map(|i| slot_at(i as f64 * 3.0, 0.0, z(), [0.0, 3.0], 4.0, 8.0, Vec3::new(0.0, 1.0, 0.0))).collect();
            let (new, old) = (stacks(&[&one], &o), stacks_ref(&[&one], &o));
            assert_eq!(new.is_err(), refused);
            assert_eq!(format!("{new:?}"), format!("{old:?}"));
        }
        const { assert!(2828u64 * 2827 / 2 <= MAX_CROSSES && 2829u64 * 2828 / 2 > MAX_CROSSES) };
    }

    /// Sheet-metal-like walls, in random order: `holes` split holes and `slots` slots on a lattice.
    fn sheet(holes: usize, slots: usize) -> Vec<Wall> {
        let mut rng = Rng(0x1234_5678_9ABC_DEF1);
        let mut v = Vec::new();
        let sites = |k: usize| Vec3::new((k % 25) as f64 * 10.0, (k / 25) as f64 * 10.0, 0.0);
        let half = |p: Vec3, o: Vec3| wall(p, z(), 2.5, [0.0, 2.0], Some(o), false, std::f64::consts::PI);
        let (x, nx) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0));
        for k in 0..holes {
            v.push(half(sites(k), x));
            v.push(half(sites(k), nx));
        }
        for k in 0..slots {
            let p = sites(holes + k);
            v.push(half(p, x));
            v.push(half(p + x * 6.0, nx));
        }
        rng.shuffle(&mut v);
        for (i, w) in v.iter_mut().enumerate() {
            w.faces = vec![i];
        }
        v
    }

    /// The comparison counts, new then old, of the pairing: `(one_cylinder, slot_of)`.
    fn pairing_counts(w: &[Wall]) -> ([u64; 2], [u64; 2]) {
        probe::take();
        let new = pair_walls(w);
        let n = probe::take();
        let old = pair_walls_ref(w);
        let o = probe::take();
        assert_eq!(format!("{new:?}"), format!("{old:?}"));
        ([n[probe::ONE_CYLINDER], n[probe::SLOT_OF]], [o[probe::ONE_CYLINDER], o[probe::SLOT_OF]])
    }

    /// `(line x slot tests, slot-line tests)`, new then old, of the stacks pass.
    fn stacks_counts(b: &[Vec<Bore>], o: &Options) -> ([u64; 2], [u64; 2]) {
        let refs: Vec<&[Bore]> = b.iter().map(Vec::as_slice).collect();
        probe::take();
        let new = stacks(&refs, o);
        let n = probe::take();
        let old = stacks_ref(&refs, o);
        let c = probe::take();
        assert_eq!(format!("{new:?}"), format!("{old:?}"));
        ([n[probe::LINE_SLOT], n[probe::SAME_SLOT_LINE]], [c[probe::LINE_SLOT], c[probe::SAME_SLOT_LINE]])
    }

    /// A 25 x 12 lattice of lines of two holes (one per body), and as many slots on lattice sites
    /// between them (free).
    fn plates() -> Vec<Vec<Bore>> {
        let lattice = |k: usize| ((k % 25) as f64 * 10.0, (k / 25) as f64 * 10.0);
        let holes = |body: usize| -> Vec<Bore> {
            (0..300)
                .map(|k| {
                    let (x, y) = lattice(k);
                    round(x, y, z(), [body as f64 * 3.0, body as f64 * 3.0 + 3.0], 4.0)
                })
                .collect()
        };
        let free: Vec<Bore> = (0..300)
            .map(|k| {
                let (x, y) = lattice(k);
                slot_at(x + 5.0, y + 5.0, z(), [0.0, 3.0], 4.0, 8.0, Vec3::new(0.0, 1.0, 0.0))
            })
            .collect();
        vec![holes(0), holes(1), free]
    }

    #[test]
    fn the_index_saves_most_of_the_comparisons() {
        let (new, old) = pairing_counts(&sheet(400, 100));
        // Slot ends sit a slot's length apart, so only their size can prune them: no gain on one size.
        assert!(new[0] * 20 < old[0] && new[1] <= old[1], "pairing {new:?} against {old:?}");
        let (new, old) = stacks_counts(&plates(), &Options { touching: 0.05, axis_tolerance: 0.1 });
        assert!(new[0] * 10 < old[0] && new[1] * 10 < old[1], "stacks {new:?} against {old:?}");
    }

    /// Prints the counts before and after on a realistic input:
    /// `cargo test --profile profiling -p solidcraft-feature-holes --lib -- --ignored --nocapture hole_stacks`.
    #[test]
    #[ignore = "bench: prints comparison counts"]
    fn bench_hole_stacks_comparison_counts() {
        let (n, o) = pairing_counts(&sheet(400, 100));
        println!("pairing (400 split holes + 100 slots, 1000 partial walls): one_cylinder {} -> {}, slot_of {} -> {}", o[0], n[0], o[1], n[1]);
        let (n, o) = stacks_counts(&plates(), &Options { touching: 0.05, axis_tolerance: 0.1 });
        println!("stacks (300 lines, 300 slots, none on a line): line x slot tests {} -> {}, slot pair tests {} -> {}", o[0], n[0], o[1], n[1]);
    }
}
