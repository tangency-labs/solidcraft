// Written for solidcorex. Apache-2.0.
//! Sample body records and tree surgery for the record tests: every variant of every record
//! enum, and helpers that edit a value tree at a path.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use solidcraft_solidcore_compat::Value;
use solidcraft_solidcore_compat::record::blend::*;
use solidcraft_solidcore_compat::record::sweep::*;
use solidcraft_solidcore_compat::record::{
    Brep, Change, Curve, Curve2, Edge, EdgeHistory, EdgeOrigin, EdgeUseRef, Face, FaceHistory,
    FaceOrigin, FacePaint, FaceSource, Frame, History, Loop, Metadata, OrientedEdge, OrientedFace,
    Paint, Region, Runtime, Saved, Segment, Shell, SketchRegion, Surface, Vertex,
};

// ---- samples ------------------------------------------------------------------------------

pub fn frame() -> Frame {
    Frame {
        origin: [1.0, 2.0, 3.0],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    }
}

pub fn spline3() -> Curve {
    Curve::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]],
    }
}

pub fn plane() -> Surface {
    Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    }
}

pub fn nurbs_curve() -> NurbsCurveRecord {
    NurbsCurveRecord {
        dim: 3,
        points_3d: true,
        degree: 1,
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![[0.0; 3], [1.0, 2.0, 3.0]],
        weights: Some(vec![1.0, 2.0]),
    }
}

pub fn nurbs_surface() -> NurbsSurfaceRecord {
    NurbsSurfaceRecord {
        u_degree: 1,
        v_degree: 1,
        u_count: 2,
        v_count: 2,
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![[0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
        weights: None,
    }
}

pub fn support(kind: SupportKindRecord, rev: bool) -> SupportRecord {
    SupportRecord::Nurbs {
        kind,
        form: nurbs_surface(),
        revolution: rev.then_some(RevolutionRecord {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
            radius: 2.0,
            semi_angle_deg: 15.0,
        }),
        plane: None,
    }
}

/// A plane support with the placement it was built from (pin #24772).
pub fn plane_support() -> SupportRecord {
    SupportRecord::Nurbs {
        kind: SupportKindRecord::Plane,
        form: nurbs_surface(),
        revolution: None,
        plane: Some(PlaneSupportRecord {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
            uv_scale: [1.0, 2.0],
        }),
    }
}

/// A screw sweep with a radial law (pin `brep::sweep`).
pub fn sweep() -> SweepDefinition {
    SweepDefinition {
        profile: Curve::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[1.0, 0.0, 0.0], [2.0, 0.0, 1.0]],
        },
        motion: SweepMotion::Screw {
            origin: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            pitch: 2.0,
            law: Some(RadialLaw {
                direction: [1.0, 0.0, 0.0],
                angles: vec![0.0, 1.0],
                offsets: vec![0.0, 0.1],
            }),
        },
        stations: vec![0.0, 0.5, 1.0],
        half_angles: vec![0.25, 0.25],
        map: SweepMap {
            a: [0.0, 0.0],
            b: [1.0, 1.0],
            swapped: false,
        },
        bound: 1e-6,
    }
}

pub fn definition(inner: Option<ProceduralBlendRecord>) -> BlendDefinitionRecord {
    BlendDefinitionRecord {
        supports: [
            support(SupportKindRecord::Cone, true),
            inner.map_or_else(
                || support(SupportKindRecord::Free, false),
                |p| SupportRecord::Blend(Box::new(p)),
            ),
        ],
        sides: [1.0, -1.0],
        radius: RadiusRecord::Law(nurbs_curve()),
        order: 2,
        thumbweight: 0.5,
        leader: nurbs_curve(),
        seeds: [nurbs_curve(), nurbs_curve()],
        bound: 1e-6,
        map: ParameterMapRecord {
            a: [0.0, 1.0],
            b: [2.0, 3.0],
            swapped: true,
        },
        chamfer: Some(ChamferRecord {
            size: ChamferSizeRecord::DistanceAngle {
                distance: 1.5,
                angle: 0.7,
            },
            wedge: 1.2,
            kind: ChamferKindRecord::Setbacks,
        }),
    }
}

pub fn exact(class: ExactClassRecord, net_kind: ExactNetKindRecord) -> ExactRoundDefinition {
    ExactRoundDefinition {
        class,
        supports: [
            support(SupportKindRecord::Plane, false),
            support(SupportKindRecord::Torus, true),
        ],
        radius: 3.0,
        order: 1,
        leader: None,
        inputs: ClassInputsRecord {
            uv: [[0.1, 0.2], [0.3, 0.4]],
            offsets: [3.0, -3.0],
            centre: [1.0, 2.0, 3.0],
            tol: 1e-9,
            ball_on_collapsed: true,
            radii_can_change: false,
        },
        chamfer: None,
        leader_map: LeaderMapRecord {
            a: 0.5,
            b: 2.0,
            along_v: true,
        },
        net_kind,
    }
}

/// Every geometry variant, so a face list covers each.
pub fn surfaces() -> Vec<Surface> {
    let net = nurbs_surface();
    let inner = ProceduralBlendRecord {
        definition: definition(None),
        net: net.clone(),
    };
    vec![
        plane(),
        Surface::PlaneThrough {
            origin: [0.0; 3],
            u_point: [1.0, 0.0, 0.0],
            v_point: [0.0, 1.0, 0.0],
        },
        Surface::Cylinder {
            frame: frame(),
            radius: 2.0,
        },
        Surface::Cone {
            frame: frame(),
            radius_at_origin: 1.0,
            half_angle: 0.25,
        },
        Surface::Sphere {
            frame: frame(),
            radius: 4.0,
        },
        Surface::Torus {
            frame: frame(),
            major_radius: 5.0,
            minor_radius: 1.0,
            tube_start: 0.0,
        },
        Surface::Torus {
            frame: frame(),
            major_radius: 5.0,
            minor_radius: 1.0,
            tube_start: 0.5,
        },
        Surface::BallPatch {
            center: [0.0; 3],
            radius: 1.0,
        },
        Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![
                vec![[0.0; 3], [0.0, 1.0, 0.0]],
                vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            ],
        },
        Surface::RationalSpline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: vec![
                vec![[0.0, 0.0, 0.0, 1.0], [0.0, 2.0, 0.0, 2.0]],
                vec![[1.0, 0.0, 0.0, 1.0], [2.0, 2.0, 0.0, 2.0]],
            ],
        },
        Surface::PlacedRevolution {
            profile: Box::new(Curve::Circle {
                frame: frame(),
                radius: 1.0,
            }),
            origin: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            matrix: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [5.0, 6.0, 7.0, 1.0],
            ],
            forward: false,
        },
        Surface::Blend {
            definition: Box::new(BlendDefinition::Procedural(Box::new(definition(Some(
                inner,
            ))))),
        },
        Surface::Blend {
            definition: Box::new(BlendDefinition::ExactRound(Box::new(exact(
                ExactClassRecord::Chord,
                ExactNetKindRecord::BallPatch,
            )))),
        },
        Surface::Blend {
            definition: Box::new(BlendDefinition::Offset(Box::new(OffsetDefinitionRecord {
                base: nurbs_surface(),
                distance: -0.24,
                bound: 8.387_423_378_927_433e-6,
                map: ParameterMapRecord {
                    a: [0.5, -0.25],
                    b: [2.0, -1.0],
                    swapped: true,
                },
            }))),
        },
        Surface::Blend {
            definition: Box::new(BlendDefinition::BlendOffset(Box::new(BlendOffsetRecord {
                blend: ProceduralBlendRecord {
                    definition: BlendDefinitionRecord {
                        supports: [plane_support(), support(SupportKindRecord::Free, false)],
                        ..definition(None)
                    },
                    net: net.clone(),
                },
                distance: 0.5,
                net_bound: 1e-6,
            }))),
        },
        Surface::Sweep {
            definition: Box::new(sweep()),
        },
    ]
}

pub fn curves() -> Vec<Curve> {
    vec![
        Curve::Line {
            start: [0.0; 3],
            end: [1.0, 2.0, 3.0],
        },
        Curve::Circle {
            frame: frame(),
            radius: 2.0,
        },
        Curve::Ellipse {
            frame: frame(),
            radii: [2.0, 1.0],
        },
        Curve::Polyline {
            points: vec![[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
        },
        spline3(),
        Curve::RationalSpline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: vec![[0.0, 0.0, 0.0, 1.0], [2.0, 2.0, 2.0, 2.0]],
        },
        Curve::SurfaceIntersection {
            surfaces: Box::new([plane(), surfaces().remove(2)]),
            leader: Box::new(spline3()),
            tolerance: 1e-6,
        },
    ]
}

pub fn pcurves() -> [Curve2; 2] {
    [
        Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [1.0, 1.0]],
        },
        Curve2::RationalSpline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: vec![[0.0, 0.0, 1.0], [2.0, 2.0, 2.0]],
        },
    ]
}

/// A body whose lists hold every variant. The numbers and indices mean nothing: the mapping
/// reads, it does not build.
pub fn body() -> Brep {
    let [p0, p1] = pcurves();
    let loop_of = |pc: Curve2| Loop::Edges {
        edges: vec![OrientedEdge {
            edge: 0,
            forward: true,
            pcurve: pc,
        }],
    };
    Brep {
        tolerance: 1e-7,
        regions: vec![
            Region {
                shells: vec![],
                void: false,
            },
            Region {
                shells: vec![0, 1],
                void: true,
            },
        ],
        shells: vec![
            Shell::Faces {
                faces: vec![OrientedFace {
                    face: 0,
                    forward: false,
                }],
                wires: vec![1],
            },
            Shell::Wire { edges: vec![1] },
            Shell::Vertex { vertex: 2 },
        ],
        faces: surfaces()
            .into_iter()
            .enumerate()
            .map(|(i, surface)| Face {
                nurbs: (i % 2 == 0).then(|| Surface::Spline {
                    u_knots: vec![0.0, 0.0, 1.0, 1.0],
                    v_knots: vec![0.0, 0.0, 1.0, 1.0],
                    points: vec![vec![[0.0; 3]; 2]; 2],
                }),
                surface,
                domain: [[-1.0, 1.0], [-2.0, 2.0]],
                loops: vec![
                    loop_of(if i % 2 == 0 { p0.clone() } else { p1.clone() }),
                    Loop::Vertex { vertex: 3 },
                ],
            })
            .collect(),
        edges: curves()
            .into_iter()
            .enumerate()
            .map(|(i, curve)| Edge {
                nurbs: (i == 1).then(spline3),
                curve,
                interval: [0.0, 1.0],
                vertices: [0, 1],
                tolerance: 1e-7,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: i as u32,
                    upper: i % 2 == 1,
                }],
            })
            .collect(),
        vertices: vec![
            Vertex {
                point: [1.0, -2.5, 3e5],
                tolerance: 1e-7,
            },
            Vertex {
                point: [-0.0, 0.0, 1e12],
                tolerance: 0.0,
            },
        ],
    }
}

pub fn segments() -> Vec<Segment> {
    vec![
        Segment::Line {
            start: [0.0, 0.0],
            end: [1.0, 1.0],
        },
        Segment::Arc {
            center: [0.0, 0.0],
            radius: 2.0,
            start: 0.1,
            sweep: 1.5,
        },
        Segment::Cubic {
            points: [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        },
        Segment::Conic {
            points: [[0.0, 0.0], [1.0, 1.0], [2.0, 0.0]],
            middle_weight: 0.7,
        },
        Segment::Bezier {
            points: vec![[0.0, 0.0], [1.0, 2.0]],
        },
    ]
}

pub fn sources() -> Vec<FaceSource> {
    let seg = segments().remove(0);
    let base = FaceSource::ExtrusionSide {
        segment: seg.clone(),
        plane: Some(frame()),
        coalesced: true,
    };
    vec![
        base.clone(),
        FaceSource::ExtrusionSide {
            segment: seg,
            plane: None,
            coalesced: false,
        },
        FaceSource::CertifiedExtrusionSide {
            producer: u64::MAX,
            sketch: 7,
            curve: "c0 é".to_owned(),
            plane: None,
        },
        FaceSource::ExtrusionCap {
            high: true,
            region: SketchRegion {
                outer: segments(),
                holes: vec![segments(), vec![]],
            },
            plane: frame(),
        },
        FaceSource::CertifiedExtrusionCap {
            producer: 1,
            sketch: 2,
            high: false,
            outer: vec!["a".to_owned(), "b".to_owned()],
            holes: vec![vec!["h".to_owned()], vec![]],
            plane: frame(),
        },
        FaceSource::CylinderCap {
            producer: 4,
            high: true,
            plane: frame(),
        },
        FaceSource::BoxFace {
            producer: Some(5),
            axis: 2,
            high: false,
            plane: frame(),
        },
        FaceSource::BoxFace {
            producer: None,
            axis: 0,
            high: true,
            plane: frame(),
        },
        FaceSource::PlanarShell {
            producer: None,
            source: Box::new(FaceSource::PlanarShell {
                producer: Some(9),
                source: Box::new(base),
                inner: true,
                plane: frame(),
            }),
            inner: false,
            plane: frame(),
        },
        FaceSource::Imported {
            item: 3,
            face: 4,
            payload_sha256: Some("ab".repeat(32)),
            producer: Some(6),
        },
        FaceSource::Imported {
            item: 3,
            face: 4,
            payload_sha256: None,
            producer: None,
        },
    ]
}

pub fn face_origins() -> Vec<FaceOrigin> {
    vec![
        FaceOrigin::Face {
            operand: 0,
            face: 1,
        },
        FaceOrigin::Profile { segment: 2 },
        FaceOrigin::Cap { end: true },
        FaceOrigin::Edge {
            operand: 1,
            edge: 3,
        },
        FaceOrigin::Offset {
            operand: 1,
            face: 0,
        },
    ]
}

pub fn metadata(faces: usize, edges: usize) -> Metadata {
    Metadata {
        color: Some([0.0, 0.5, 1.0]),
        paint: Some(Paint {
            opacity: 0.75,
            faces: vec![FacePaint {
                face: 0,
                color: [0.1, 0.2, 0.3],
                opacity: 0.5,
            }],
        }),
        boundaries: Some(vec![vec![[0.0, 1.0, 2.0]; 3], vec![]]),
        face_sources: Some(
            sources()
                .into_iter()
                .map(Some)
                .chain(std::iter::repeat(None))
                .take(faces)
                .collect(),
        ),
        history: Some(History {
            operands: 2,
            faces: (0..faces)
                .map(|i| FaceHistory {
                    origins: face_origins(),
                    change: [
                        Change::Kept,
                        Change::Modified,
                        Change::Split,
                        Change::Merged,
                        Change::Generated,
                    ][i % 5],
                })
                .collect(),
            edges: (0..edges)
                .map(|_| EdgeHistory {
                    faces: vec![0, 1],
                    origins: vec![
                        EdgeOrigin::Edge {
                            operand: 0,
                            edge: 1,
                        },
                        EdgeOrigin::Meeting {
                            sides: [face_origins(), vec![]],
                        },
                    ],
                })
                .collect(),
        }),
        preserve_boundaries: true,
    }
}

pub fn saved() -> Saved {
    let solid = body();
    let (faces, edges) = (solid.faces.len(), solid.edges.len());
    Saved {
        solid,
        metadata: metadata(faces, edges),
        runtime: Runtime {
            size: 2.5,
            coarse_missing: Some((0.25, 3)),
        },
    }
}

/// The smallest body: one point, nothing in the metadata.
pub fn point() -> Saved {
    Saved {
        solid: Brep {
            tolerance: 1e-7,
            regions: vec![Region {
                shells: vec![0],
                void: false,
            }],
            shells: vec![Shell::Vertex { vertex: 0 }],
            faces: vec![],
            edges: vec![],
            vertices: vec![Vertex {
                point: [1.0, -2.5, 3e5],
                tolerance: 1e-7,
            }],
        },
        metadata: Metadata {
            color: None,
            paint: None,
            boundaries: None,
            face_sources: None,
            history: None,
            preserve_boundaries: false,
        },
        runtime: Runtime {
            size: 0.0,
            coarse_missing: None,
        },
    }
}

// ---- tree surgery -------------------------------------------------------------------------

pub fn get<'a>(v: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(v, |v, k| match k.parse::<usize>() {
        Ok(i) => &v.as_array().unwrap()[i],
        Err(_) => v.as_object().unwrap().get(k).unwrap(),
    })
}

/// `v` with the value at `path` replaced by `f` of it (`None` removes an object field).
pub fn edit(v: &Value, path: &[&str], f: &dyn Fn(&Value) -> Option<Value>) -> Value {
    let Some((k, rest)) = path.split_first() else {
        return f(v).unwrap();
    };
    match v {
        Value::Object(o) => {
            let mut entries = Vec::new();
            for (name, x) in o.iter() {
                if name == *k {
                    let y = if rest.is_empty() {
                        f(x)
                    } else {
                        Some(edit(x, rest, f))
                    };
                    if let Some(y) = y {
                        entries.push((name.to_owned(), y));
                    }
                } else {
                    entries.push((name.to_owned(), x.clone()));
                }
            }
            if rest.is_empty()
                && !entries.iter().any(|(n, _)| n == k)
                && let Some(y) = f(&Value::Null)
            {
                entries.push(((*k).to_owned(), y));
                entries.sort_by(|a, b| a.0.cmp(&b.0));
            }
            Value::Object(solidcraft_solidcore_compat::Object::new(entries).unwrap())
        }
        Value::Array(a) => {
            let i: usize = k.parse().unwrap();
            let mut a = a.clone();
            a[i] = if rest.is_empty() {
                f(&a[i]).unwrap()
            } else {
                edit(&a[i], rest, f)
            };
            Value::Array(a)
        }
        _ => panic!("path {path:?} runs through a leaf"),
    }
}

#[allow(clippy::needless_pass_by_value)]
pub fn set(v: &Value, path: &[&str], to: Value) -> Value {
    edit(v, path, &|_| Some(to.clone()))
}

pub fn remove(v: &Value, path: &[&str]) -> Value {
    edit(v, path, &|_| None)
}
