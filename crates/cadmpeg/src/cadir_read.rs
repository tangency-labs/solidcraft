//! CADIR, cadmpeg's neutral model, read into scx bodies: the model is restated field by field as
//! scx's own neutral model ([`scx_cadir_model::Model`]), which the kernel's reader
//! ([`solidcraft_kernel::cadir::read`], scx's) checks and builds region by region, finishing each as scx's STEP reader finishes a solid. Each region
//! read is kept as scx's text record, with the CADIR face each of its faces came from.
//!
//! The restatement makes no judgement: ids, senses and numbers go across as the file has them, and
//! every check is the reader's. What it maps:
//! - A carrier keeps its kind; a placed one (`Transformed`) is its basis, written as a curve or
//!   surface of its own (`<id>#basis<n>`), placed. A procedural carrier is read by the solved form
//!   its producer cached, or, with none, a linear sweep, extrusion or revolution by its definition;
//!   any other kind is named to the reader, which refuses it by name.
//! - A side the CADIR carrier gives otherwise than scx's (a sphere of negative radius, a NURBS
//!   surface whose normal CADIR turns, an extrusion whose directrix runs reversed, a revolution
//!   not transposed) turns the sense of the faces on it.
//! - A polyline's chordal deflection, and the fit a procedural cache is stated to be within, are
//!   tolerances of the edges and faces on them.
//! - CADIR is in millimetres; its linear tolerance is the model's.
//! - CADIR 11 states a face's shell and a region's body, not a shell's faces or a body's regions:
//!   scx's lists of them are the model's, in its order.
//! - What the file does not state whole (CADIR 11 §5.6, unstated children) is not read as if it
//!   were. A region it marks, or whose body or a shell it marks, is refused whole, as its stated
//!   shells could close a solid it is not. A face whose boundary it does not state whole, and an
//!   edge it gives no vertex (a closed edge on a closed carrier), name besides what is stated a
//!   loop or vertex no entity has, which the reader refuses by its id, saying what is missing:
//!   the faces on them are refused alone and their region comes in without them.
//!
//! Wire bodies have no faces and are not read.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::topology as ir;
use scx_cadir_model as x;

/// Deepest chain of placed carriers followed.
const MAX_PLACEMENTS: usize = 16;

/// One body region read.
pub(crate) struct Region {
    /// The body's id in the model.
    pub body: String,
    /// The region as scx's text record, in the body's own coordinates.
    pub scx: String,
    /// Each of its faces' index in the model's faces, in the body's face order (scx's face id
    /// order).
    pub face_origin: Vec<u64>,
    /// No closed shell: a surface body.
    pub sheet: bool,
    /// Where the body's placement puts it (column-major 4 × 4, millimetres), when it moves it.
    pub placement: Option<[[f64; 4]; 4]>,
    /// Why some of its faces were refused, where it came in without them; `None` where it read
    /// whole. A reader with another form of the body (a file's own mesh of it) may take that.
    pub opened: Option<String>,
}

/// A body region that could not be read, and why.
pub(crate) struct Failure {
    /// The body's id in the model.
    pub body: String,
    /// Why the region was not read.
    pub message: String,
}

/// Every body region of a model: those read and those refused.
#[derive(Default)]
pub(crate) struct Bodies {
    pub read: Vec<Region>,
    pub failures: Vec<Failure>,
}

/// Every region of every solid, sheet or general body of `ir`, read by scx.
pub(crate) fn read_bodies(ir: &CadIr) -> Bodies {
    let (model, unstated) = model_of(ir);
    let mut out = Bodies { read: Vec::new(), failures: unstated };
    let read = match solidcraft_kernel::cadir::read(&model) {
        Ok(read) => read,
        Err(e) => {
            out.failures.extend(model.bodies.iter().map(|b| Failure { body: b.id.clone(), message: e.clone() }));
            return out;
        }
    };
    for body in read {
        let (placement, regions) = match body.outcome {
            Ok(read) => read,
            Err(message) => {
                out.failures.push(Failure { body: body.id, message });
                continue;
            }
        };
        let placement = placement.and_then(column_major);
        for region in regions {
            match region {
                Ok(region) => {
                    let opened = (!region.refused.is_empty()).then(|| region.refused.join("; "));
                    out.read.push(Region {
                        body: body.id.clone(),
                        scx: region.record,
                        face_origin: region.face_origin,
                        sheet: region.sheet,
                        placement,
                        opened,
                    });
                }
                Err(message) => out.failures.push(Failure { body: body.id.clone(), message }),
            }
        }
    }
    out
}

/// `[R | t]`'s rows as a column-major 4 × 4 matrix, or `None` at the identity.
fn column_major(r: [[f64; 4]; 3]) -> Option<[[f64; 4]; 4]> {
    let m = [[r[0][0], r[1][0], r[2][0], 0.0], [r[0][1], r[1][1], r[2][1], 0.0], [r[0][2], r[1][2], r[2][2], 0.0], [r[0][3], r[1][3], r[2][3], 1.0]];
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    (m != identity).then_some(m)
}

fn sense(s: ir::Sense) -> x::Sense {
    match s {
        ir::Sense::Forward => x::Sense::Forward,
        ir::Sense::Reversed => x::Sense::Reversed,
    }
}

fn turned(s: x::Sense) -> x::Sense {
    match s {
        x::Sense::Forward => x::Sense::Reversed,
        x::Sense::Reversed => x::Sense::Forward,
    }
}

fn point(p: cadmpeg_ir::math::Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn unit(u: &cadmpeg_ir::units::UnitVector3) -> [f64; 3] {
    let r = u.as_raw();
    [r.x, r.y, r.z]
}

fn frame(origin: [f64; 3], f: &cadmpeg_ir::units::OrthonormalFrame3) -> x::Frame {
    x::Frame { origin, axis: unit(f.axis()), x: unit(f.reference()) }
}

fn placement(t: &cadmpeg_ir::transform::Transform) -> x::Placement {
    let r = t.rows();
    x::Placement { rows: [r[0], r[1], r[2]] }
}

/// The larger of a stated tolerance and another, `None` where neither is above zero.
fn tolerance(stated: Option<f64>, more: f64) -> Option<f64> {
    match stated {
        Some(t) => Some(t.max(more)),
        None => (more > 0.0).then_some(more),
    }
}

/// What a loop or vertex reference holds where the file states none: an id no entity has, saying
/// what is missing, which scx's reader refuses the faces through it by.
fn unstated_id(owner: &str, what: &str) -> String {
    format!("{owner}: {what}")
}

/// The regions of `m` that the file does not state whole (CADIR 11 §5.6): a region it marks, or
/// whose body or one of whose shells it marks. Each is refused whole, with why; a marked body
/// with no region stated is refused itself. Wire bodies' regions are not read, so not refused.
fn unstated_regions(m: &Topology) -> (HashSet<&str>, Vec<Failure>) {
    let marked_shells: HashSet<&str> = m.shells.iter().filter(|s| s.unstated.is_some()).map(|s| s.id.as_str()).collect();
    let wire: HashSet<&str> = m.bodies.iter().filter(|b| b.kind == ir::BodyKind::Wire).map(|b| b.id.as_str()).collect();
    let marked_bodies: HashSet<&str> =
        m.bodies.iter().filter(|b| b.unstated.is_some() && b.kind != ir::BodyKind::Wire).map(|b| b.id.as_str()).collect();
    let mut left_out = HashSet::new();
    let mut failures = Vec::new();
    let mut with_region = HashSet::new();
    for r in &m.regions {
        let body = r.body.as_str();
        if wire.contains(body) {
            continue;
        }
        with_region.insert(body);
        let message = if marked_bodies.contains(body) {
            format!("region {}: not every region of its body is stated in the file", r.id)
        } else if r.unstated.is_some() || r.stated_shells().any(|s| marked_shells.contains(s.as_str())) {
            format!("region {}: not every shell or face of it is stated in the file", r.id)
        } else {
            continue;
        };
        left_out.insert(r.id.as_str());
        failures.push(Failure { body: body.to_string(), message });
    }
    for b in m.bodies.iter().map(|b| b.id.as_str()).filter(|b| marked_bodies.contains(b) && !with_region.contains(b)) {
        failures.push(Failure { body: b.to_string(), message: "no region of it is stated in the file".into() });
    }
    (left_out, failures)
}

/// `ir`'s model as scx's neutral model, in the same order kind by kind (so a face's index in one
/// is its index in the other), and the regions left out of its bodies as the file does not state
/// them whole ([`unstated_regions`]), each refused.
pub(crate) fn model_of(cad: &CadIr) -> (x::Model, Vec<Failure>) {
    let m = &cad.geometry;
    let (left_out, unstated) = unstated_regions(m);
    // CADIR states a region's body and a face's shell; each body's regions and each shell's faces
    // are the model's, in its order.
    let mut body_regions: HashMap<&str, Vec<String>> = HashMap::new();
    for r in m.regions.iter().filter(|r| !left_out.contains(r.id.as_str())) {
        body_regions.entry(r.body.as_str()).or_default().push(r.id.as_str().to_string());
    }
    let mut shell_faces: HashMap<&str, Vec<String>> = HashMap::new();
    for f in &m.faces {
        shell_faces.entry(f.shell.as_str()).or_default().push(f.id.as_str().to_string());
    }
    let mut curves = Vec::with_capacity(m.curves.len());
    // How far each curve's carrier may be from the curve, as its producer states it.
    let mut curve_slack: HashMap<&str, f64> = HashMap::new();
    let procedural_curves: HashMap<&str, &cadmpeg_ir::geometry::ProceduralCurve> = m.procedural_curves.iter().map(|p| (p.id.as_str(), p)).collect();
    for c in &m.curves {
        let fit = c
            .geometry
            .procedural_construction()
            .and_then(|p| procedural_curves.get(p.as_str()))
            .and_then(|p| p.definition().cache_fit_tolerance())
            .map_or(0.0, |t| t.get());
        curve_slack.insert(c.id.as_str(), fit.max(deflection(&c.geometry)));
        curve_of(c.id.as_str(), &c.geometry, &mut curves);
    }
    let procedural_surfaces: HashMap<&str, &cadmpeg_ir::geometry::ProceduralSurface> =
        m.procedural_surfaces.iter().map(|p| (p.id.as_str(), p)).collect();
    let mut surfaces = Vec::with_capacity(m.surfaces.len());
    // Whether each surface's side is opposite CADIR's, and the fit its cache is stated within.
    let mut sides: HashMap<&str, (bool, f64)> = HashMap::new();
    for s in &m.surfaces {
        let procedural = s.geometry.procedural_construction().and_then(|p| procedural_surfaces.get(p.as_str()).copied());
        let fit = match s.geometry.solved() {
            Some(_) => procedural.and_then(|p| p.definition().cache_fit_tolerance()).map_or(0.0, |t| t.get()),
            None => 0.0,
        };
        let reversed = surface_of(s.id.as_str(), &s.geometry, procedural, &mut surfaces);
        sides.insert(s.id.as_str(), (reversed, fit));
    }
    let points: HashMap<&str, [f64; 3]> = m.points.iter().map(|p| (p.id.as_str(), point(p.position().get()))).collect();
    let model = x::Model {
        units: x::LengthUnit::Millimetre,
        tolerance: Some(cad.tolerances.linear.get()),
        description: Vec::new(),
        bodies: m
            .bodies
            .iter()
            .filter(|b| b.kind != ir::BodyKind::Wire)
            .map(|b| x::Body {
                id: b.id.as_str().to_string(),
                name: b.name.clone(),
                kind: match b.kind {
                    ir::BodyKind::Solid => x::BodyKind::Solid,
                    ir::BodyKind::Sheet => x::BodyKind::Sheet,
                    ir::BodyKind::Wire => x::BodyKind::Wire,
                    ir::BodyKind::General => x::BodyKind::General,
                },
                regions: body_regions.remove(b.id.as_str()).unwrap_or_default(),
                placement: b.transform.as_ref().map(placement),
            })
            .collect(),
        regions: m
            .regions
            .iter()
            .map(|r| x::Region {
                id: r.id.as_str().to_string(),
                body: r.body.as_str().to_string(),
                // Every shell it names: a region whose shells are not all stated is left out of its
                // body's regions ([`unstated_regions`]).
                shells: r.stated_shells().map(|s| s.as_str().to_string()).collect(),
            })
            .collect(),
        shells: m
            .shells
            .iter()
            .map(|s| x::Shell {
                id: s.id.as_str().to_string(),
                region: s.region.as_str().to_string(),
                faces: shell_faces.remove(s.id.as_str()).unwrap_or_default(),
                wire_edges: s.wire_edges().map(|e| e.as_str().to_string()).collect(),
                free_vertices: s.free_vertices().map(|v| v.as_str().to_string()).collect(),
            })
            .collect(),
        faces: m
            .faces
            .iter()
            .map(|f| {
                let (reversed, fit) = sides.get(f.surface.as_str()).copied().unwrap_or((false, 0.0));
                let s = sense(f.sense);
                x::Face {
                    id: f.id.as_str().to_string(),
                    shell: f.shell.as_str().to_string(),
                    surface: f.surface.as_str().to_string(),
                    sense: if reversed { turned(s) } else { s },
                    loops: match &f.loops {
                        ir::FaceLoops::Unspecified { loops } => x::FaceLoops::Unspecified(loops.iter().map(|l| l.as_str().to_string()).collect()),
                        ir::FaceLoops::Classified { outer, inner } => x::FaceLoops::Classified {
                            outer: outer.as_str().to_string(),
                            inner: inner.iter().map(|l| l.as_str().to_string()).collect(),
                        },
                        // A boundary the file does not state whole: its stated loops and one it
                        // does not state, by which the reader refuses the face alone.
                        ir::FaceLoops::PartialUnspecified { .. } | ir::FaceLoops::PartialClassified { .. } => x::FaceLoops::Unspecified(
                            f.loops
                                .stated()
                                .map(|l| l.as_str().to_string())
                                .chain(std::iter::once(unstated_id(f.id.as_str(), "a loop of its boundary the file does not state")))
                                .collect(),
                        ),
                    },
                    tolerance: tolerance(f.tolerance.map(|t| t.get()), fit),
                }
            })
            .collect(),
        loops: m
            .loops
            .iter()
            .map(|l| x::Loop {
                id: l.id.as_str().to_string(),
                face: l.face.as_str().to_string(),
                boundary: match &l.boundary {
                    ir::LoopBoundary::Vertex { vertex, .. } => x::Boundary::Vertex(vertex.as_str().to_string()),
                    ir::LoopBoundary::Ring(ring) => x::Boundary::Ring(ring.coedges().iter().map(|c| c.as_str().to_string()).collect()),
                },
            })
            .collect(),
        coedges: m
            .coedges
            .iter()
            .map(|c| x::Coedge {
                id: c.id.as_str().to_string(),
                owner_loop: c.owner_loop.as_str().to_string(),
                edge: c.edge.as_str().to_string(),
                sense: sense(c.sense),
                // None: the reader makes its own, as before.
                pcurve: None,
            })
            .collect(),
        edges: m
            .edges
            .iter()
            .map(|e| {
                let (carrier, slack) = match &e.carrier {
                    ir::EdgeCarrier::Free => (x::EdgeCarrier::Free, 0.0),
                    ir::EdgeCarrier::Endpoints([a, b]) => (x::EdgeCarrier::Endpoints([a.get(), b.get()]), 0.0),
                    ir::EdgeCarrier::Curve(c) => (x::EdgeCarrier::Curve(c.as_str().to_string()), curve_slack.get(c.as_str()).copied().unwrap_or(0.0)),
                    ir::EdgeCarrier::Bounded(c, interval) => (
                        x::EdgeCarrier::Bounded { curve: c.as_str().to_string(), interval: interval.endpoints() },
                        curve_slack.get(c.as_str()).copied().unwrap_or(0.0),
                    ),
                };
                // A closed edge the file gives no vertex has none scx's model can hold: it names
                // one no vertex has, by which the reader refuses the faces through it.
                let (start, end) = match &e.ends {
                    Some(ends) => (ends.start.as_str().to_string(), ends.end.as_str().to_string()),
                    None => {
                        let none = unstated_id(e.id.as_str(), "a closed edge with no vertex");
                        (none.clone(), none)
                    }
                };
                x::Edge { id: e.id.as_str().to_string(), carrier, start, end, tolerance: tolerance(e.tolerance.map(|t| t.get()), slack) }
            })
            .collect(),
        vertices: m
            .vertices
            .iter()
            .map(|v| x::Vertex {
                id: v.id.as_str().to_string(),
                // A point the file does not have is no point: the reader refuses its faces.
                point: points.get(v.point.as_str()).copied().unwrap_or([f64::NAN; 3]),
                tolerance: v.tolerance.map(|t| t.get()),
            })
            .collect(),
        curves,
        surfaces,
        sources: Vec::new(),
    };
    (model, unstated)
}

/// A polyline's chordal deflection, through the placements it is under: how far its producer
/// says the samples' chords stand from the curve they sample; 0 for any other carrier.
fn deflection(g: &CurveGeometry) -> f64 {
    let mut at = g.solved();
    for _ in 0..=MAX_PLACEMENTS {
        match at {
            // A polyline whose producer states no deflection has none to add.
            Some(SolvedCurveGeometry::Polyline(p)) => return p.chordal_deflection().map_or(0.0, |d| d.get()),
            Some(SolvedCurveGeometry::Transformed(placed)) => at = Some(placed.basis()),
            _ => return 0.0,
        }
    }
    0.0
}

/// Curve `id` of geometry `g` appended to `out`, with the bases of its placements before it.
fn curve_of(id: &str, g: &CurveGeometry, out: &mut Vec<x::Curve>) {
    let carrier = match g.solved() {
        Some(solved) => solved_curve(id, solved, 0, out),
        None => x::CurveCarrier::Other { kind: "a procedural curve without its solved form".into() },
    };
    out.push(x::Curve { id: id.to_string(), carrier });
}

fn solved_curve(id: &str, g: &SolvedCurveGeometry, depth: usize, out: &mut Vec<x::Curve>) -> x::CurveCarrier {
    use x::CurveCarrier as C;
    match g {
        SolvedCurveGeometry::Line(l) => C::Line { origin: point(l.origin().get()), direction: unit(&l.direction()) },
        SolvedCurveGeometry::Circle(c) => C::Circle { frame: frame(point(c.center().get()), c.frame()), radius: c.radius().get() },
        SolvedCurveGeometry::Ellipse(e) => {
            C::Ellipse { frame: frame(point(e.center().get()), e.frame()), major: e.major_radius().get(), minor: e.minor_radius().get() }
        }
        SolvedCurveGeometry::Parabola(p) => C::Parabola { frame: frame(point(p.vertex().get()), p.frame()), focal: p.focal_distance().get() },
        SolvedCurveGeometry::Hyperbola(h) => {
            C::Hyperbola { frame: frame(point(h.center().get()), h.frame()), major: h.major_radius().get(), minor: h.minor_radius().get() }
        }
        SolvedCurveGeometry::Degenerate(d) => C::Degenerate { point: point(d.point().get()) },
        SolvedCurveGeometry::Nurbs(n) => C::Nurbs(x::NurbsCurve {
            degree: n.degree(),
            knots: n.knots().as_slice().to_vec(),
            points: n.control_points().into_iter().map(|p| point(p.get())).collect(),
            weights: n.weights().map(|w| w.into_iter().map(|w| w.get()).collect()),
            periodic: n.periodic(),
        }),
        SolvedCurveGeometry::Polyline(p) => C::Polyline { points: p.points().map(|q| point(q.get())).collect() },
        SolvedCurveGeometry::Transformed(placed) => {
            if depth >= MAX_PLACEMENTS {
                return C::Other { kind: "placed curves nested too deeply".into() };
            }
            let basis = format!("{id}#basis{depth}");
            let carrier = solved_curve(id, placed.basis(), depth + 1, out);
            out.push(x::Curve { id: basis.clone(), carrier });
            C::Placed { basis, placement: placement(placed.transform()) }
        }
        SolvedCurveGeometry::Composite { .. } => C::Other { kind: "composite curve".into() },
        SolvedCurveGeometry::Unknown { .. } => C::Other { kind: "a curve of a kind the producer did not state".into() },
    }
}

/// Surface `id` of geometry `g` (`procedural`, its construction where it is one) appended to
/// `out`, with the bases of its placements before it; whether scx's side of it is opposite
/// CADIR's.
fn surface_of(id: &str, g: &SurfaceGeometry, procedural: Option<&cadmpeg_ir::geometry::ProceduralSurface>, out: &mut Vec<x::Surface>) -> bool {
    let (carrier, reversed) = match g.solved() {
        Some(SolvedSurfaceGeometry::Unknown { .. }) | None if procedural.is_some() => match procedural {
            Some(p) => swept(p.definition()),
            None => (x::SurfaceCarrier::Other { kind: "a procedural surface".into() }, false),
        },
        Some(solved) => solved_surface(id, solved, 0, out),
        None => (x::SurfaceCarrier::Other { kind: "a procedural surface without its solved form".into() }, false),
    };
    out.push(x::Surface { id: id.to_string(), carrier });
    reversed
}

/// A procedural surface with no solved form as its definition, where scx's model has one: a
/// linear sweep or extrusion (u along the directrix, v along the direction, STEP's form) and a
/// revolution (u round the axis, v along the directrix, STEP's form).
fn swept(d: &ProceduralSurfaceDefinition) -> (x::SurfaceCarrier, bool) {
    use x::SurfaceCarrier as S;
    let vector = |v: cadmpeg_ir::math::Vector3| [v.x, v.y, v.z];
    match d {
        ProceduralSurfaceDefinition::LinearSweep(c) => {
            (S::Extrusion { profile: c.directrix().as_str().to_string(), vector: vector(c.direction().get()) }, false)
        }
        ProceduralSurfaceDefinition::Extrusion(c) => {
            // A revision form's first flag runs the directrix the other way, which turns the
            // normal.
            let reversed = c.revision_form().and_then(|f| f.flags.first().copied()).unwrap_or(false);
            (S::Extrusion { profile: c.directrix().as_str().to_string(), vector: vector(c.direction().get()) }, reversed)
        }
        ProceduralSurfaceDefinition::AxisRevolution(c) => (
            S::Revolution { profile: c.directrix().as_str().to_string(), origin: point(c.axis_origin().get()), axis: unit(&c.axis_direction()) },
            false,
        ),
        ProceduralSurfaceDefinition::Revolution(c) => (
            S::Revolution { profile: c.directrix().as_str().to_string(), origin: point(c.axis_origin().get()), axis: unit(&c.axis_direction()) },
            // u along the directrix and v round the axis unless transposed: the other way round.
            !*c.transposed(),
        ),
        _ => (S::Other { kind: "a procedural surface of this kind with no solved form".into() }, false),
    }
}

fn solved_surface(id: &str, g: &SolvedSurfaceGeometry, depth: usize, out: &mut Vec<x::Surface>) -> (x::SurfaceCarrier, bool) {
    use x::SurfaceCarrier as S;
    match g {
        SolvedSurfaceGeometry::Plane(p) => (S::Plane { frame: frame(point(p.origin().get()), p.frame()) }, false),
        SolvedSurfaceGeometry::Cylinder(c) => (S::Cylinder { frame: frame(point(c.origin().get()), c.frame()), radius: c.radius().get() }, false),
        SolvedSurfaceGeometry::Cone(c) => {
            if c.ratio().get() != 1.0 {
                return (S::Other { kind: "elliptical cone".into() }, false);
            }
            (S::Cone { frame: frame(point(c.origin().get()), c.frame()), radius: c.radius().get(), half_angle: c.half_angle().get() }, false)
        }
        SolvedSurfaceGeometry::Sphere(s) => {
            // CADIR places the points of a sphere of negative radius on the other side of its
            // centre, its normal still along the frame: the sphere of the radius's size, the
            // other way out.
            let r = s.radius().get();
            (S::Sphere { frame: frame(point(s.center().get()), s.frame()), radius: r.abs() }, r < 0.0)
        }
        // A negative tube radius is the same surface with v moved by π, on the same side. A
        // reversed parameter frame is the same surface at (u + π, π − v), whose normal is turned.
        SolvedSurfaceGeometry::Torus(t) => (
            S::Torus { frame: frame(point(t.center().get()), t.frame()), major: t.major_radius().get(), minor: t.minor_radius().get().abs() },
            t.parameter_frame_reversed(),
        ),
        SolvedSurfaceGeometry::Nurbs(n) => (
            S::Nurbs(x::NurbsSurface {
                u_degree: n.u_degree(),
                v_degree: n.v_degree(),
                u_knots: n.u_knots().as_slice().to_vec(),
                v_knots: n.v_knots().as_slice().to_vec(),
                points: n.control_grid().into_iter().map(|row| row.into_iter().map(|p| point(p.get())).collect()).collect(),
                weights: n.weights().map(|w| w.into_iter().map(|row| row.into_iter().map(|w| w.get()).collect()).collect()),
                u_periodic: n.u_periodic(),
                v_periodic: n.v_periodic(),
            }),
            n.normal_reversed(),
        ),
        SolvedSurfaceGeometry::Transformed(placed) => {
            if depth >= MAX_PLACEMENTS {
                return (S::Other { kind: "placed surfaces nested too deeply".into() }, false);
            }
            let basis = format!("{id}#basis{depth}");
            let (carrier, reversed) = solved_surface(id, placed.basis(), depth + 1, out);
            out.push(x::Surface { id: basis.clone(), carrier });
            (S::Placed { basis, placement: placement(placed.transform()) }, reversed)
        }
        SolvedSurfaceGeometry::Polygonal(_) => (S::Other { kind: "polygonal surface".into() }, false),
        SolvedSurfaceGeometry::Unknown { .. } => (S::Other { kind: "a surface of a kind the producer did not state".into() }, false),
    }
}
