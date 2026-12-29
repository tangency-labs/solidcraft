// Written for solidcorex. Apache-2.0.
//! The structure of a body record (research 86 `IS2`): the pin's one-defect fixtures are
//! refused each with its own typed cause at its own entity, every valid shape is accepted, and
//! the hostile cases (item budget, knots, weights, nesting) are bounded. These are the truths of
//! the pin's `brep/tests.rs` structural refusals, with causes where the pin has text.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

mod common;

use common::fixtures::*;
use scx_num::error::ErrorKind;
use solidcraft_solidcore_compat::record::blend::*;
use solidcraft_solidcore_compat::record::{
    BlendWhy, Brep, Curve, Edge, Loop, MAX_DEPTH, MAX_ITEMS, MAX_SHELLS, MAX_SPLINE_CONTROLS, OrientedFace, Region, Shell, Site, StructureCause as C,
    Surface, Table, Vertex,
};

/// An edit of an offset definition's record.
type OffsetEdit = fn(&mut OffsetDefinitionRecord);

fn refused(b: &Brep) -> (Site, C) {
    let Err(e) = b.validate() else { panic!("accepted") };
    (e.site, e.cause)
}

#[test]
fn every_valid_shape_is_accepted() {
    for (name, b) in
        [("sheet", sheet()), ("closed", tetra()), ("void", hollow()), ("lower forms", sheet_with_lower_forms()), ("cylinder", cylinder(2.0, 3.0))]
    {
        b.validate().unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

#[test]
fn one_defect_fixtures_are_refused_each_for_its_cause() {
    let cases: Vec<(&str, Site, C, Brep)> = vec![
        ("tolerance", Site::Body, C::Tolerance, {
            let mut b = sheet();
            b.tolerance = f64::NAN;
            b
        }),
        ("vertex tolerance", Site::Vertex(0), C::Tolerance, {
            let mut b = sheet();
            b.vertices[0].tolerance = 0.0;
            b
        }),
        ("coordinate", Site::Vertex(0), C::Coordinate, {
            let mut b = sheet();
            b.vertices[0].point[0] = 1e13;
            b
        }),
        ("edge reference", Site::Use { face: 0, r#loop: 0, position: 0 }, C::Reference, {
            let mut b = sheet();
            if let Loop::Edges { edges } = &mut b.faces[0].loops[0] {
                edges[0].edge = u32::MAX;
            }
            b
        }),
        ("edge vertices", Site::Edge(0), C::Reference, {
            let mut b = sheet();
            b.edges[0].vertices[0] = u32::MAX;
            b
        }),
        ("disconnected loop", Site::Use { face: 0, r#loop: 0, position: 1 }, C::DisconnectedLoop, {
            let mut b = sheet();
            if let Loop::Edges { edges } = &mut b.faces[0].loops[0] {
                edges.swap(1, 2);
            }
            list_uses(&mut b);
            b
        }),
        ("reversed use", Site::Use { face: 0, r#loop: 0, position: 1 }, C::DisconnectedLoop, {
            let mut b = sheet();
            if let Loop::Edges { edges } = &mut b.faces[0].loops[0] {
                edges[1].forward = false;
            }
            list_uses(&mut b);
            b
        }),
        ("outer vertex loop", Site::Face(0), C::OuterLoopNotEdges, {
            let mut b = sheet_with_lower_forms();
            b.faces[0].loops.swap(0, 1);
            b
        }),
        ("missing use", Site::Edge(0), C::UseList, {
            let mut b = tetra();
            b.edges[0].uses.pop();
            b
        }),
        ("repeated use", Site::Edge(0), C::UseMismatch, {
            let mut b = tetra();
            let first = b.edges[0].uses[0];
            b.edges[0].uses[1] = first;
            b
        }),
        ("primary not first", Site::Edge(0), C::PrimaryUse, {
            let mut b = tetra();
            b.edges[0].uses.reverse();
            b
        }),
        ("upper", Site::Edge(0), C::UseMismatch, {
            let mut b = tetra();
            b.edges[0].uses[1].upper = !b.edges[0].uses[1].upper;
            b
        }),
        ("wire edge with uses", Site::Shell(1), C::WireEdgeUsed, {
            let mut b = sheet_with_lower_forms();
            let u = b.edges[0].uses[0];
            b.edges[4].uses.push(u);
            b
        }),
        ("edge interval outside a spline", Site::Edge(0), C::OutsideDomain, {
            let mut b = sheet();
            b.edges[0].curve = Curve::Spline { knots: vec![0., 0., 1., 1.], points: vec![SQUARE[0], SQUARE[1]] };
            b.edges[0].interval = [0.0, 1.5];
            b
        }),
        ("empty edge interval", Site::Edge(0), C::EmptyInterval, {
            let mut b = sheet();
            b.edges[0].interval = [1.0, 1.0];
            b
        }),
        ("face domain outside a spline surface", Site::Face(0), C::OutsideDomain, {
            let mut b = sheet();
            b.faces[0].surface = Surface::Spline {
                u_knots: vec![0., 0., 1., 1.],
                v_knots: vec![0., 0., 1., 1.],
                points: vec![vec![[0.; 3], [0., 1., 0.]], vec![[1., 0., 0.], [1., 1., 0.]]],
            };
            b
        }),
        ("edges out of order", Site::Use { face: 0, r#loop: 0, position: 0 }, C::Order(Table::Edges), {
            let mut b = sheet();
            b.edges.swap(0, 1);
            for f in &mut b.faces {
                for l in &mut f.loops {
                    if let Loop::Edges { edges } = l {
                        for u in edges {
                            u.edge = [1, 0, 2, 3][u.edge as usize];
                        }
                    }
                }
            }
            list_uses(&mut b);
            b
        }),
        ("vertices out of order", Site::Edge(0), C::Order(Table::Vertices), {
            let mut b = sheet();
            b.vertices.swap(0, 1);
            for e in &mut b.edges {
                e.vertices = e.vertices.map(|v| [1, 0, 2, 3][v as usize]);
            }
            b
        }),
        ("faces out of order", Site::Shell(0), C::Order(Table::Faces), {
            let mut b = tetra();
            if let Shell::Faces { faces, .. } = &mut b.shells[0] {
                faces.swap(0, 1);
            }
            b
        }),
        ("orphan vertex", Site::Body, C::Order(Table::Vertices), {
            let mut b = sheet();
            b.vertices.push(Vertex { point: [9.0; 3], tolerance: TOL });
            b
        }),
        ("shell twice in a region", Site::Region(2), C::ShellListedTwice, {
            let mut b = hollow();
            let void = b.regions.last_mut().unwrap();
            void.shells.push(void.shells[0]);
            b
        }),
        ("void infinite region", Site::Region(0), C::InfiniteVoid, {
            let mut b = sheet();
            b.regions[0].void = true;
            b
        }),
        ("open outer shell", Site::Shell(0), C::ShellRegions { closed: false }, {
            let mut b = sheet();
            b.regions.push(Region { shells: vec![0], void: false });
            b
        }),
        ("closed shell in one region", Site::Shell(0), C::ShellRegions { closed: true }, {
            let mut b = tetra();
            b.regions.pop();
            b
        }),
        ("bounded region without shells", Site::Region(2), C::NoOuterShell, {
            let mut b = tetra();
            b.regions.push(Region { shells: vec![], void: true });
            b
        }),
        ("unlisted shell", Site::Shell(1), C::ShellRegions { closed: true }, {
            let mut b = hollow();
            b.regions[1].shells.pop();
            b.regions.pop();
            b
        }),
        ("face used three times", Site::Face(0), C::FaceUses, {
            let mut b = tetra();
            if let Shell::Faces { faces, .. } = &mut b.shells[0] {
                faces.push(OrientedFace { face: 0, forward: false });
                faces.push(OrientedFace { face: 0, forward: true });
            }
            b
        }),
        ("face twice in one shell", Site::Face(0), C::FaceSides, {
            let mut b = tetra();
            if let Shell::Faces { faces, .. } = &mut b.shells[0] {
                faces.push(OrientedFace { face: 0, forward: false });
            }
            b
        }),
        ("open loop", Site::Loop { face: 0, r#loop: 0 }, C::OpenLoop, {
            let mut b = sheet();
            if let Loop::Edges { edges } = &mut b.faces[0].loops[0] {
                edges.pop();
            }
            list_uses(&mut b);
            b
        }),
        ("no shells", Site::Body, C::ShellCount, {
            let mut b = sheet();
            b.shells.clear();
            b.regions[0].shells.clear();
            b
        }),
        ("no regions", Site::Body, C::RegionCount, {
            let mut b = sheet();
            b.regions.clear();
            b
        }),
        ("collapsed line", Site::Edge(1), C::CollapsedLine, {
            let mut b = sheet();
            b.edges[1].curve = Curve::Line { start: SQUARE[1], end: SQUARE[1] };
            b
        }),
        ("solid inside a wire", Site::Region(1), C::OuterShellNotFaces, {
            let mut b = sheet_with_lower_forms();
            b.regions.push(solid(vec![1]));
            b
        }),
        ("solid inside a vertex", Site::Region(1), C::OuterShellNotFaces, {
            let mut b = sheet_with_lower_forms();
            b.regions.push(solid(vec![2]));
            b
        }),
        ("solid with a wire before its faces", Site::Region(1), C::OuterShellNotFaces, {
            // the same region with its faces first is accepted: see
            // `a_wire_in_a_solid_comes_after_its_outer_shell`
            let mut b = tetra_with_a_wire();
            b.regions[1].shells = vec![1, 0];
            b
        }),
    ];
    for (name, site, cause, body) in cases {
        assert_eq!(refused(&body), (site, cause), "{name}");
        assert_eq!(cause.kind(), ErrorKind::Refused, "{name}");
    }
}

fn solid(shells: Vec<u32>) -> Region {
    Region { shells, void: false }
}

/// The tetrahedron with a wire inside its material.
fn tetra_with_a_wire() -> Brep {
    let mut b = tetra();
    let n = b.vertices.len() as u32;
    let ends = [[0.1, 0.1, 0.1], [0.2, 0.1, 0.1]];
    b.vertices.extend(ends.map(|point| Vertex { point, tolerance: TOL }));
    b.edges.push(Edge {
        nurbs: None,
        curve: Curve::Line { start: ends[0], end: ends[1] },
        interval: [0.0, 1.0],
        vertices: [n, n + 1],
        tolerance: TOL,
        uses: vec![],
    });
    let edges = vec![b.edges.len() as u32 - 1];
    b.shells.push(Shell::Wire { edges });
    b.regions[1].shells.push(1);
    b
}

#[test]
fn a_wire_in_a_solid_comes_after_its_outer_shell() {
    tetra_with_a_wire().validate().unwrap();
}

/// The counts of shells and regions are bounded, and the largest are still let through.
#[test]
fn shells_and_regions_are_counted_to_their_limits() {
    // the sheet and vertex shells beside it, `n` shells in all
    let crowd = |n: usize| {
        let mut b = sheet();
        for i in 1..n {
            b.vertices.push(Vertex { point: [5.0, i as f64, 0.0], tolerance: TOL });
            let vertex = b.vertices.len() as u32 - 1;
            b.shells.push(Shell::Vertex { vertex });
            b.regions[0].shells.push(i as u32);
        }
        b
    };
    crowd(MAX_SHELLS).validate().unwrap();
    assert_eq!(refused(&crowd(MAX_SHELLS + 1)), (Site::Body, C::ShellCount));
    // each shell parts at most two regions, and one more lies outside: as many are counted
    // through, and refused for what they are
    let empty = |n: usize| {
        let mut b = sheet();
        b.regions.resize(n, solid(vec![]));
        b
    };
    let most = 2 * MAX_SHELLS + 1;
    assert_eq!(refused(&empty(most)), (Site::Region(1), C::NoOuterShell));
    assert_eq!(refused(&empty(most + 1)), (Site::Body, C::RegionCount));
}

#[test]
fn the_item_budget_bounds_input_records_and_not_the_callers_own() {
    let mut big = sheet();
    big.edges[0].curve = Curve::Polyline { points: (0..MAX_ITEMS).map(|i| [i as f64 * 1e-6, 0.0, 0.0]).collect() };
    let e = big.validate().unwrap_err();
    assert_eq!(e.cause, C::Budget);
    assert_eq!(e.kind(), ErrorKind::Exhausted);
    // Within a budget the caller sets, the same record is well formed, and every other rule
    // still holds.
    big.validate_within(usize::MAX).unwrap();
    if let Curve::Polyline { points } = &mut big.edges[0].curve {
        points[1] = points[0];
    }
    assert_eq!(big.validate_within(usize::MAX).unwrap_err().cause, C::CollapsedSegment);
}

fn one_curve(c: &Curve) -> Result<(), C> {
    c.validate(MAX_ITEMS).map_err(|e| e.cause)
}

/// A line needs two ends, and a polyline two points: of its own, and as the leader of an
/// intersection, which alone may stand still for a step.
#[test]
fn lines_and_polylines_need_two_points() {
    let line = |end| Curve::Line { start: [1.0, 2.0, 3.0], end };
    assert_eq!(one_curve(&line([1.0, 2.0, 3.0])), Err(C::CollapsedLine));
    one_curve(&line([1.0, 2.0, 3.0 + 1e-15])).unwrap();
    let poly = |points: &[[f64; 3]]| Curve::Polyline { points: points.to_vec() };
    let (a, b) = ([0.0; 3], [1.0, 0.0, 0.0]);
    for few in [&[][..], &[a]] {
        assert_eq!(one_curve(&poly(few)), Err(C::ShortPolyline));
        assert_eq!(one_curve(&crossing(poly(few), 1e-6)), Err(C::ShortPolyline));
    }
    one_curve(&poly(&[a, b])).unwrap();
    one_curve(&crossing(poly(&[a, b]), 1e-6)).unwrap();
    assert_eq!(one_curve(&poly(&[a, a, b])), Err(C::CollapsedSegment));
    one_curve(&crossing(poly(&[a, a, b]), 1e-6)).unwrap();
}

/// The curve two planes meet in, traced from `leader`.
fn crossing(leader: Curve, tolerance: f64) -> Curve {
    Curve::SurfaceIntersection { surfaces: Box::new([plane(), plane()]), leader: Box::new(leader), tolerance }
}

/// An intersection's tolerance is from nought to a metre, and its leader a polyline or a plain
/// spline: every other kind is refused, each being a sound curve by itself.
#[test]
fn an_intersection_has_a_tolerance_and_a_leader_to_trace() {
    let (a, b) = ([0.0; 3], [1.0, 0.0, 0.0]);
    let poly = || Curve::Polyline { points: vec![a, b] };
    for t in [0.0, 1e-300, 1.0, 1e3] {
        one_curve(&crossing(poly(), t)).unwrap_or_else(|e| panic!("{t}: {e}"));
    }
    for t in [-1e-300, -1.0, 1000.1, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        let got = one_curve(&crossing(poly(), t));
        assert_eq!(got, Err(C::IntersectionTolerance), "{t}");
    }
    let knots = || vec![0., 0., 1., 1.];
    one_curve(&crossing(Curve::Spline { knots: knots(), points: vec![a, b] }, 1e-6)).unwrap();
    for leader in [
        Curve::Line { start: a, end: b },
        Curve::Circle { frame: frame(a), radius: 1.0 },
        Curve::Ellipse { frame: frame(a), radii: [2.0, 1.0] },
        Curve::RationalSpline { knots: knots(), homogeneous: vec![[0., 0., 0., 1.], [1., 0., 0., 1.]] },
        crossing(poly(), 1e-6),
    ] {
        one_curve(&leader).unwrap();
        let what = format!("{leader:?}");
        let got = one_curve(&crossing(leader, 1e-6));
        assert_eq!(got, Err(C::IntersectionLeader), "{what}");
    }
}

/// A torus' tube starts within a turn either way: of its own, and as a face's label, which has
/// a check of its own.
#[test]
fn a_tube_starts_within_a_turn() {
    use std::f64::consts::TAU;
    let torus = |major, tube_start| Surface::Torus { frame: frame([0.0; 3]), major_radius: major, minor_radius: 1.0, tube_start };
    let alone = |t| torus(3.0, t).validate(MAX_ITEMS).map_err(|e| e.cause);
    let label = |major, t| {
        let mut b = cylinder(2.0, 3.0);
        b.faces[0].surface = torus(major, t);
        b.validate().map_err(|e| (e.site, e.cause))
    };
    for t in [0.0, 1.0, -1.0, TAU, -TAU] {
        assert_eq!(alone(t), Ok(()), "{t}");
        // a label may be a torus whose tube reaches its axis, a ring of its own may not
        assert_eq!(label(3.0, t), Ok(()), "{t}");
        assert_eq!(label(0.5, t), Ok(()), "{t}");
    }
    for t in [TAU.next_up(), -TAU.next_up(), f64::INFINITY, f64::NAN] {
        assert_eq!(alone(t), Err(C::TubeStart), "{t}");
        assert_eq!(label(3.0, t), Err((Site::Face(0), C::TubeStart)), "{t}");
    }
}

#[test]
fn spline_domains_weights_and_nesting_are_bounded() {
    let spline = |k: Vec<f64>| Curve::Spline { knots: k, points: vec![[0.0; 3], [1.0, 0.0, 0.0]] };
    one_curve(&spline(vec![0., 0., 1., 1.])).unwrap();
    assert_eq!(one_curve(&spline(vec![0., 0., 0., 0.])), Err(C::EmptyDomain));
    assert_eq!(one_curve(&spline(vec![0., 1., 0., 1.])), Err(C::UnorderedKnots));
    assert_eq!(one_curve(&spline(vec![0., 0., 1e13, 1.])), Err(C::Coordinate));
    // Too few knots for two points, and a degree past the points.
    assert_eq!(one_curve(&spline(vec![0., 1.])), Err(C::SplineShape));
    // #25446: up to MAX_SPLINE_CONTROLS points per direction (the pin's 131072, was 4096).
    let line_of = |n: usize| {
        let mut knots = vec![0.0];
        knots.extend((0..n).map(|i| i as f64));
        knots.push((n - 1) as f64);
        Curve::Spline { knots, points: (0..n).map(|i| [i as f64, 0.0, 0.0]).collect() }
    };
    one_curve(&line_of(4097)).unwrap();
    one_curve(&line_of(MAX_SPLINE_CONTROLS)).unwrap();
    assert_eq!(one_curve(&line_of(MAX_SPLINE_CONTROLS + 1)), Err(C::SplineShape));
    // A knot repeated past degree + 1: degree 1 allows two copies.
    let c = Curve::Spline { knots: vec![0., 0., 0., 1., 1.], points: vec![[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]] };
    assert_eq!(one_curve(&c), Err(C::KnotMultiplicity));
    let rational = Curve::RationalSpline { knots: vec![0., 0., 1., 1.], homogeneous: vec![[0., 0., 0., 0.], [1., 0., 0., 1.]] };
    assert_eq!(one_curve(&rational), Err(C::Weight));
    // Geometry nested past the cap: an intersection curve of surfaces whose revolution profile
    // is again such a curve, MAX_DEPTH + 1 deep.
    let mut nested = Curve::Line { start: [0.0; 3], end: [1.0, 0.0, 0.0] };
    for _ in 0..=MAX_DEPTH {
        nested = Curve::SurfaceIntersection {
            surfaces: Box::new([
                Surface::PlacedRevolution {
                    profile: Box::new(nested),
                    origin: [0.0; 3],
                    axis: [0.0, 0.0, 1.0],
                    matrix: [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]],
                    forward: true,
                },
                plane(),
            ]),
            leader: Box::new(Curve::Polyline { points: vec![[0.0; 3], [1.0, 0.0, 0.0]] }),
            tolerance: 1e-6,
        };
    }
    let e = nested.validate(MAX_ITEMS).unwrap_err();
    assert_eq!((e.cause, e.kind()), (C::Depth, ErrorKind::Exhausted));
}

fn plane() -> Surface {
    Surface::Plane { origin: [0.0; 3], u_axis: [1., 0., 0.], v_axis: [0., 1., 0.] }
}

fn labels_need_their_forms(b: &Brep) -> Result<(), C> {
    b.validate().map_err(|e| e.cause)
}

#[test]
fn a_label_is_its_form_and_a_form_names_only_what_has_one() {
    let frame = solidcraft_solidcore_compat::record::Frame { origin: [0.0; 3], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] };
    // A circle edge without its form.
    let mut b = cylinder(2.0, 3.0);
    b.edges[0].nurbs = None;
    assert_eq!(labels_need_their_forms(&b), Err(C::LabelWithoutForm));
    // A form on a plane.
    let mut b = cylinder(2.0, 3.0);
    b.faces[1].nurbs = b.faces[0].nurbs.clone();
    assert_eq!(labels_need_their_forms(&b), Err(C::FormOnWrongKind));
    // A form that is not a spline.
    let mut b = cylinder(2.0, 3.0);
    b.faces[0].nurbs = Some(plane());
    assert_eq!(labels_need_their_forms(&b), Err(C::FormNotNurbs));
    // A wall without its form.
    let mut b = cylinder(2.0, 3.0);
    b.faces[0].nurbs = None;
    assert_eq!(labels_need_their_forms(&b), Err(C::LabelWithoutForm));
    // A bare cone or torus keeps the plain limits; with a form they may be degenerate.
    let cone = |half: f64| Surface::Cone { frame: frame.clone(), radius_at_origin: 1.0, half_angle: half };
    assert_eq!(cone(1e-13).validate(MAX_ITEMS).unwrap_err().cause, C::ConeDimensions);
    cone(0.3).validate(MAX_ITEMS).unwrap();
    let torus = |major: f64| Surface::Torus { frame: frame.clone(), major_radius: major, minor_radius: 2.0, tube_start: 0.0 };
    assert_eq!(torus(1.0).validate(MAX_ITEMS).unwrap_err().cause, C::RingTorus);
    torus(3.0).validate(MAX_ITEMS).unwrap();
    let mut b = cylinder(2.0, 3.0);
    b.faces[0].surface = cone(1e-13);
    assert_eq!(labels_need_their_forms(&b), Ok(()), "a degenerate label with its form");
}

fn curve3() -> NurbsCurveRecord {
    NurbsCurveRecord {
        dim: 3,
        points_3d: true,
        degree: 1,
        knots: vec![0., 0., 1., 1.],
        points: vec![[0.; 3], [1., 2., 3.]],
        weights: Some(vec![1., 2.]),
    }
}

fn net() -> NurbsSurfaceRecord {
    NurbsSurfaceRecord {
        u_degree: 1,
        v_degree: 1,
        u_count: 2,
        v_count: 2,
        u_knots: vec![0., 0., 1., 1.],
        v_knots: vec![0., 0., 1., 1.],
        points: vec![[0.; 3], [0., 1., 0.], [1., 0., 0.], [1., 1., 0.]],
        weights: None,
    }
}

fn free() -> SupportRecord {
    SupportRecord::Nurbs { kind: SupportKindRecord::Free, form: net(), revolution: None, plane: None }
}

fn procedural(inner: Option<ProceduralBlendRecord>) -> BlendDefinitionRecord {
    BlendDefinitionRecord {
        supports: [free(), inner.map_or_else(free, |p| SupportRecord::Blend(Box::new(p)))],
        sides: [1.0, -1.0],
        radius: RadiusRecord::Constant { offsets: [1.0, 1.0] },
        order: 1,
        thumbweight: 0.5,
        leader: curve3(),
        seeds: [curve3(), curve3()],
        bound: 1e-6,
        map: ParameterMapRecord { a: [0.0, 1.0], b: [2.0, 3.0], swapped: false },
        chamfer: None,
    }
}

fn exact_round() -> ExactRoundDefinition {
    ExactRoundDefinition {
        class: ExactClassRecord::Circle,
        supports: [free(), free()],
        radius: 3.0,
        order: 1,
        leader: None,
        inputs: ClassInputsRecord {
            uv: [[0.1, 0.2], [0.3, 0.4]],
            offsets: [3.0, -3.0],
            centre: [1., 2., 3.],
            tol: 1e-9,
            ball_on_collapsed: true,
            radii_can_change: false,
        },
        chamfer: None,
        leader_map: LeaderMapRecord { a: 0.5, b: 2.0, along_v: true },
        net_kind: ExactNetKindRecord::BSpline,
    }
}

fn blend_face(d: BlendDefinition) -> Surface {
    Surface::Blend { definition: Box::new(d) }
}

type CurveEdit = Box<dyn Fn(&mut NurbsCurveRecord)>;
type NetEdit = Box<dyn Fn(&mut NurbsSurfaceRecord)>;

fn blend_why(d: BlendDefinition) -> Option<(&'static str, BlendWhy)> {
    match blend_face(d).validate(MAX_ITEMS) {
        Ok(()) => None,
        Err(e) => match e.cause {
            C::Blend { field, why } => Some((field, why)),
            other => panic!("not a blend cause: {other:?}"),
        },
    }
}

fn proc(f: impl FnOnce(&mut BlendDefinitionRecord)) -> BlendDefinition {
    let mut d = procedural(None);
    f(&mut d);
    BlendDefinition::Procedural(Box::new(d))
}

fn exact_with(f: impl FnOnce(&mut ExactRoundDefinition)) -> BlendDefinition {
    let mut d = exact_round();
    f(&mut d);
    BlendDefinition::ExactRound(Box::new(d))
}

/// Blends nest in blends to three levels, counting the outer one.
fn nest(levels: u32) -> BlendDefinition {
    let mut inner: Option<ProceduralBlendRecord> = None;
    for _ in 1..levels {
        inner = Some(ProceduralBlendRecord { definition: procedural(inner.take()), net: net() });
    }
    BlendDefinition::Procedural(Box::new(procedural(inner)))
}

#[test]
fn blend_definitions_are_checked_for_structure() {
    use BlendWhy as W;
    assert_eq!(blend_why(proc(|_| {})), None);
    assert_eq!(blend_why(BlendDefinition::ExactRound(Box::new(exact_round()))), None);

    // Nesting: three levels hold, a fourth does not.
    assert_eq!(blend_why(nest(3)), None);
    assert_eq!(blend_why(nest(4)), Some(("definition.supports", W::TooDeep)));

    // Curves.
    let bad_curve: Vec<(&str, CurveEdit, W)> = vec![
        ("dimension", Box::new(|c| c.dim = 4), W::CurveDimension),
        (
            "2d points",
            Box::new(|c| {
                c.dim = 3;
                c.points_3d = false;
            }),
            W::CurveDimension,
        ),
        ("degree", Box::new(|c| c.degree = 0), W::CurveDegree),
        ("as many points as degree", Box::new(|c| c.degree = 2), W::CurveDegree),
        (
            "knots",
            Box::new(|c| {
                c.knots.pop();
            }),
            W::CurveKnotCount,
        ),
        ("weights", Box::new(|c| c.weights = Some(vec![1.0])), W::CurveWeights),
        ("nan weight", Box::new(|c| c.weights = Some(vec![1.0, f64::NAN])), W::CurveWeights),
        ("nan point", Box::new(|c| c.points[0][0] = f64::NAN), W::CurveNumbers),
    ];
    for (name, edit, why) in bad_curve {
        let got = blend_why(proc(|d| edit(&mut d.leader)));
        assert_eq!(got, Some(("definition.leader", why)), "{name}");
    }

    // Surfaces (a support's form).
    let bad_net: Vec<(&str, NetEdit, W)> = vec![
        ("degree", Box::new(|s| s.u_degree = 0), W::SurfaceDegree),
        (
            "count",
            Box::new(|s| {
                s.points.pop();
            }),
            W::SurfaceCount,
        ),
        ("knots", Box::new(|s| s.v_knots.push(1.0)), W::SurfaceKnotCount),
        ("weights", Box::new(|s| s.weights = Some(vec![1.0])), W::SurfaceWeights),
        ("nan", Box::new(|s| s.points[1][1] = f64::INFINITY), W::SurfaceNumbers),
    ];
    for (name, edit, why) in bad_net {
        let got = blend_why(proc(|d| {
            if let SupportRecord::Nurbs { form, .. } = &mut d.supports[0] {
                edit(form);
            }
        }));
        assert_eq!(got, Some(("definition.supports", why)), "{name}");
    }

    // Numbers and the chamfer rules.
    assert_eq!(blend_why(proc(|d| d.thumbweight = f64::NAN)), Some(("definition", W::DefinitionNumbers)));
    let setbacks = |size, wedge| {
        proc(move |d| {
            d.chamfer = Some(ChamferRecord { size, wedge, kind: ChamferKindRecord::Setbacks });
            d.radius = RadiusRecord::Edge;
            d.order = 0;
        })
    };
    assert_eq!(blend_why(setbacks(ChamferSizeRecord::Distances([1.0, 2.0]), 0.0)), None);
    for (size, wedge) in [
        (ChamferSizeRecord::Distances([0.0, 2.0]), 0.0),
        (ChamferSizeRecord::Distances([1.0, 2.0]), 0.5),
        (ChamferSizeRecord::DistanceAngle { distance: 1.0, angle: 0.5 }, 0.0),
    ] {
        assert_eq!(blend_why(setbacks(size, wedge)), Some(("definition.chamfer", W::Setbacks)));
    }
    // Only a chamfer of setbacks has the edge for its radius, and it has order 0.
    assert_eq!(blend_why(proc(|d| d.radius = RadiusRecord::Edge)), Some(("definition.radius", W::SetbackRadius)));
    assert_eq!(blend_why(proc(|d| d.radius = RadiusRecord::EqualSetback)), Some(("definition.radius", W::LocalWedge)));
    assert_eq!(
        blend_why(proc(|d| {
            d.radius = RadiusRecord::EqualSetback;
            d.order = 0;
            d.chamfer = Some(ChamferRecord { size: ChamferSizeRecord::Distances([1.0, 1.0]), wedge: 0.0, kind: ChamferKindRecord::Offsets });
        })),
        None
    );
    // two setbacks that differ are held in the local wedge too (pin #34313, its code 7): both
    // positive, else refused
    let local = |size: [f64; 2]| {
        blend_why(proc(|d| {
            d.radius = RadiusRecord::EqualSetback;
            d.order = 0;
            d.chamfer = Some(ChamferRecord { size: ChamferSizeRecord::Distances(size), wedge: 1.5, kind: ChamferKindRecord::Offsets });
        }))
    };
    assert_eq!(local([1.0, 2.0]), None);
    assert_eq!(local([0.2, 0.3]), None);
    for size in [[1.0, 0.0], [0.0, 1.0], [-1.0, 2.0]] {
        assert_eq!(local(size), Some(("definition.radius", W::LocalWedge)), "{size:?}");
    }

    // Offsets.
    let offset_with = |f: OffsetEdit| {
        let mut d =
            OffsetDefinitionRecord { base: net(), distance: -0.5, bound: 1e-6, map: ParameterMapRecord { a: [0.0; 2], b: [1.0; 2], swapped: false } };
        f(&mut d);
        blend_why(BlendDefinition::Offset(Box::new(d)))
    };
    let bad_offset: [(OffsetEdit, Option<(&str, W)>); 8] = [
        (|_| {}, None),
        (|o| o.base.v_knots.push(1.0), Some(("offset.base", W::SurfaceKnotCount))),
        (|o| o.distance = f64::NAN, Some(("offset", W::DefinitionNumbers))),
        (|o| o.bound = f64::INFINITY, Some(("offset", W::DefinitionNumbers))),
        (|o| o.map.a[1] = f64::NAN, Some(("offset", W::DefinitionNumbers))),
        (|o| o.distance = 0.0, Some(("offset.distance", W::OffsetDistance))),
        (|o| o.bound = -1e-9, Some(("offset.bound", W::OffsetBound))),
        (|o| o.map.b[0] = 0.0, Some(("offset.map", W::OffsetMap))),
    ];
    for (edit, want) in bad_offset {
        assert_eq!(offset_with(edit), want);
    }

    // Exact rounds.
    assert_eq!(
        blend_why(exact_with(|r| r.supports[0] = SupportRecord::Blend(Box::new(ProceduralBlendRecord { definition: procedural(None), net: net() })))),
        Some(("supports", W::SupportIsBlend))
    );
    assert_eq!(blend_why(exact_with(|r| r.radius = f64::NAN)), Some(("inputs", W::ExactNumbers)));
    assert_eq!(blend_why(exact_with(|r| r.leader_map.b = 0.0)), Some(("leader_map", W::SingularMap)));
    assert_eq!(blend_why(exact_with(|r| r.radius = 0.0)), Some(("radius", W::BallRadius)));
    assert_eq!(blend_why(exact_with(|r| r.order = 0)), Some(("order", W::BallOrder)));
    let chord = |f: &dyn Fn(&mut ExactRoundDefinition)| {
        exact_with(|r| {
            r.class = ExactClassRecord::Chord;
            r.order = 0;
            r.radius = 0.0;
            r.chamfer = Some(ChamferRecord { size: ChamferSizeRecord::Chord(1.0), wedge: 0.0, kind: ChamferKindRecord::Offsets });
            f(r);
        })
    };
    assert_eq!(blend_why(chord(&|_| {})), None);
    assert_eq!(blend_why(chord(&|r| r.chamfer = None)), Some(("chamfer", W::ChordSizes)));
    assert_eq!(blend_why(chord(&|r| r.order = 1)), Some(("order", W::ChordOrder)));
    assert_eq!(
        blend_why(chord(&|r| if let Some(c) = &mut r.chamfer {
            c.kind = ChamferKindRecord::Setbacks;
        })),
        Some(("chamfer", W::ExactSetbacks))
    );
}

#[test]
fn a_blend_face_counts_its_definition_against_the_item_budget() {
    let d = proc(|_| {});
    // Seven curves' worth of numbers and two nets: well over a hundred items.
    let e = blend_face(d.clone()).validate(10).unwrap_err();
    assert_eq!(e.cause, C::Budget);
    blend_face(d).validate(1000).unwrap();
}

#[test]
fn an_edge_of_another_kind_is_not_confused_with_a_blend() {
    // The body-level entry point reports the geometry's site, not the body's.
    let mut b = sheet();
    b.edges[2].tolerance = f64::INFINITY;
    assert_eq!(refused(&b), (Site::Edge(2), C::Tolerance));
    let e: &Edge = &b.edges[0];
    assert!(matches!(e.curve, Curve::Line { .. }));
}

#[test]
fn bad_circles_and_intervals_are_refused() {
    // The pin's `arc_of` refusals: a radius of nothing or less, an interval past a turn or empty.
    let frame = solidcraft_solidcore_compat::record::Frame { origin: [0.0; 3], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] };
    for r in [0.0, -1.0, f64::NAN, 1e13] {
        let c = Curve::Circle { frame: frame.clone(), radius: r };
        assert_eq!(c.validate(MAX_ITEMS).unwrap_err().cause, C::Radius, "{r}");
    }
    // An ellipse's second radius is checked as the first.
    let e = Curve::Ellipse { frame: frame.clone(), radii: [1.0, 0.0] };
    assert_eq!(e.validate(MAX_ITEMS).unwrap_err().cause, C::Radius);
    // Intervals on the cylinder fixture's circle (its form's domain is [0, 4]).
    let mut b = cylinder(2.0, 3.0);
    b.edges[0].interval = [0.0, 4.5];
    assert_eq!(refused(&b), (Site::Edge(0), C::OutsideDomain));
    b.edges[0].interval = [3.0, 3.0];
    assert_eq!(refused(&b), (Site::Edge(0), C::EmptyInterval));
    b.edges[0].interval = [f64::NAN, 1.0];
    assert_eq!(refused(&b), (Site::Edge(0), C::Coordinate));
}

fn sweep_why(f: impl FnOnce(&mut solidcraft_solidcore_compat::record::sweep::SweepDefinition)) -> Option<C> {
    let mut d = common::record_samples::sweep();
    f(&mut d);
    Surface::Sweep { definition: Box::new(d) }.validate(MAX_ITEMS).err().map(|e| e.cause)
}

#[test]
fn sweep_definitions_are_checked_for_structure_in_the_pins_order() {
    use solidcraft_solidcore_compat::record::SweepWhy as W;
    use solidcraft_solidcore_compat::record::sweep::{MAX_HALF_ANGLE, MAX_LAW, MAX_STATIONS, SweepMotion};
    type Edit = Box<dyn Fn(&mut solidcraft_solidcore_compat::record::sweep::SweepDefinition)>;
    let motion = |f: fn(&mut [f64; 3], &mut f64, &mut Option<solidcraft_solidcore_compat::record::sweep::RadialLaw>)| -> Edit {
        Box::new(move |d| {
            let SweepMotion::Screw { axis, pitch, law, .. } = &mut d.motion;
            f(axis, pitch, law);
        })
    };
    assert_eq!(sweep_why(|_| {}), None);
    assert_eq!(
        sweep_why(|d| {
            let SweepMotion::Screw { law, .. } = &mut d.motion;
            *law = None;
        }),
        None,
        "a sweep without a law"
    );
    let cases: Vec<(Edit, C)> = vec![
        (Box::new(|d| d.profile = Curve::Line { start: [0.0; 3], end: [1.0, 0.0, 0.0] }), C::Sweep(W::Profile)),
        (motion(|a, _, _| a[2] = 1.1), C::Sweep(W::Axis)),
        (motion(|_, p, _| *p = 0.0), C::Sweep(W::Pitch)),
        (
            motion(|_, _, l| {
                l.as_mut().unwrap().offsets.pop();
            }),
            C::Sweep(W::LawCounts),
        ),
        (
            motion(|_, _, l| {
                let l = l.as_mut().unwrap();
                l.angles = vec![0.0; MAX_LAW + 1];
                l.offsets = vec![0.0; MAX_LAW + 1];
            }),
            C::Sweep(W::LawCounts),
        ),
        (motion(|_, _, l| l.as_mut().unwrap().angles = vec![1.0, 1.0]), C::Sweep(W::LawAngles)),
        (motion(|_, _, l| l.as_mut().unwrap().direction = [0.0, 0.0, 1.0]), C::Sweep(W::LawDirection)),
        (
            Box::new(|d| {
                d.stations = vec![0.0];
                d.half_angles = vec![];
            }),
            C::Sweep(W::Stations),
        ),
        (
            Box::new(|d| {
                d.stations = (0..=MAX_STATIONS).map(|i| i as f64).collect();
                d.half_angles = vec![0.1; MAX_STATIONS];
            }),
            C::Sweep(W::Stations),
        ),
        (Box::new(|d| d.half_angles.push(0.1)), C::Sweep(W::HalfAngleCount)),
        (Box::new(|d| d.stations[2] = 0.5), C::Sweep(W::StationOrder)),
        (Box::new(|d| d.half_angles[0] = 0.0), C::Sweep(W::HalfAngle)),
        (Box::new(|d| d.half_angles[1] = MAX_HALF_ANGLE * 1.01), C::Sweep(W::HalfAngle)),
        (Box::new(|d| d.bound = -1e-9), C::Sweep(W::Bound)),
        (Box::new(|d| d.bound = 1e3 * 1.01), C::Sweep(W::Bound)),
        (Box::new(|d| d.map.b[1] = 0.0), C::Sweep(W::MapScale)),
        (Box::new(|d| d.map.a[0] = f64::NAN), C::Coordinate),
        (motion(|_, p, _| *p = f64::INFINITY), C::Coordinate),
    ];
    for (i, (edit, want)) in cases.into_iter().enumerate() {
        assert_eq!(sweep_why(edit), Some(want), "case {i}");
    }
    // The half angle at its widest is accepted.
    assert_eq!(sweep_why(|d| d.half_angles[0] = MAX_HALF_ANGLE), None);
}

#[test]
fn a_blend_offset_is_checked_with_its_blend_and_numbers() {
    use BlendWhy as W;
    type Case = (fn(&mut BlendOffsetRecord), Option<(&'static str, W)>);
    let with = |f: fn(&mut BlendOffsetRecord)| {
        let mut o = BlendOffsetRecord { blend: ProceduralBlendRecord { definition: procedural(None), net: net() }, distance: 0.5, net_bound: 1e-6 };
        f(&mut o);
        blend_why(BlendDefinition::BlendOffset(Box::new(o)))
    };
    let cases: [Case; 8] = [
        (|_| {}, None),
        (|o| o.distance = f64::NAN, Some(("blend_offset.distance", W::DefinitionNumbers))),
        (|o| o.distance = 0.0, Some(("blend_offset.distance", W::OffsetDistance))),
        (|o| o.distance = -0.5, None),
        (|o| o.net_bound = f64::INFINITY, Some(("blend_offset.net_bound", W::DefinitionNumbers))),
        (|o| o.net_bound = -1e-9, Some(("blend_offset.net_bound", W::OffsetBound))),
        (|o| o.blend.net.v_knots.push(1.0), Some(("net", W::SurfaceKnotCount))),
        // The offset blend counts as the outer level: two more nest, a third is too deep.
        (
            |o| {
                let mut inner = None;
                for _ in 0..3 {
                    inner = Some(ProceduralBlendRecord { definition: procedural(inner.take()), net: net() });
                }
                o.blend.definition = procedural(inner);
            },
            Some(("definition.supports", W::TooDeep)),
        ),
    ];
    for (i, (edit, want)) in cases.into_iter().enumerate() {
        assert_eq!(with(edit), want, "case {i}");
    }
}

#[test]
fn a_plane_support_needs_finite_numbers_and_scales() {
    use BlendWhy as W;
    let plane_with = |f: fn(&mut PlaneSupportRecord)| {
        proc(|d| {
            let mut s = common::record_samples::plane_support();
            if let SupportRecord::Nurbs { form, plane, .. } = &mut s {
                *form = net();
                f(plane.as_mut().unwrap());
            }
            d.supports[0] = s;
        })
    };
    assert_eq!(blend_why(plane_with(|_| {})), None);
    assert_eq!(blend_why(plane_with(|p| p.uv_scale[1] = 0.0)), Some(("definition.supports", W::PlaneSupport)));
    assert_eq!(blend_why(plane_with(|p| p.x_axis[0] = f64::NAN)), Some(("definition.supports", W::PlaneSupport)));
}
