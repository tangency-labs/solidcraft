// Written for solidcorex. Apache-2.0.
//! A writer of the body record as a value tree, for the tests only: the library maps trees to
//! records and writes none (research 86, `IS1a` and `IS1b` as built). It spells the record as
//! solidcore's writer does: `Option` fields as null except the ones the pin skips when empty
//! (`nurbs`, `revolution`, `chamfer` and `leader` of blends, `tube_start` of 0, a chamfer's
//! offsets kind), which are left out.

#![allow(dead_code, clippy::ref_option, clippy::unwrap_used)]

use solidcraft_solidcore_compat::record::blend::*;
use solidcraft_solidcore_compat::record::sweep::{SweepDefinition, SweepMotion};
use solidcraft_solidcore_compat::record::{
    Change, Contact, Curve, Curve2, Edge, EdgeHistory, EdgeOrigin, EdgeUseRef, Face, FaceHistory,
    FaceOrigin, FacePaint, FaceSource, Frame, History, Loop, Metadata, OrientedEdge, OrientedFace,
    Paint, Region, RegionContact, Runtime, Saved, Segment, Shell, Surface, Vertex,
};
use solidcraft_solidcore_compat::{Object, Value};

pub fn obj(mut entries: Vec<(&str, Value)>) -> Value {
    entries.sort_by(|a, b| a.0.cmp(b.0));
    Value::Object(
        Object::new(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect(),
        )
        .unwrap(),
    )
}

pub fn f(x: f64) -> Value {
    Value::Float(x)
}
pub fn f32v(x: f32) -> Value {
    Value::Float(f64::from(x))
}
pub fn u(n: u64) -> Value {
    Value::Unsigned(n)
}
pub fn t(s: &str) -> Value {
    Value::Text(s.to_owned())
}
pub fn b(x: bool) -> Value {
    Value::Bool(x)
}
pub fn arr<T>(xs: &[T], w: impl Fn(&T) -> Value) -> Value {
    Value::Array(xs.iter().map(w).collect())
}
pub fn fs(xs: &[f64]) -> Value {
    arr(xs, |&x| f(x))
}
pub fn fs2<const N: usize, const M: usize>(xs: &[[f64; N]; M]) -> Value {
    arr(xs, |p| fs(p))
}
pub fn pts<const N: usize>(xs: &[[f64; N]]) -> Value {
    arr(xs, |p| fs(p))
}
pub fn us(xs: &[u32]) -> Value {
    arr(xs, |&x| u(u64::from(x)))
}
pub fn opt<T>(x: &Option<T>, w: impl Fn(&T) -> Value) -> Value {
    x.as_ref().map_or(Value::Null, w)
}
fn kind(name: &str, mut rest: Vec<(&str, Value)>) -> Value {
    rest.push(("kind", t(name)));
    obj(rest)
}
fn ext(name: &str, payload: Value) -> Value {
    obj(vec![(name, payload)])
}
fn skip(name: &'static str, x: Option<Value>, out: &mut Vec<(&'static str, Value)>) {
    if let Some(x) = x {
        out.push((name, x));
    }
}

pub fn frame(x: &Frame) -> Value {
    obj(vec![
        ("origin", fs(&x.origin)),
        ("x_axis", fs(&x.x_axis)),
        ("y_axis", fs(&x.y_axis)),
    ])
}

pub fn curve(c: &Curve) -> Value {
    match c {
        Curve::Line { start, end } => kind("line", vec![("start", fs(start)), ("end", fs(end))]),
        Curve::Circle { frame: fr, radius } => {
            kind("circle", vec![("frame", frame(fr)), ("radius", f(*radius))])
        }
        Curve::Ellipse { frame: fr, radii } => {
            kind("ellipse", vec![("frame", frame(fr)), ("radii", fs(radii))])
        }
        Curve::Polyline { points } => kind("polyline", vec![("points", pts(points))]),
        Curve::Spline { knots, points } => kind(
            "spline",
            vec![("knots", fs(knots)), ("points", pts(points))],
        ),
        Curve::RationalSpline { knots, homogeneous } => kind(
            "rational_spline",
            vec![("knots", fs(knots)), ("homogeneous", pts(homogeneous))],
        ),
        Curve::SurfaceIntersection {
            surfaces,
            leader,
            tolerance,
        } => kind(
            "surface_intersection",
            vec![
                ("surfaces", arr(&surfaces[..], surface)),
                ("leader", curve(leader)),
                ("tolerance", f(*tolerance)),
            ],
        ),
    }
}

pub fn surface(s: &Surface) -> Value {
    match s {
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => kind(
            "plane",
            vec![
                ("origin", fs(origin)),
                ("u_axis", fs(u_axis)),
                ("v_axis", fs(v_axis)),
            ],
        ),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => kind(
            "plane_through",
            vec![
                ("origin", fs(origin)),
                ("u_point", fs(u_point)),
                ("v_point", fs(v_point)),
            ],
        ),
        Surface::Cylinder { frame: fr, radius } => kind(
            "cylinder",
            vec![("frame", frame(fr)), ("radius", f(*radius))],
        ),
        Surface::Cone {
            frame: fr,
            radius_at_origin,
            half_angle,
        } => kind(
            "cone",
            vec![
                ("frame", frame(fr)),
                ("radius_at_origin", f(*radius_at_origin)),
                ("half_angle", f(*half_angle)),
            ],
        ),
        Surface::Sphere { frame: fr, radius } => {
            kind("sphere", vec![("frame", frame(fr)), ("radius", f(*radius))])
        }
        Surface::Torus {
            frame: fr,
            major_radius,
            minor_radius,
            tube_start,
        } => {
            let mut v = vec![
                ("frame", frame(fr)),
                ("major_radius", f(*major_radius)),
                ("minor_radius", f(*minor_radius)),
            ];
            if *tube_start != 0.0 {
                v.push(("tube_start", f(*tube_start)));
            }
            kind("torus", v)
        }
        Surface::BallPatch { center, radius } => kind(
            "ball_patch",
            vec![("center", fs(center)), ("radius", f(*radius))],
        ),
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => kind(
            "spline",
            vec![
                ("u_knots", fs(u_knots)),
                ("v_knots", fs(v_knots)),
                ("points", arr(points, |r| pts(r))),
            ],
        ),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => kind(
            "rational_spline",
            vec![
                ("u_knots", fs(u_knots)),
                ("v_knots", fs(v_knots)),
                ("homogeneous", arr(homogeneous, |r| pts(r))),
            ],
        ),
        Surface::PlacedRevolution {
            profile,
            origin,
            axis,
            matrix,
            forward,
        } => kind(
            "placed_revolution",
            vec![
                ("profile", curve(profile)),
                ("origin", fs(origin)),
                ("axis", fs(axis)),
                ("matrix", fs2(matrix)),
                ("forward", b(*forward)),
            ],
        ),
        Surface::Blend { definition } => {
            kind("blend", vec![("definition", blend_definition(definition))])
        }
        Surface::Sweep { definition } => kind("sweep", vec![("definition", sweep(definition))]),
    }
}

pub fn sweep(d: &SweepDefinition) -> Value {
    let SweepMotion::Screw {
        origin,
        axis,
        pitch,
        law,
    } = &d.motion;
    let mut motion = vec![
        ("origin", fs(origin)),
        ("axis", fs(axis)),
        ("pitch", f(*pitch)),
    ];
    skip(
        "law",
        law.as_ref().map(|l| {
            obj(vec![
                ("direction", fs(&l.direction)),
                ("angles", fs(&l.angles)),
                ("offsets", fs(&l.offsets)),
            ])
        }),
        &mut motion,
    );
    obj(vec![
        ("profile", curve(&d.profile)),
        ("motion", kind("screw", motion)),
        ("stations", fs(&d.stations)),
        ("half_angles", fs(&d.half_angles)),
        (
            "map",
            obj(vec![
                ("a", fs(&d.map.a)),
                ("b", fs(&d.map.b)),
                ("swapped", b(d.map.swapped)),
            ]),
        ),
        ("bound", f(d.bound)),
    ])
}

pub fn curve2(c: &Curve2) -> Value {
    match c {
        Curve2::Spline { knots, points } => kind(
            "spline",
            vec![("knots", fs(knots)), ("points", pts(points))],
        ),
        Curve2::RationalSpline { knots, homogeneous } => kind(
            "rational_spline",
            vec![("knots", fs(knots)), ("homogeneous", pts(homogeneous))],
        ),
    }
}

// ---- topology -----------------------------------------------------------------------------

pub fn shell(s: &Shell) -> Value {
    match s {
        Shell::Faces { faces, wires } => kind(
            "faces",
            vec![
                (
                    "faces",
                    arr(faces, |x: &OrientedFace| {
                        obj(vec![
                            ("face", u(u64::from(x.face))),
                            ("forward", b(x.forward)),
                        ])
                    }),
                ),
                ("wires", us(wires)),
            ],
        ),
        Shell::Wire { edges } => kind("wire", vec![("edges", us(edges))]),
        Shell::Vertex { vertex } => kind("vertex", vec![("vertex", u(u64::from(*vertex)))]),
    }
}

pub fn face(x: &Face) -> Value {
    let mut v = vec![
        ("surface", surface(&x.surface)),
        ("domain", fs2(&x.domain)),
        (
            "loops",
            arr(&x.loops, |l| match l {
                Loop::Edges { edges } => kind(
                    "edges",
                    vec![(
                        "edges",
                        arr(edges, |e: &OrientedEdge| {
                            obj(vec![
                                ("edge", u(u64::from(e.edge))),
                                ("forward", b(e.forward)),
                                ("pcurve", curve2(&e.pcurve)),
                            ])
                        }),
                    )],
                ),
                Loop::Vertex { vertex } => kind("vertex", vec![("vertex", u(u64::from(*vertex)))]),
            }),
        ),
    ];
    skip("nurbs", x.nurbs.as_ref().map(surface), &mut v);
    obj(v)
}

pub fn edge(x: &Edge) -> Value {
    let mut v = vec![
        ("curve", curve(&x.curve)),
        ("interval", fs(&x.interval)),
        ("vertices", us(&x.vertices)),
        ("tolerance", f(x.tolerance)),
        (
            "uses",
            arr(&x.uses, |r: &EdgeUseRef| {
                obj(vec![
                    ("face", u(u64::from(r.face))),
                    ("loop", u(u64::from(r.r#loop))),
                    ("position", u(u64::from(r.position))),
                    ("upper", b(r.upper)),
                ])
            }),
        ),
    ];
    skip("nurbs", x.nurbs.as_ref().map(curve), &mut v);
    obj(v)
}

/// Whether a face of `x` is an offset: schema 5's, which a schema-4 body never holds.
pub fn has_offset(x: &solidcraft_solidcore_compat::record::Brep) -> bool {
    x.faces.iter().any(|f| {
        matches!(&f.surface, Surface::Blend { definition }
            if matches!(definition.as_ref(), BlendDefinition::Offset(_) | BlendDefinition::BlendOffset(_)))
    })
}

/// A body at the oldest schema that holds it (the pin writes its newest; both read alike).
pub fn brep(x: &solidcraft_solidcore_compat::record::Brep) -> Value {
    obj(vec![
        ("version", u(if has_offset(x) { 5 } else { 4 })),
        ("tolerance", f(x.tolerance)),
        (
            "regions",
            arr(&x.regions, |r: &Region| {
                obj(vec![("shells", us(&r.shells)), ("void", b(r.void))])
            }),
        ),
        ("shells", arr(&x.shells, shell)),
        ("faces", arr(&x.faces, face)),
        ("edges", arr(&x.edges, edge)),
        (
            "vertices",
            arr(&x.vertices, |v: &Vertex| {
                obj(vec![("point", fs(&v.point)), ("tolerance", f(v.tolerance))])
            }),
        ),
    ])
}

// ---- blend --------------------------------------------------------------------------------

fn nurbs_curve(c: &NurbsCurveRecord) -> Value {
    obj(vec![
        ("dim", u(u64::from(c.dim))),
        ("points_3d", b(c.points_3d)),
        ("degree", u(u64::from(c.degree))),
        ("knots", fs(&c.knots)),
        ("points", pts(&c.points)),
        ("weights", opt(&c.weights, |w| fs(w))),
    ])
}

fn nurbs_surface(s: &NurbsSurfaceRecord) -> Value {
    obj(vec![
        ("u_degree", u(u64::from(s.u_degree))),
        ("v_degree", u(u64::from(s.v_degree))),
        ("u_count", u(u64::from(s.u_count))),
        ("v_count", u(u64::from(s.v_count))),
        ("u_knots", fs(&s.u_knots)),
        ("v_knots", fs(&s.v_knots)),
        ("points", pts(&s.points)),
        ("weights", opt(&s.weights, |w| fs(w))),
    ])
}

fn support(s: &SupportRecord) -> Value {
    match s {
        SupportRecord::Nurbs {
            kind: k,
            form,
            revolution,
            plane,
        } => {
            let mut v = vec![
                (
                    "kind",
                    t(match k {
                        SupportKindRecord::Free => "Free",
                        SupportKindRecord::Plane => "Plane",
                        SupportKindRecord::Cylinder => "Cylinder",
                        SupportKindRecord::Cone => "Cone",
                        SupportKindRecord::Sphere => "Sphere",
                        SupportKindRecord::Torus => "Torus",
                    }),
                ),
                ("form", nurbs_surface(form)),
            ];
            skip(
                "revolution",
                revolution.as_ref().map(|r| {
                    obj(vec![
                        ("origin", fs(&r.origin)),
                        ("x_axis", fs(&r.x_axis)),
                        ("y_axis", fs(&r.y_axis)),
                        ("radius", f(r.radius)),
                        ("semi_angle_deg", f(r.semi_angle_deg)),
                    ])
                }),
                &mut v,
            );
            skip(
                "plane",
                plane.as_ref().map(|p| {
                    obj(vec![
                        ("origin", fs(&p.origin)),
                        ("x_axis", fs(&p.x_axis)),
                        ("y_axis", fs(&p.y_axis)),
                        ("uv_scale", fs(&p.uv_scale)),
                    ])
                }),
                &mut v,
            );
            ext("Nurbs", obj(v))
        }
        SupportRecord::Blend(p) => ext("Blend", procedural(p)),
    }
}

fn chamfer(c: &ChamferRecord) -> Value {
    let size = match c.size {
        ChamferSizeRecord::Distances(d) => ext("Distances", fs(&d)),
        ChamferSizeRecord::DistanceAngle { distance, angle } => ext(
            "DistanceAngle",
            obj(vec![("distance", f(distance)), ("angle", f(angle))]),
        ),
        ChamferSizeRecord::Chord(l) => ext("Chord", f(l)),
    };
    let mut v = vec![("size", size), ("wedge", f(c.wedge))];
    if c.kind == ChamferKindRecord::Setbacks {
        v.push(("kind", t("Setbacks")));
    }
    obj(v)
}

fn procedural(p: &ProceduralBlendRecord) -> Value {
    obj(vec![
        ("definition", definition(&p.definition)),
        ("net", nurbs_surface(&p.net)),
    ])
}

fn definition(d: &BlendDefinitionRecord) -> Value {
    let radius = match &d.radius {
        RadiusRecord::Constant { offsets } => ext("Constant", obj(vec![("offsets", fs(offsets))])),
        RadiusRecord::Law(c) => ext("Law", nurbs_curve(c)),
        RadiusRecord::Edge => t("Edge"),
        RadiusRecord::EqualSetback => t("EqualSetback"),
    };
    let mut v = vec![
        ("supports", arr(&d.supports[..], support)),
        ("sides", fs(&d.sides)),
        ("radius", radius),
        ("order", u(u64::from(d.order))),
        ("thumbweight", f(d.thumbweight)),
        ("leader", nurbs_curve(&d.leader)),
        ("seeds", arr(&d.seeds[..], nurbs_curve)),
        ("bound", f(d.bound)),
        (
            "map",
            obj(vec![
                ("a", fs(&d.map.a)),
                ("b", fs(&d.map.b)),
                ("swapped", b(d.map.swapped)),
            ]),
        ),
    ];
    skip("chamfer", d.chamfer.as_ref().map(chamfer), &mut v);
    obj(v)
}

fn exact(r: &ExactRoundDefinition) -> Value {
    let class = match r.class {
        ExactClassRecord::Line => "Line",
        ExactClassRecord::Circle => "Circle",
        ExactClassRecord::Point => "Point",
        ExactClassRecord::Chord => "Chord",
        ExactClassRecord::Conic => "Conic",
        ExactClassRecord::ConicPair => "ConicPair",
        ExactClassRecord::NodalQuartic => "NodalQuartic",
    };
    let net = match r.net_kind {
        ExactNetKindRecord::Plane => "Plane",
        ExactNetKindRecord::Cylinder => "Cylinder",
        ExactNetKindRecord::Cone => "Cone",
        ExactNetKindRecord::Sphere => "Sphere",
        ExactNetKindRecord::Torus => "Torus",
        ExactNetKindRecord::Revolution => "Revolution",
        ExactNetKindRecord::BallPatch => "BallPatch",
        ExactNetKindRecord::BSpline => "BSpline",
    };
    let i = &r.inputs;
    let mut v = vec![
        ("class", t(class)),
        ("supports", arr(&r.supports[..], support)),
        ("radius", f(r.radius)),
        ("order", u(u64::from(r.order))),
        ("leader", opt(&r.leader, nurbs_curve)),
        (
            "inputs",
            obj(vec![
                ("uv", fs2(&i.uv)),
                ("offsets", fs(&i.offsets)),
                ("centre", fs(&i.centre)),
                ("tol", f(i.tol)),
                ("ball_on_collapsed", b(i.ball_on_collapsed)),
                ("radii_can_change", b(i.radii_can_change)),
            ]),
        ),
        (
            "leader_map",
            obj(vec![
                ("a", f(r.leader_map.a)),
                ("b", f(r.leader_map.b)),
                ("along_v", b(r.leader_map.along_v)),
            ]),
        ),
        ("net_kind", t(net)),
    ];
    skip("chamfer", r.chamfer.as_ref().map(chamfer), &mut v);
    obj(v)
}

pub fn blend_definition(d: &BlendDefinition) -> Value {
    match d {
        BlendDefinition::Procedural(p) => ext("procedural", definition(p)),
        BlendDefinition::ExactRound(r) => ext("exact_round", exact(r)),
        BlendDefinition::Offset(o) => ext(
            "offset",
            obj(vec![
                ("base", nurbs_surface(&o.base)),
                ("distance", f(o.distance)),
                ("bound", f(o.bound)),
                (
                    "map",
                    obj(vec![
                        ("a", fs(&o.map.a)),
                        ("b", fs(&o.map.b)),
                        ("swapped", b(o.map.swapped)),
                    ]),
                ),
            ]),
        ),
        BlendDefinition::BlendOffset(o) => ext(
            "blend_offset",
            obj(vec![
                ("blend", procedural(&o.blend)),
                ("distance", f(o.distance)),
                ("net_bound", f(o.net_bound)),
            ]),
        ),
    }
}

// ---- metadata, runtime --------------------------------------------------------------------

pub fn segment(s: &Segment) -> Value {
    match s {
        Segment::Line { start, end } => kind("line", vec![("start", fs(start)), ("end", fs(end))]),
        Segment::Arc {
            center,
            radius,
            start,
            sweep,
        } => kind(
            "arc",
            vec![
                ("center", fs(center)),
                ("radius", f(*radius)),
                ("start", f(*start)),
                ("sweep", f(*sweep)),
            ],
        ),
        Segment::Cubic { points } => kind("cubic", vec![("points", fs2(points))]),
        Segment::Conic {
            points,
            middle_weight,
        } => kind(
            "conic",
            vec![
                ("points", fs2(points)),
                ("middle_weight", f(*middle_weight)),
            ],
        ),
        Segment::Bezier { points } => kind("bezier", vec![("points", pts(points))]),
    }
}

fn strings(xs: &[String]) -> Value {
    arr(xs, |s| t(s))
}

pub fn face_source(s: &FaceSource) -> Value {
    let plane = |p: &Option<Frame>| opt(p, frame);
    let ou = |x: &Option<u64>| opt(x, |&n| u(n));
    match s {
        FaceSource::ExtrusionSide {
            segment: sg,
            plane: p,
            coalesced,
        } => kind(
            "extrusion_side",
            vec![
                ("segment", segment(sg)),
                ("plane", plane(p)),
                ("coalesced", b(*coalesced)),
            ],
        ),
        FaceSource::CertifiedExtrusionSide {
            producer,
            sketch,
            curve: c,
            plane: p,
        } => kind(
            "certified_extrusion_side",
            vec![
                ("producer", u(*producer)),
                ("sketch", u(*sketch)),
                ("curve", t(c)),
                ("plane", plane(p)),
            ],
        ),
        FaceSource::ExtrusionCap {
            high,
            region,
            plane: p,
        } => kind(
            "extrusion_cap",
            vec![
                ("high", b(*high)),
                (
                    "region",
                    obj(vec![
                        ("outer", arr(&region.outer, segment)),
                        ("holes", arr(&region.holes, |h| arr(h, segment))),
                    ]),
                ),
                ("plane", frame(p)),
            ],
        ),
        FaceSource::CertifiedExtrusionCap {
            producer,
            sketch,
            high,
            outer,
            holes,
            plane: p,
        } => kind(
            "certified_extrusion_cap",
            vec![
                ("producer", u(*producer)),
                ("sketch", u(*sketch)),
                ("high", b(*high)),
                ("outer", strings(outer)),
                ("holes", arr(holes, |h| strings(h))),
                ("plane", frame(p)),
            ],
        ),
        FaceSource::CylinderCap {
            producer,
            high,
            plane: p,
        } => kind(
            "cylinder_cap",
            vec![
                ("producer", u(*producer)),
                ("high", b(*high)),
                ("plane", frame(p)),
            ],
        ),
        FaceSource::BoxFace {
            producer,
            axis,
            high,
            plane: p,
        } => kind(
            "box_face",
            vec![
                ("producer", ou(producer)),
                ("axis", u(u64::from(*axis))),
                ("high", b(*high)),
                ("plane", frame(p)),
            ],
        ),
        FaceSource::PlanarShell {
            producer,
            source,
            inner,
            plane: p,
        } => kind(
            "planar_shell",
            vec![
                ("producer", ou(producer)),
                ("source", face_source(source)),
                ("inner", b(*inner)),
                ("plane", frame(p)),
            ],
        ),
        FaceSource::Imported {
            item,
            face: fc,
            payload_sha256,
            producer,
        } => kind(
            "imported",
            vec![
                ("item", u(*item)),
                ("face", u(*fc)),
                ("payload_sha256", opt(payload_sha256, |s| t(s))),
                ("producer", ou(producer)),
            ],
        ),
    }
}

pub fn face_origin(o: &FaceOrigin) -> Value {
    match o {
        FaceOrigin::Face { operand, face } => kind(
            "face",
            vec![
                ("operand", u(u64::from(*operand))),
                ("face", u(u64::from(*face))),
            ],
        ),
        FaceOrigin::Profile { segment } => {
            kind("profile", vec![("segment", u(u64::from(*segment)))])
        }
        FaceOrigin::Cap { end } => kind("cap", vec![("end", b(*end))]),
        FaceOrigin::Edge { operand, edge } => kind(
            "edge",
            vec![
                ("operand", u(u64::from(*operand))),
                ("edge", u(u64::from(*edge))),
            ],
        ),
        FaceOrigin::Offset { operand, face } => kind(
            "offset",
            vec![
                ("operand", u(u64::from(*operand))),
                ("face", u(u64::from(*face))),
            ],
        ),
    }
}

pub fn history(h: &History) -> Value {
    obj(vec![
        ("operands", u(u64::from(h.operands))),
        (
            "faces",
            arr(&h.faces, |x: &FaceHistory| {
                obj(vec![
                    ("origins", arr(&x.origins, face_origin)),
                    (
                        "change",
                        t(match x.change {
                            Change::Kept => "kept",
                            Change::Modified => "modified",
                            Change::Split => "split",
                            Change::Merged => "merged",
                            Change::Generated => "generated",
                        }),
                    ),
                ])
            }),
        ),
        (
            "edges",
            arr(&h.edges, |x: &EdgeHistory| {
                obj(vec![
                    ("faces", us(&x.faces)),
                    (
                        "origins",
                        arr(&x.origins, |o| match o {
                            EdgeOrigin::Edge { operand, edge } => kind(
                                "edge",
                                vec![
                                    ("operand", u(u64::from(*operand))),
                                    ("edge", u(u64::from(*edge))),
                                ],
                            ),
                            EdgeOrigin::Meeting { sides } => kind(
                                "meeting",
                                vec![("sides", arr(&sides[..], |s| arr(s, face_origin)))],
                            ),
                        }),
                    ),
                ])
            }),
        ),
    ])
}

pub fn metadata(m: &Metadata) -> Value {
    obj(vec![
        ("version", u(1)),
        ("color", opt(&m.color, |c| arr(c, |&x| f32v(x)))),
        (
            "paint",
            opt(&m.paint, |p: &Paint| {
                obj(vec![
                    ("opacity", f32v(p.opacity)),
                    (
                        "faces",
                        arr(&p.faces, |x: &FacePaint| {
                            obj(vec![
                                ("face", u(u64::from(x.face))),
                                ("color", arr(&x.color, |&c| f32v(c))),
                                ("opacity", f32v(x.opacity)),
                            ])
                        }),
                    ),
                ])
            }),
        ),
        ("boundaries", opt(&m.boundaries, |bs| arr(bs, |p| pts(p)))),
        (
            "face_sources",
            opt(&m.face_sources, |s| arr(s, |x| opt(x, face_source))),
        ),
        ("history", opt(&m.history, history)),
        ("preserve_boundaries", b(m.preserve_boundaries)),
    ])
}

pub fn runtime(r: &Runtime) -> Value {
    obj(vec![
        ("size", f(r.size)),
        (
            "coarse_missing",
            opt(&r.coarse_missing, |&(a, n)| Value::Array(vec![f(a), u(n)])),
        ),
    ])
}

pub fn saved(s: &Saved) -> Value {
    obj(vec![
        ("solid", brep(&s.solid)),
        ("metadata", metadata(&s.metadata)),
        ("runtime", runtime(&s.runtime)),
    ])
}

pub fn region_contact(c: &RegionContact) -> Value {
    obj(vec![
        ("regions", arr(&c.regions[..], |&r| u(r as u64))),
        (
            "contact",
            t(match c.contact {
                Contact::Vertex => "vertex",
                Contact::Edge => "edge",
                Contact::Face => "face",
            }),
        ),
    ])
}
