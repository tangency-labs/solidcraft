//! An scx body written into CADIR, cadmpeg's neutral model: the kernel's writer
//! ([`solidcraft_kernel::cadir::write`], scx's)
//! writes it as scx's neutral model, which is restated here field by field as CADIR's, the
//! inverse of [`crate::cadir_read`]. Both models' topology is STEP's, so the restatement makes no
//! judgement: senses, loops, tolerances and pcurves go across as scx writes them.
//!
//! What it maps:
//! - Every scx body written (one per solid region, one for the sheets) is a region of one CADIR
//!   body: a solid when all are solids, a sheet when all are sheets, else a general body.
//! - A carrier keeps its kind. Where CADIR holds a curve on another parameter than scx's (a line
//!   by a unit direction, an ellipse by its major axis, an arc starting within its first turn),
//!   the parameter moves by an increasing affine map, and the edge's interval and its pcurves'
//!   go through the same map.
//! - An extrusion or a revolution is CADIR's procedural linear sweep or axis revolution of its
//!   profile, as the reader reads them back.
//! - A carrier scx names but CADIR has no kind for (scx's `Other`, a placed carrier) is refused by
//!   name: nothing is approximated.
//! - CADIR 11 states a face's shell and a region's body, not a shell's faces or a body's regions,
//!   which it derives from those, in id order. Each face's and region's `n` is zero-padded, so that
//!   order is scx's.
//!
//! Ids are `<prefix>:<kind>#<n>`, `n` the entity's place in scx's model (a region's, its place in
//! scx's bodies' lists of regions).

use solidcraft_math::det::DetMath as _;
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, HyperbolaCurve, LineCurve, ParabolaCurve, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis, WeightedPole3};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, EllipsePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles, WeightedPole2,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{AxisRevolutionSurfaceConstruction, LinearSweepSurfaceConstruction};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralSurfaceId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{NonZeroReal, PositiveLength};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, PcurveUse, Point, Region, Sense, Shell,
    Vertex,
};
use cadmpeg_ir::units::FinitePoint3;
use scx_cadir_model as x;

type W<T> = Result<T, String>;

/// A body written into a model.
pub(crate) struct Written {
    pub body: BodyId,
    /// Each face's CADIR face, by the body's face index (its place in face id order).
    pub faces: Vec<Option<FaceId>>,
    /// The body's resolution (mm), the model's linear tolerance as scx writes it.
    pub tolerance: f64,
}

/// `b` appended to `model` (a CADIR document's geometry) as one body named `name`, its ids
/// `<id_prefix>:<kind>#<n>`. Nothing is added where any of it cannot be written, and the error says
/// what.
pub(crate) fn write_body(model: &mut Topology, b: &solidcraft_kernel::Body, id_prefix: &str, name: Option<&str>) -> W<Written> {
    let written = solidcraft_kernel::cadir::write(b)?;
    let mut w = Restate { prefix: id_prefix, out: Topology::default(), params: HashMap::new() };
    let body: BodyId = w.id("body", 0)?;
    if model.bodies.iter().any(|x| x.id == body) {
        return Err(format!("the model has body {body} already"));
    }
    let faces = w.model(&written.model, &body, name)?;
    // The body's face index is the face's place in id order.
    let mut by_index = vec![None; b.face_count()];
    for (i, written_id) in &written.faces {
        if let Some(id) = faces.get(written_id.as_str())
            && let Some(slot) = by_index.get_mut(*i)
        {
            *slot = Some(id.clone());
        }
    }
    let out = w.out;
    model.bodies.extend(out.bodies);
    model.regions.extend(out.regions);
    model.shells.extend(out.shells);
    model.faces.extend(out.faces);
    model.loops.extend(out.loops);
    model.coedges.extend(out.coedges);
    model.edges.extend(out.edges);
    model.vertices.extend(out.vertices);
    model.points.extend(out.points);
    model.surfaces.extend(out.surfaces);
    model.procedural_surfaces.extend(out.procedural_surfaces);
    model.curves.extend(out.curves);
    model.pcurves.extend(out.pcurves);
    Ok(Written { body, faces: by_index, tolerance: written.model.tolerance.unwrap_or(0.0) })
}

/// CADIR's parameter of a curve against scx's: `t' = scale t + shift`, `scale` > 0.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Param {
    scale: f64,
    shift: f64,
}

impl Param {
    const IDENTITY: Param = Param { scale: 1.0, shift: 0.0 };

    fn apply(&self, t: f64) -> f64 {
        self.scale * t + self.shift
    }
}

struct Restate<'a> {
    prefix: &'a str,
    /// What is written, moved into the caller's model once all of it is.
    out: Topology,
    /// Each curve's CADIR parameter against scx's, by scx's curve id.
    params: HashMap<String, Param>,
}

fn sense(s: x::Sense) -> Sense {
    match s {
        x::Sense::Forward => Sense::Forward,
        x::Sense::Reversed => Sense::Reversed,
    }
}

fn p3(p: [f64; 3]) -> Point3 {
    Point3::new(p[0], p[1], p[2])
}

fn length(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// `v` scaled to unit length, or why not.
fn unit(v: [f64; 3], what: &str) -> W<Vector3> {
    let n = length(v);
    if n.is_finite() && n > 0.0 { Ok(Vector3::new(v[0] / n, v[1] / n, v[2] / n)) } else { Err(format!("a degenerate {what}")) }
}

/// A frame's axis and x direction, each of unit length.
fn axes(f: &x::Frame, what: &str) -> W<(Vector3, Vector3)> {
    Ok((unit(f.axis, what)?, unit(f.x, what)?))
}

fn weight(w: f64) -> W<NonZeroReal> {
    NonZeroReal::new(w).filter(|w| w.get() > 0.0).ok_or_else(|| "a non-positive rational weight".to_string())
}

/// Key `n` of a face or a region: CADIR 11 states a face's shell and a region's body, not a
/// shell's faces or a body's regions, which are in the model's order, by id. Ten digits, so that
/// order is the order written (more than a model holds).
fn ordinal(n: usize) -> String {
    format!("{n:010}")
}

/// The whole turns that take angle `t` into `[0, 2π)`, CADIR's start of an arc on a circle or
/// ellipse.
fn turns_back(t: f64) -> f64 {
    let s = -(t / TAU).floor() * TAU;
    match t + s {
        start if !s.is_finite() || !start.is_finite() => 0.0,
        start if (0.0..TAU).contains(&start) => s,
        // Within rounding of a whole turn: it starts at 0.
        _ => -t,
    }
}

impl Restate<'_> {
    fn id<T: TryFrom<String>>(&self, kind: &str, key: impl std::fmt::Display) -> W<T> {
        let s = format!("{}:{kind}#{key}", self.prefix);
        T::try_from(s.clone()).map_err(|_| format!("{s} is not a CADIR identity"))
    }

    /// Every entity of `m` restated as one body `body`; each scx face id's CADIR face.
    fn model(&mut self, m: &x::Model, body: &BodyId, name: Option<&str>) -> W<HashMap<String, FaceId>> {
        if m.units != x::LengthUnit::Millimetre {
            return Err("scx wrote the model in a unit other than millimetres".into());
        }
        let index = |ids: Vec<&str>| -> HashMap<String, usize> { ids.into_iter().enumerate().map(|(i, s)| (s.to_string(), i)).collect() };
        let regions = index(m.regions.iter().map(|r| r.id.as_str()).collect());
        let shells = index(m.shells.iter().map(|s| s.id.as_str()).collect());
        let faces = index(m.faces.iter().map(|f| f.id.as_str()).collect());
        let loops = index(m.loops.iter().map(|l| l.id.as_str()).collect());
        let coedges = index(m.coedges.iter().map(|c| c.id.as_str()).collect());
        let edges = index(m.edges.iter().map(|e| e.id.as_str()).collect());
        let vertices = index(m.vertices.iter().map(|v| v.id.as_str()).collect());
        let curves = index(m.curves.iter().map(|c| c.id.as_str()).collect());
        let surfaces = index(m.surfaces.iter().map(|s| s.id.as_str()).collect());
        let at = |map: &HashMap<String, usize>, id: &str, what: &str| -> W<usize> {
            map.get(id).copied().ok_or_else(|| format!("scx's model names {what} {id}, which it does not hold"))
        };

        // The body: its kind from scx's bodies, its regions theirs.
        let kinds: Vec<x::BodyKind> = m.bodies.iter().map(|b| b.kind).collect();
        let kind = match kinds.first() {
            None => return Err("a body without faces, edges or vertices".into()),
            Some(first) if kinds.iter().all(|k| k == first) => match first {
                x::BodyKind::Solid => BodyKind::Solid,
                x::BodyKind::Sheet => BodyKind::Sheet,
                x::BodyKind::Wire => BodyKind::Wire,
                x::BodyKind::General => BodyKind::General,
            },
            Some(_) => BodyKind::General,
        };
        if m.bodies.iter().any(|b| b.placement.is_some()) {
            return Err("scx wrote a placed body".into());
        }
        // CADIR states a region's body, not a body's regions: they are the model's, by id. Each
        // region's key is its place in scx's bodies' lists, so that order is theirs; every region
        // is listed once.
        let mut region_keys: HashMap<&str, usize> = HashMap::new();
        for b in &m.bodies {
            for r in &b.regions {
                at(&regions, r, "region")?;
                let key = region_keys.len();
                if region_keys.insert(r.as_str(), key).is_some() {
                    return Err(format!("scx's bodies list region {r} twice"));
                }
            }
        }
        let region_key = |r: &str| -> W<String> {
            region_keys.get(r).map(|k| ordinal(*k)).ok_or_else(|| format!("scx's model holds region {r}, which no body lists"))
        };
        self.out.bodies.push(Body {
            id: body.clone(),
            kind,
            transform: None,
            name: name.map(str::to_string),
            color: None,
            visible: None,
            unstated: None,
        });
        for r in &m.regions {
            let shells = r.shells.iter().map(|s| self.id::<ShellId>("shell", at(&shells, s, "shell")?)).collect::<W<Vec<_>>>()?;
            let id: RegionId = self.id("region", region_key(&r.id)?)?;
            self.out.regions.push(Region::new(id, body.clone(), shells));
        }
        // CADIR states a face's shell, not a shell's faces: each face names its shell, and a shell
        // lists the faces that name it, each once.
        let mut naming: HashMap<&str, usize> = HashMap::new();
        for f in &m.faces {
            *naming.entry(f.shell.as_str()).or_default() += 1;
        }
        for (i, s) in m.shells.iter().enumerate() {
            let id: ShellId = self.id("shell", i)?;
            let region: RegionId = self.id("region", region_key(&s.region)?)?;
            let mut listed = std::collections::HashSet::new();
            for f in &s.faces {
                let named = m.faces.get(at(&faces, f, "face")?).is_some_and(|face| face.shell == s.id);
                if !named || !listed.insert(f.as_str()) {
                    return Err(format!("shell {i}: its faces are not those that name it, each once"));
                }
            }
            if naming.get(s.id.as_str()).copied().unwrap_or(0) != listed.len() {
                return Err(format!("shell {i}: its faces are not those that name it, each once"));
            }
            let e = s.wire_edges.iter().map(|e| self.id::<EdgeId>("edge", at(&edges, e, "edge")?)).collect::<W<Vec<_>>>()?;
            let v = s.free_vertices.iter().map(|v| self.id::<VertexId>("vertex", at(&vertices, v, "vertex")?)).collect::<W<Vec<_>>>()?;
            self.out.shells.push(Shell::with_members(id, region, e, v));
        }

        // Geometry: curves first, so a surface's profile and an edge's interval find their
        // parameter.
        for (i, c) in m.curves.iter().enumerate() {
            let (g, param) = curve(&c.carrier).map_err(|e| format!("curve {i}: {e}"))?;
            self.params.insert(c.id.clone(), param);
            self.out.curves.push(Curve { id: self.id("curve", i)?, geometry: CurveGeometry::Solved(g), parameter_range: None, source_object: None });
        }
        for (i, s) in m.surfaces.iter().enumerate() {
            let id: SurfaceId = self.id("surface", i)?;
            let geometry = match &s.carrier {
                x::SurfaceCarrier::Extrusion { profile, vector } => {
                    let directrix: CurveId = self.id("curve", at(&curves, profile, "curve")?)?;
                    let c = LinearSweepSurfaceConstruction::try_new(directrix, Vector3::new(vector[0], vector[1], vector[2]))
                        .map_err(|e| format!("surface {i}: {e}"))?;
                    self.procedural(i, ProceduralSurfaceDefinition::LinearSweep(c))?
                }
                x::SurfaceCarrier::Revolution { profile, origin, axis } => {
                    let directrix: CurveId = self.id("curve", at(&curves, profile, "curve")?)?;
                    let c = AxisRevolutionSurfaceConstruction::try_new(directrix, p3(*origin), unit(*axis, "revolution axis")?)
                        .map_err(|e| format!("surface {i}: {e}"))?;
                    self.procedural(i, ProceduralSurfaceDefinition::AxisRevolution(c))?
                }
                carrier => SurfaceGeometry::Solved(surface(carrier).map_err(|e| format!("surface {i}: {e}"))?),
            };
            self.out.surfaces.push(Surface { id, geometry, source_object: None });
        }

        // Vertices and their points.
        for (i, v) in m.vertices.iter().enumerate() {
            let (id, point): (VertexId, PointId) = (self.id("vertex", i)?, self.id("point", i)?);
            let at = FinitePoint3::new(p3(v.point)).ok_or_else(|| format!("vertex {i}: a point that is not finite"))?;
            self.out.points.push(Point::new(point.clone(), at, None));
            self.out.vertices.push(Vertex { id, point, tolerance: v.tolerance.and_then(PositiveLength::new) });
        }
        // Edges, each on its curve's CADIR parameter; an arc starts within its first turn.
        let mut edge_params: Vec<Param> = Vec::with_capacity(m.edges.len());
        let mut edge_ranges: Vec<Option<[f64; 2]>> = Vec::with_capacity(m.edges.len());
        for (i, e) in m.edges.iter().enumerate() {
            let what = format!("edge {i}");
            let (carrier, param, range) = match &e.carrier {
                x::EdgeCarrier::Bounded { curve: c, interval } => {
                    let k = at(&curves, c, "curve")?;
                    let mut param = self.params.get(c).copied().unwrap_or(Param::IDENTITY);
                    let periodic = matches!(
                        self.out.curves.get(k).map(|c| &c.geometry),
                        Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)))
                    );
                    let [a, z] = interval.map(|t| param.apply(t));
                    if periodic && (z - a - TAU).abs() > 1e-9 {
                        param.shift += turns_back(a);
                    }
                    let range = interval.map(|t| param.apply(t));
                    if !(range[0] < range[1]) {
                        return Err(format!("{what}: an interval that is not increasing"));
                    }
                    let carrier = EdgeCarrier::new(Some(self.id("curve", k)?), Some(range)).map_err(|m| format!("{what}: {m}"))?;
                    (carrier, param, Some(range))
                }
                x::EdgeCarrier::Curve(c) => {
                    let k = at(&curves, c, "curve")?;
                    let param = self.params.get(c).copied().unwrap_or(Param::IDENTITY);
                    (EdgeCarrier::new(Some(self.id("curve", k)?), None).map_err(|m| format!("{what}: {m}"))?, param, None)
                }
                x::EdgeCarrier::Free | x::EdgeCarrier::Endpoints(_) => return Err(format!("{what}: an edge without its curve")),
            };
            edge_params.push(param);
            edge_ranges.push(range);
            let ends = EdgeEnds::new(self.id("vertex", at(&vertices, &e.start, "vertex")?)?, self.id("vertex", at(&vertices, &e.end, "vertex")?)?);
            self.out.edges.push(Edge { id: self.id("edge", i)?, carrier, ends: Some(ends), tolerance: e.tolerance.and_then(PositiveLength::new) });
        }

        // Faces and their loops.
        let mut out_faces = HashMap::new();
        for (i, f) in m.faces.iter().enumerate() {
            let id: FaceId = self.id("face", ordinal(i))?;
            let loop_id = |l: &str| -> W<LoopId> { self.id("loop", at(&loops, l, "loop")?) };
            let face_loops = match &f.loops {
                x::FaceLoops::Unspecified(ls) => FaceLoops::unspecified(ls.iter().map(|l| loop_id(l)).collect::<W<_>>()?),
                x::FaceLoops::Classified { outer, inner } => {
                    FaceLoops::classified(loop_id(outer)?, inner.iter().map(|l| loop_id(l)).collect::<W<_>>()?)
                }
            };
            self.out.faces.push(Face {
                id: id.clone(),
                shell: self.id("shell", at(&shells, &f.shell, "shell")?)?,
                surface: self.id("surface", at(&surfaces, &f.surface, "surface")?)?,
                sense: sense(f.sense),
                loops: face_loops,
                name: None,
                color: None,
                tolerance: f.tolerance.and_then(PositiveLength::new),
            });
            out_faces.insert(f.id.clone(), id);
        }
        for (i, l) in m.loops.iter().enumerate() {
            let boundary = match &l.boundary {
                x::Boundary::Vertex(v) => LoopBoundary::Vertex { vertex: self.id("vertex", at(&vertices, v, "vertex")?)?, pcurves: Vec::new() },
                x::Boundary::Ring(ring) => {
                    let ring = ring.iter().map(|c| self.id::<CoedgeId>("coedge", at(&coedges, c, "coedge")?)).collect::<W<Vec<_>>>()?;
                    LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).map_err(|m| format!("loop {i}: {m}"))?)
                }
            };
            self.out.loops.push(Loop { id: self.id("loop", i)?, face: self.id("face", ordinal(at(&faces, &l.face, "face")?))?, boundary });
        }

        // Coedges, each edge's in a ring about it (`radial_next`) in scx's order, with their
        // pcurves on their edge's CADIR parameter.
        let mut around: Vec<Vec<usize>> = vec![Vec::new(); m.edges.len()];
        for (i, c) in m.coedges.iter().enumerate() {
            if let Some(ring) = around.get_mut(at(&edges, &c.edge, "edge")?) {
                ring.push(i);
            }
        }
        let mut next: Vec<usize> = (0..m.coedges.len()).collect();
        for ring in &around {
            for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                if let Some(slot) = next.get_mut(*a) {
                    *slot = *b;
                }
            }
        }
        for (i, c) in m.coedges.iter().enumerate() {
            let what = format!("coedge {i}");
            let e = at(&edges, &c.edge, "edge")?;
            let param = edge_params.get(e).copied().unwrap_or(Param::IDENTITY);
            let mut pcurves = Vec::new();
            if let Some(pc) = &c.pcurve {
                let geometry = pcurve(pc, param).map_err(|m| format!("{what}: its pcurve: {m}"))?;
                let id: PcurveId = self.id("pcurve", i)?;
                self.out.pcurves.push(Pcurve { id: id.clone(), geometry, metadata: PcurveMetadata::default() });
                // The pcurve runs over its edge's interval, the way the coedge runs.
                let parameter_range = edge_ranges.get(e).copied().flatten().and_then(|[a, z]| {
                    DirectedParameterRange::new(match c.sense {
                        x::Sense::Forward => [a, z],
                        x::Sense::Reversed => [z, a],
                    })
                    .ok()
                });
                pcurves.push(PcurveUse { pcurve: id, isoparametric: None, parameter_range });
            }
            self.out.coedges.push(Coedge {
                id: self.id("coedge", i)?,
                owner_loop: self.id("loop", at(&loops, &c.owner_loop, "loop")?)?,
                edge: self.id("edge", e)?,
                radial_next: self.id("coedge", next.get(i).copied().unwrap_or(i))?,
                sense: sense(c.sense),
                pcurves,
                use_curve: None,
            });
        }
        Ok(out_faces)
    }

    /// Surface `i` as CADIR's procedural surface of `definition`.
    fn procedural(&mut self, i: usize, definition: ProceduralSurfaceDefinition) -> W<SurfaceGeometry> {
        let construction: ProceduralSurfaceId = self.id("procedural-surface", i)?;
        self.out.procedural_surfaces.push(ProceduralSurface::new(construction.clone(), definition, None));
        Ok(SurfaceGeometry::Procedural { construction, cache: None })
    }
}

/// scx's curve carrier as CADIR's, with CADIR's parameter against scx's.
fn curve(c: &x::CurveCarrier) -> W<(SolvedCurveGeometry, Param)> {
    use x::CurveCarrier as C;
    Ok(match c {
        C::Line { origin, direction } => {
            // CADIR's line runs along a unit direction: `|direction|` times as fast.
            let speed = length(*direction);
            let line = LineCurve::try_new(p3(*origin), unit(*direction, "line")?).map_err(str::to_string)?;
            (SolvedCurveGeometry::Line(line), Param { scale: speed, shift: 0.0 })
        }
        C::Circle { frame, radius } => {
            let (z, xd) = axes(frame, "circle frame")?;
            let circle = CircleCurve::try_new(p3(frame.origin), z, xd, *radius).map_err(str::to_string)?;
            (SolvedCurveGeometry::Circle(circle), Param::IDENTITY)
        }
        C::Ellipse { frame, major, minor } => {
            let (z, xd) = axes(frame, "ellipse frame")?;
            if major >= minor {
                let e = EllipseCurve::try_new(p3(frame.origin), z, xd, *major, *minor).map_err(str::to_string)?;
                (SolvedCurveGeometry::Ellipse(e), Param::IDENTITY)
            } else {
                // `o + a cos t x + b sin t y` is `o + b cos s y + a sin s (−x)` at s = t − π/2:
                // CADIR's major axis is y, the frame turned a quarter turn about z.
                let y = unit(cross(frame.axis, frame.x), "ellipse frame")?;
                let e = EllipseCurve::try_new(p3(frame.origin), z, y, *minor, *major).map_err(str::to_string)?;
                (SolvedCurveGeometry::Ellipse(e), Param { scale: 1.0, shift: -FRAC_PI_2 })
            }
        }
        C::Parabola { frame, focal } => {
            let (z, xd) = axes(frame, "parabola frame")?;
            let p = ParabolaCurve::try_new(p3(frame.origin), z, xd, *focal).map_err(str::to_string)?;
            (SolvedCurveGeometry::Parabola(p), Param::IDENTITY)
        }
        C::Hyperbola { frame, major, minor } => {
            let (z, xd) = axes(frame, "hyperbola frame")?;
            let h = HyperbolaCurve::try_new(p3(frame.origin), z, xd, *major, *minor).map_err(str::to_string)?;
            (SolvedCurveGeometry::Hyperbola(h), Param::IDENTITY)
        }
        C::Nurbs(n) => {
            let poles = match &n.weights {
                None => NurbsPoles3::Polynomial { points: n.points.iter().map(|p| p3(*p)).collect() },
                Some(ws) => {
                    if ws.len() != n.points.len() {
                        return Err("a NURBS curve with as many weights as points".into());
                    }
                    let points =
                        n.points.iter().zip(ws).map(|(p, w)| Ok(WeightedPole3 { point: p3(*p), weight: weight(*w)? })).collect::<W<Vec<_>>>()?;
                    NurbsPoles3::Rational { points }
                }
            };
            let curve = NurbsCurve::new(n.degree, n.knots.clone(), poles, n.periodic).map_err(|e| e.to_string())?;
            (SolvedCurveGeometry::Nurbs(curve), Param::IDENTITY)
        }
        C::Polyline { .. } => return Err("a polyline, which scx's writer does not write".into()),
        C::Degenerate { .. } => return Err("a degenerate curve, which scx's writer does not write".into()),
        C::NurbsWeighted(_) | C::Form(_) => return Err("a curve form that scx's writer does not write".into()),
        C::Placed { .. } => return Err("a placed curve, which scx's writer does not write".into()),
        C::Other { kind } => return Err(format!("a curve CADIR has no kind for ({kind})")),
    })
}

/// scx's surface carrier as CADIR's (the procedural kinds are the caller's): the same (u, v), as
/// both are STEP's.
fn surface(s: &x::SurfaceCarrier) -> W<SolvedSurfaceGeometry> {
    use x::SurfaceCarrier as S;
    Ok(match s {
        S::Plane { frame } => {
            let (z, xd) = axes(frame, "plane frame")?;
            SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(p3(frame.origin), z, xd).map_err(str::to_string)?)
        }
        S::Cylinder { frame, radius } => {
            let (z, xd) = axes(frame, "cylinder frame")?;
            SolvedSurfaceGeometry::Cylinder(CylinderSurface::try_new(p3(frame.origin), z, xd, *radius).map_err(str::to_string)?)
        }
        S::Cone { frame, radius, half_angle } => {
            // CADIR's cone is STEP's, of ratio 1: `radius + v tan(half_angle)`.
            let (z, xd) = axes(frame, "cone frame")?;
            SolvedSurfaceGeometry::Cone(ConeSurface::try_new(p3(frame.origin), z, xd, *radius, 1.0, *half_angle).map_err(str::to_string)?)
        }
        S::Sphere { frame, radius } => {
            let (z, xd) = axes(frame, "sphere frame")?;
            SolvedSurfaceGeometry::Sphere(SphereSurface::try_new(p3(frame.origin), z, xd, *radius).map_err(str::to_string)?)
        }
        S::Torus { frame, major, minor } => {
            let (z, xd) = axes(frame, "torus frame")?;
            SolvedSurfaceGeometry::Torus(TorusSurface::try_new(p3(frame.origin), z, xd, *major, *minor).map_err(str::to_string)?)
        }
        S::Nurbs(n) => {
            let rows = n.points.len();
            let columns = n.points.first().map_or(0, Vec::len);
            if n.points.iter().any(|r| r.len() != columns) {
                return Err("a NURBS surface whose rows differ in length".into());
            }
            let grid = match &n.weights {
                None => NurbsPoleGrid::Polynomial { rows: n.points.iter().map(|r| r.iter().map(|p| p3(*p)).collect()).collect() },
                Some(ws) => {
                    if ws.len() != rows || ws.iter().any(|r| r.len() != columns) {
                        return Err("a NURBS surface whose weights are not its net's shape".into());
                    }
                    let rows = n
                        .points
                        .iter()
                        .zip(ws)
                        .map(|(r, wr)| r.iter().zip(wr).map(|(p, w)| Ok(WeightedPole3 { point: p3(*p), weight: weight(*w)? })).collect::<W<Vec<_>>>())
                        .collect::<W<Vec<_>>>()?;
                    NurbsPoleGrid::Rational { rows }
                }
            };
            let surface = NurbsSurface::new(
                NurbsSurfaceAxis::new(n.u_degree, n.u_knots.clone(), n.u_periodic),
                NurbsSurfaceAxis::new(n.v_degree, n.v_knots.clone(), n.v_periodic),
                grid,
                false,
            )
            .map_err(|e| e.to_string())?;
            SolvedSurfaceGeometry::Nurbs(surface)
        }
        S::Extrusion { .. } | S::Revolution { .. } => return Err("a procedural surface out of place".into()),
        S::NurbsWeighted(_) | S::Defined(_) => return Err("a surface form that scx's writer does not write".into()),
        S::Placed { .. } => return Err("a placed surface, which scx's writer does not write".into()),
        S::Other { kind } => return Err(format!("a surface CADIR has no kind for ({kind})")),
    })
}

/// scx's pcurve as CADIR's, on CADIR's parameter `param` of its edge: at `t' = param(t)` it is
/// scx's at `t`.
fn pcurve(c: &x::Pcurve, param: Param) -> W<PcurveGeometry> {
    let Param { scale, shift } = param;
    if !(scale > 0.0 && scale.is_finite() && shift.is_finite()) {
        return Err("an edge parameter that is not an increasing map".into());
    }
    // A conic's frame turned by `-shift` keeps its points at `t + shift`.
    let conic_axes = |xv: [f64; 2], s: x::Sense| -> W<(Point2, Point2)> {
        if scale != 1.0 {
            return Err("a circle or ellipse on an edge whose parameter CADIR scales".into());
        }
        let n = xv[0].det_hypot(xv[1]);
        if !(n > 0.0 && n.is_finite()) {
            return Err("a circle or ellipse with no x axis".into());
        }
        let xu = [xv[0] / n, xv[1] / n];
        let sign = match s {
            x::Sense::Forward => 1.0,
            x::Sense::Reversed => -1.0,
        };
        let yu = [-sign * xu[1], sign * xu[0]];
        let (c, s) = (shift.det_cos(), shift.det_sin());
        let x2 = [c * xu[0] - s * yu[0], c * xu[1] - s * yu[1]];
        let y2 = [s * xu[0] + c * yu[0], s * xu[1] + c * yu[1]];
        Ok((Point2::new(x2[0], x2[1]), Point2::new(y2[0], y2[1])))
    };
    Ok(match c {
        x::Pcurve::Line { origin, direction } => {
            let d = [direction[0] / scale, direction[1] / scale];
            let o = [origin[0] - d[0] * shift, origin[1] - d[1] * shift];
            PcurveGeometry::Line(LinePcurve::try_new(Point2::new(o[0], o[1]), Point2::new(d[0], d[1])).map_err(str::to_string)?)
        }
        x::Pcurve::Circle { centre, x: xv, radius, sense: s } => {
            let (xa, ya) = conic_axes(*xv, *s)?;
            PcurveGeometry::Circle(CirclePcurve::try_new(Point2::new(centre[0], centre[1]), xa, ya, *radius).map_err(str::to_string)?)
        }
        x::Pcurve::Ellipse { centre, x: xv, major, minor, sense: s } => {
            let (xa, ya) = conic_axes(*xv, *s)?;
            PcurveGeometry::Ellipse(EllipsePcurve::try_new(Point2::new(centre[0], centre[1]), xa, ya, *major, *minor).map_err(str::to_string)?)
        }
        x::Pcurve::Nurbs(n) => {
            let poles = match &n.weights {
                None => PcurveNurbsPoles::Polynomial { points: n.points.iter().map(|p| Point2::new(p[0], p[1])).collect() },
                Some(ws) => {
                    if ws.len() != n.points.len() {
                        return Err("a NURBS pcurve with as many weights as points".into());
                    }
                    let points = n
                        .points
                        .iter()
                        .zip(ws)
                        .map(|(p, w)| Ok(WeightedPole2 { point: Point2::new(p[0], p[1]), weight: weight(*w)? }))
                        .collect::<W<Vec<_>>>()?;
                    PcurveNurbsPoles::Rational { points }
                }
            };
            let knots: Vec<f64> = n.knots.iter().map(|t| param.apply(*t)).collect();
            PcurveGeometry::Nurbs { nurbs: PcurveNurbs::new(n.degree, knots, poles, false).map_err(|e| e.to_string())? }
        }
        x::Pcurve::NurbsWeighted(_) => return Err("a pcurve form that scx's writer does not write".into()),
    })
}
