//! A body's record written into the neutral model.
//!
//! The geometry goes through the STEP writer's own mapping
//! ([`solidcore_step::write::topology::surface`], [`solidcore_step::write::topology::curve`]):
//! the model's carriers are STEP's, so a plane is on an orthonormal frame, a cone that narrows
//! along its axis is turned over, a revolution carries its placement in its profile and axis.
//!
//! Sides: the record keeps a face's loops about the natural normal of the surface its (u, v) are
//! on, and says per shell which side is used. A model face is that side: its sense compares it
//! with its carrier's normal, and its loops run counter-clockwise about it, so on the other side of
//! the natural normal the record's loops are written reversed with each coedge's sense turned.

use std::collections::{HashMap, HashSet};

use solidcore_record::brep::blend::BlendDefinition;
use solidcore_record::brep::{Brep, Curve, Curve2, Edge, Face, Loop, Region, Shell, Surface};
use solidcore_step::geom;
use solidcore_step::write::topology::{
    Layout, Map, as_form, curve as step_curve, layout, outer_loop, pcurve as step_pcurve, surface as step_surface,
};
use solidcraft_kernel_api::neutral as model;
use solidcraft_kernel_api::{DefinitionKind, Item, NeutralBody, NotKept, NotKeptReason};
use solidcraft_kernel_services::brep::eval::{CurveEval, SurfaceEval};

use super::define::{Made, defined};
use super::rebuild::as_written;
use super::{P3, along, cross, dot, sub, unit};
use crate::body::Body;
use crate::{KernelError, Result};

/// How far from square to a plane, and from it, a conic's frame may stand and its image in the
/// plane's chart still be stated as a circle or an ellipse.
const ON_PLANE: f64 = 1e-9;

fn refused(what: impl std::fmt::Display) -> KernelError {
    KernelError::Failed(format!("writing the neutral model: {what}"))
}

/// The refusals of the STEP writer's helpers, said of the model.
fn plain(what: String) -> KernelError {
    refused(what.replace("not supported yet: STEP export of ", "no form for "))
}

/// `body` in the neutral model, its faces and edges by their record indices.
pub fn to_neutral(body: &Body) -> Result<NeutralBody> {
    if body.is_mesh() {
        return Err(refused("a mesh body has no faces on surfaces"));
    }
    record_to_neutral(body.record(), body.unchecked_faces().into_iter().collect())
}

/// The record `b` in the neutral model, its faces and edges by their indices, with no body made of
/// it. `unproved`: the faces built without proving their nets.
pub(crate) fn record_to_neutral(b: &Brep, unproved: HashSet<usize>) -> Result<NeutralBody> {
    let mut w = Writer {
        b,
        model: model::Model {
            units: model::LengthUnit::Millimetre,
            tolerance: Some(b.tolerance),
            description: Vec::new(),
            bodies: Vec::new(),
            regions: Vec::new(),
            shells: Vec::new(),
            faces: Vec::new(),
            loops: Vec::new(),
            coedges: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
            curves: Vec::new(),
            surfaces: Vec::new(),
            sources: Vec::new(),
        },
        vertices: vec![false; b.vertices.len()],
        edges: vec![None; b.edges.len()],
        faces: vec![false; b.faces.len()],
        unproved,
        not_kept: Vec::new(),
    };
    let layout = faces_layout(b)?;
    // A wire or point in a solid's material goes with the solid; any other is a body of its own.
    let faceless = |s: &u32| matches!(b.shells.get(*s as usize), Some(Shell::Wire { .. } | Shell::Vertex { .. }));
    let material: HashMap<u32, &Region> = b.regions.iter().skip(1).filter(|r| !r.void).filter_map(|r| Some((*r.shells.first()?, r))).collect();
    let mut inside = HashSet::new();
    for solid in &layout.solids {
        let within: Vec<u32> = material.get(&solid.outer).into_iter().flat_map(|r| &r.shells).copied().filter(faceless).collect();
        let shells: Vec<u32> = std::iter::once(solid.outer).chain(solid.voids.iter().copied()).chain(within.iter().copied()).collect();
        inside.extend(within);
        w.body(model::BodyKind::Solid, &shells)?;
    }
    let sheets: Vec<u32> = layout.sheets.iter().chain(&layout.closed_sheets).copied().collect();
    if !sheets.is_empty() {
        w.body(model::BodyKind::Sheet, &sheets)?;
    }
    let (mut wires, mut points) = (Vec::new(), Vec::new());
    for (s, shell) in (0_u32..).zip(&b.shells).filter(|(s, _)| !inside.contains(s)) {
        match shell {
            Shell::Faces { .. } => {}
            Shell::Wire { .. } => wires.push(s),
            Shell::Vertex { .. } => points.push(s),
        }
    }
    for (kind, shells) in [(model::BodyKind::Wire, wires), (model::BodyKind::General, points)] {
        if !shells.is_empty() {
            w.body(kind, &shells)?;
        }
    }
    if let Some(f) = w.faces.iter().position(|written| !written) {
        return Err(refused(format!("face {f} is in no solid and no sheet")));
    }
    if let Some(e) = w.edges.iter().position(Option::is_none) {
        return Err(refused(format!("edge {e} bounds no face and is in no shell")));
    }
    w.not_kept.sort_by_key(|n| n.item);
    Ok(NeutralBody {
        model: w.model,
        faces: (0..b.faces.len()).map(|f| (f as u64, face_id(f))).collect(),
        edges: (0..b.edges.len()).map(|e| (e as u64, edge_id(e))).collect(),
        not_kept: w.not_kept,
    })
}

/// The record's solids and sheets, by its own shell indices. The STEP writer's layout refuses a
/// record with wire and vertex shells, so it is asked about the face shells alone.
fn faces_layout(b: &Brep) -> Result<Layout> {
    let kept: Vec<u32> = (0_u32..).zip(&b.shells).filter(|(_, s)| matches!(s, Shell::Faces { .. })).map(|(i, _)| i).collect();
    if kept.len() == b.shells.len() {
        return layout(b).map_err(plain);
    }
    let now: HashMap<u32, u32> = kept.iter().copied().zip(0..).collect();
    let faces = Brep {
        version: b.version,
        tolerance: b.tolerance,
        regions: b.regions.iter().map(|r| Region { shells: r.shells.iter().filter_map(|s| now.get(s).copied()).collect(), void: r.void }).collect(),
        shells: kept.iter().filter_map(|&s| b.shells.get(s as usize).cloned()).collect(),
        faces: Vec::new(),
        edges: Vec::new(),
        vertices: Vec::new(),
    };
    let mut layout = layout(&faces).map_err(plain)?;
    let solids = layout.solids.iter_mut().flat_map(|s| std::iter::once(&mut s.outer).chain(&mut s.voids));
    for s in solids.chain(&mut layout.sheets).chain(&mut layout.closed_sheets) {
        *s = *slot(&kept, *s, "shell")?;
    }
    Ok(layout)
}

fn face_id(f: usize) -> String {
    format!("f{f}")
}

fn edge_id(e: usize) -> String {
    format!("e{e}")
}

/// What a face held by its definition is, and how far its net may stand from that definition
/// where the record states it: the one place that recognises a face held by its definition.
/// [`super::define`] states each as the model has it, or says why it can't be.
pub(super) fn definition(surface: &Surface) -> Option<(DefinitionKind, f64)> {
    match surface {
        Surface::Blend { definition } => Some(match definition.as_ref() {
            BlendDefinition::Procedural(d) => (DefinitionKind::Blend, d.bound),
            // Its net is its definition exactly.
            BlendDefinition::ExactRound(_) => (DefinitionKind::Blend, 0.0),
            BlendDefinition::Offset(o) => (DefinitionKind::Offset, o.bound),
            BlendDefinition::BlendOffset(o) => (DefinitionKind::BlendOffset, o.net_bound),
        }),
        Surface::Sweep { definition } => Some((DefinitionKind::ScrewWall, definition.bound)),
        // Its net is the ball exactly.
        Surface::BallPatch { .. } => Some((DefinitionKind::BallPatch, 0.0)),
        _ => None,
    }
}

/// A record parameter as the model curve's: `scale t + shift`.
#[derive(Clone, Copy, Debug)]
struct Affine {
    scale: f64,
    shift: f64,
}

impl Affine {
    const SAME: Affine = Affine { scale: 1.0, shift: 0.0 };

    fn at(self, t: f64) -> f64 {
        self.scale * t + self.shift
    }
}

/// How an edge's uses state their pcurves.
#[derive(Clone, Debug)]
enum Along {
    /// The record's pcurves, on the model curve's parameter through this map.
    Record(Affine),
    /// The edge is on a conic by its angle, and the record's pcurves are on its NURBS form's
    /// parameter, no affine map of the angle.
    Conic(model::CurveCarrier),
    /// The edge is on a line held on a NURBS form whose parameter need not be the line's length.
    Held,
}

/// A face's carrier as written.
struct Carrier {
    surface: geom::Surface,
    /// The record's natural normal is the carrier's.
    keeps: bool,
    /// The record's (u, v) as the carrier's, where the pcurves are on it.
    chart: Option<Map>,
    /// What the surface is, beside its net.
    defined: Option<model::Defined>,
}

struct Writer<'b> {
    b: &'b Brep,
    model: model::Model,
    vertices: Vec<bool>,
    edges: Vec<Option<Along>>,
    faces: Vec<bool>,
    /// The faces the kernel built without proving their nets.
    unproved: HashSet<usize>,
    not_kept: Vec<NotKept>,
}

fn slot<'a, T>(items: &'a [T], i: u32, what: &str) -> Result<&'a T> {
    items.get(i as usize).ok_or_else(|| refused(format!("no {what} {i}")))
}

impl Writer<'_> {
    fn lost(&mut self, item: Item, kind: DefinitionKind, reason: NotKeptReason) {
        self.not_kept.push(NotKept { item, kind, reason });
    }

    /// A body of one region bounded by record shells `shells`, a solid's outer one first.
    fn body(&mut self, kind: model::BodyKind, shells: &[u32]) -> Result<()> {
        let k = self.model.bodies.len();
        let (body, region) = (format!("b{k}"), format!("r{k}"));
        for &s in shells {
            self.shell(s, &region)?;
        }
        self.model.regions.push(model::Region { id: region.clone(), body: body.clone(), shells: shells.iter().map(|s| format!("sh{s}")).collect() });
        self.model.bodies.push(model::Body { id: body, name: None, kind, regions: vec![region], placement: None });
        Ok(())
    }

    fn shell(&mut self, s: u32, region: &str) -> Result<()> {
        let b = self.b;
        let (faces, wires, free) = match slot(&b.shells, s, "shell")? {
            Shell::Faces { faces, wires } => (faces.as_slice(), wires.as_slice(), None),
            Shell::Wire { edges } => (&[][..], edges.as_slice(), None),
            Shell::Vertex { vertex } => (&[][..], &[][..], Some(*vertex)),
        };
        let id = format!("sh{s}");
        for f in faces {
            self.face(f.face, f.forward, &id)?;
        }
        for &e in wires {
            self.edge(e)?;
        }
        let free_vertices = free.map(|v| self.vertex(v)).transpose()?.into_iter().collect();
        self.model.shells.push(model::Shell {
            id,
            region: region.to_owned(),
            faces: faces.iter().map(|f| face_id(f.face as usize)).collect(),
            wire_edges: wires.iter().map(|&e| edge_id(e as usize)).collect(),
            free_vertices,
        });
        Ok(())
    }

    /// Face `f` as shell `shell` uses it: `side` where its normal there is its natural one.
    fn face(&mut self, f: u32, side: bool, shell: &str) -> Result<()> {
        let b = self.b;
        let face = slot(&b.faces, f, "face")?;
        match self.faces.get_mut(f as usize) {
            Some(written) if !*written => *written = true,
            _ => return Err(refused(format!("face {f} is used on both its sides, and a model face belongs to one shell"))),
        }
        let carrier = self.carrier(f, face)?;
        let id = face_id(f as usize);
        let surface = format!("s{f}");
        let mut loops = Vec::with_capacity(face.loops.len());
        for (l, bound) in face.loops.iter().enumerate() {
            let loop_id = format!("l{f}.{l}");
            let boundary = match bound {
                Loop::Vertex { vertex } => model::Boundary::Vertex(self.vertex(*vertex)?),
                Loop::Edges { edges } => {
                    let mut ring = Vec::with_capacity(edges.len());
                    for (k, u) in edges.iter().enumerate() {
                        self.edge(u.edge)?;
                        let coedge = format!("c{f}.{l}.{k}");
                        let pcurve = self.pcurve(u, &carrier).map_err(|e| refused(format!("face {f}, loop {l}, use {k}: {e}")))?;
                        self.model.coedges.push(model::Coedge {
                            id: coedge.clone(),
                            owner_loop: loop_id.clone(),
                            edge: edge_id(u.edge as usize),
                            sense: sense(u.forward == side),
                            pcurve,
                        });
                        ring.push(coedge);
                    }
                    if !side {
                        ring.reverse();
                    }
                    model::Boundary::Ring(ring)
                }
            };
            self.model.loops.push(model::Loop { id: loop_id.clone(), face: id.clone(), boundary });
            loops.push(loop_id);
        }
        let loops = match outer_loop(b, face) {
            Some(o) if o < loops.len() => {
                let outer = loops.remove(o);
                model::FaceLoops::Classified { outer, inner: loops }
            }
            _ => model::FaceLoops::Unspecified(loops),
        };
        let carried = match carrier.defined {
            Some(defined) => model::SurfaceCarrier::Defined(Box::new(defined)),
            None => self.surface_carrier(f, carrier.surface)?,
        };
        self.model.surfaces.push(model::Surface { id: surface.clone(), carrier: carried });
        let bound = definition(&face.surface).map_or(0.0, |(_, bound)| bound);
        self.model.faces.push(model::Face {
            id,
            shell: shell.to_owned(),
            surface,
            sense: sense(side == carrier.keeps),
            loops,
            tolerance: (bound > b.tolerance).then_some(bound),
        });
        Ok(())
    }

    /// The surface face `f` is written on. A face held by a definition is on its net with the
    /// definition beside it. One whose definition or surface can't be stated, or its side not
    /// told, is on its net alone, and listed as not kept.
    fn carrier(&mut self, f: u32, face: &Face) -> Result<Carrier> {
        let item = Item::Face(u64::from(f));
        let tolerance = self.b.tolerance;
        let of = |e: KernelError| refused(format!("face {f}: {e}"));
        let net = |kind, reason, w: &mut Self| -> Result<Carrier> {
            w.lost(item, kind, reason);
            let (surface, map) = step_surface(face.parameters(), tolerance).map_err(plain).map_err(of)?;
            Ok(Carrier { surface, keeps: map.keeps_normal(), chart: Some(map), defined: None })
        };
        if let Some((kind, _)) = definition(&face.surface) {
            let mut made = Made::default();
            let unproved = self.unproved.contains(&(f as usize));
            let stated = face.nurbs.as_deref().ok_or_else(|| "it has no net".to_owned());
            let whole = match stated {
                Ok(net) => as_written(&face.surface, net)?.map(|long| (long, net)),
                Err(why) => Err(why),
            };
            let stated = whole.and_then(|(long, net)| defined(&format!("d{f}"), long.as_ref().unwrap_or(&face.surface), net, unproved, &mut made));
            return match stated {
                Err(why) => net(kind, NotKeptReason::Other(why), self),
                Ok(defined) => {
                    if let Some(why) = made.lost {
                        self.lost(item, kind, NotKeptReason::Other(why));
                    }
                    self.model.surfaces.append(&mut made.surfaces);
                    self.model.curves.append(&mut made.curves);
                    let (surface, map) = step_surface(face.parameters(), tolerance).map_err(plain).map_err(of)?;
                    Ok(Carrier { surface, keeps: map.keeps_normal(), chart: Some(map), defined: Some(defined) })
                }
            };
        }
        let Some(form) = &face.nurbs else {
            let (surface, map) = step_surface(&face.surface, tolerance).map_err(plain).map_err(of)?;
            return Ok(Carrier { surface, keeps: map.keeps_normal(), chart: Some(map), defined: None });
        };
        // STEP keeps a revolution on its net too, since its angles need not be the net's parameters nor
        // its normal the net's. Here it has no pcurves, and its side is told below.
        if !matches!(face.surface, Surface::PlacedRevolution { .. }) && as_form(face, tolerance) {
            return net(DefinitionKind::Torus, NotKeptReason::Other("its tube reaches its axis, and it is held as a net".into()), self);
        }
        let kind = match face.surface {
            Surface::PlacedRevolution { .. } => Some(DefinitionKind::Revolution),
            _ => None,
        };
        let (surface, map) = match (step_surface(&face.surface, tolerance), kind) {
            (Ok(made), _) => made,
            (Err(e), Some(kind)) => {
                return net(kind, NotKeptReason::Other(e.replace("not supported yet: STEP export of ", "the model has no form for ")), self);
            }
            (Err(e), None) => return Err(of(plain(e))),
        };
        // The record's side is about the form's normal; the carrier's is the named surface's.
        let keeps = match &surface {
            geom::Surface::Revolution { axis, .. } => revolution_keeps(&face.surface, form, face.domain, axis),
            _ => solidcore_ops::label::form_turns(face).map(|turns| turns != map.keeps_normal()),
        };
        match (keeps, kind) {
            (Some(keeps), _) => Ok(Carrier { surface, keeps, chart: None, defined: None }),
            (None, Some(kind)) => net(kind, NotKeptReason::Other("which side of it the face is on could not be told".into()), self),
            (None, None) => Err(refused(format!("face {f}: which side of its surface it is on could not be told"))),
        }
    }

    fn surface_carrier(&mut self, f: u32, surface: geom::Surface) -> Result<model::SurfaceCarrier> {
        use model::SurfaceCarrier as To;
        Ok(match surface {
            geom::Surface::Plane { position } => To::Plane { frame: frame(&position) },
            geom::Surface::Cylinder { position, radius } => To::Cylinder { frame: frame(&position), radius },
            geom::Surface::Cone { position, radius, semi_angle } => To::Cone { frame: frame(&position), radius, half_angle: semi_angle },
            geom::Surface::Sphere { position, radius } => To::Sphere { frame: frame(&position), radius },
            geom::Surface::Torus { position, major_radius, minor_radius } => {
                To::Torus { frame: frame(&position), major: major_radius, minor: minor_radius }
            }
            geom::Surface::BSpline(s) => To::Nurbs(model::NurbsSurface {
                u_degree: degree(s.u_degree)?,
                v_degree: degree(s.v_degree)?,
                u_knots: full(&s.u_knots, &s.u_multiplicities),
                v_knots: full(&s.v_knots, &s.v_multiplicities),
                points: s.points,
                weights: s.weights,
                u_periodic: false,
                v_periodic: false,
            }),
            geom::Surface::Revolution { profile, axis } => {
                let id = format!("p{f}");
                let (carrier, _) = curve_carrier(&profile)?;
                self.model.curves.push(model::Curve { id: id.clone(), carrier });
                To::Revolution { profile: id, origin: axis.origin, axis: axis.direction }
            }
            _ => return Err(refused(format!("face {f}: a surface of a kind the record does not hold"))),
        })
    }

    fn vertex(&mut self, v: u32) -> Result<String> {
        let id = format!("v{v}");
        let vertex = slot(&self.b.vertices, v, "vertex")?;
        if let Some(written) = self.vertices.get_mut(v as usize)
            && !*written
        {
            *written = true;
            self.model.vertices.push(model::Vertex { id: id.clone(), point: vertex.point, tolerance: Some(vertex.tolerance) });
        }
        Ok(id)
    }

    fn edge(&mut self, e: u32) -> Result<()> {
        if self.edges.get(e as usize).is_some_and(Option::is_some) {
            return Ok(());
        }
        let edge = slot(&self.b.edges, e, "edge")?;
        let (start, end) = (self.vertex(edge.vertices[0])?, self.vertex(edge.vertices[1])?);
        let of = |m: KernelError| refused(format!("edge {e}: {m}"));
        let (carrier, interval, along, fit) = self.edge_curve(e, edge).map_err(of)?;
        let curve = format!("k{e}");
        self.model.curves.push(model::Curve { id: curve.clone(), carrier });
        self.model.edges.push(model::Edge {
            id: edge_id(e as usize),
            carrier: model::EdgeCarrier::Bounded { curve, interval },
            start,
            end,
            tolerance: Some(edge.tolerance.max(fit)),
        });
        if let Some(slot) = self.edges.get_mut(e as usize) {
            *slot = Some(along);
        }
        Ok(())
    }

    /// Edge `e`'s curve, its interval on it from its start vertex to its end, how its pcurves are
    /// stated, and how far the curve may stand from the one it is a fit of.
    fn edge_curve(&mut self, e: u32, edge: &Edge) -> Result<(model::CurveCarrier, [f64; 2], Along, f64)> {
        let item = Item::Edge(u64::from(e));
        let tolerance = self.b.tolerance;
        let on = |c: &Curve| -> Result<(model::CurveCarrier, [f64; 2], Along)> {
            let (carrier, mut map) = curve_carrier(&step_curve(c, tolerance).map_err(plain)?)?;
            map.shift += quarter(c);
            Ok((carrier, edge.interval.map(|t| map.at(t)), Along::Record(map)))
        };
        let (curve, fit) = match (&edge.curve, edge.nurbs.as_deref()) {
            (Curve::Circle { .. } | Curve::Ellipse { .. }, Some(form)) => {
                // The interval is on the form; the conic's own is its angle.
                let Some(angles) = solidcore_ops::label::edge_curve_interval(edge) else {
                    self.lost(
                        item,
                        DefinitionKind::Conic,
                        NotKeptReason::Other("its angles could not be worked out, and it is written as its NURBS".into()),
                    );
                    let (carrier, interval, along) = on(form)?;
                    return Ok((carrier, interval, along, 0.0));
                };
                let (carrier, _) = curve_carrier(&step_curve(&edge.curve, tolerance).map_err(plain)?)?;
                let shift = quarter(&edge.curve);
                self.lost(item, DefinitionKind::Conic, NotKeptReason::FormParameters);
                return Ok((carrier.clone(), angles.map(|t| t + shift), Along::Conic(carrier), 0.0));
            }
            (Curve::SurfaceIntersection { leader, tolerance: fit, .. }, form) => {
                self.lost(item, DefinitionKind::IntersectionCurve, NotKeptReason::NotCarried);
                (form.unwrap_or(leader), *fit)
            }
            (Curve::Polyline { .. }, Some(form)) => {
                self.lost(item, DefinitionKind::Polyline, NotKeptReason::Other("it is held on its NURBS".into()));
                (form, 0.0)
            }
            (Curve::Line { start, end }, Some(_)) => {
                let (carrier, interval) = self.line_between(*start, *end, edge.vertices)?;
                self.lost(item, DefinitionKind::Line, NotKeptReason::FormParameters);
                return Ok((carrier, interval, Along::Held, 0.0));
            }
            // A spline's form is that same spline.
            (_, Some(form)) => (form, 0.0),
            (curve, None) => (curve, 0.0),
        };
        let (carrier, interval, along) = on(curve)?;
        Ok((carrier, interval, along, fit))
    }

    /// The line through `start` and `end`, running from the first of `vertices` to the second, and
    /// their places on it.
    fn line_between(&self, start: P3, end: P3, vertices: [u32; 2]) -> Result<(model::CurveCarrier, [f64; 2])> {
        let d = unit(sub(end, start)).ok_or_else(|| refused("a line of no length"))?;
        let from = slot(&self.b.vertices, vertices[0], "vertex")?.point;
        let to = slot(&self.b.vertices, vertices[1], "vertex")?.point;
        let d = if dot(sub(to, from), d) < 0.0 { d.map(|x| -x) } else { d };
        Ok((model::CurveCarrier::Line { origin: start, direction: d }, [dot(sub(from, start), d), dot(sub(to, start), d)]))
    }

    /// The pcurve of a use in its face's carrier's chart, over the edge's model parameter, where
    /// the model's chart is the record's up to an affine map: a plane or a NURBS surface.
    fn pcurve(&self, u: &solidcore_record::brep::OrientedEdge, on: &Carrier) -> Result<Option<model::Pcurve>> {
        let Some(map) = on.chart else { return Ok(None) };
        if !matches!(on.surface, geom::Surface::Plane { .. } | geom::Surface::BSpline(_)) {
            return Ok(None);
        }
        match self.edges.get(u.edge as usize).and_then(Option::as_ref) {
            Some(Along::Record(param)) if matches!(on.surface, geom::Surface::BSpline(_)) => net_pcurve(&u.pcurve, *param).map(Some),
            Some(Along::Record(param)) => {
                let geom::Curve::BSpline(c) = step_pcurve(&u.pcurve, map).map_err(plain)? else {
                    return Err(refused("a pcurve that is no spline"));
                };
                Ok(Some(model::Pcurve::Nurbs(model::NurbsPcurve {
                    degree: degree(c.degree)?,
                    knots: full(&c.knots, &c.multiplicities).into_iter().map(|t| param.at(t)).collect(),
                    points: c.points.iter().map(|p| [p[0], p[1]]).collect(),
                    weights: c.weights,
                })))
            }
            Some(Along::Conic(conic)) => Ok(match &on.surface {
                geom::Surface::Plane { position } => conic_on_plane(conic, &frame(position)),
                _ => None,
            }),
            Some(Along::Held) => Ok(None),
            None => Err(refused("a use of an edge not written")),
        }
    }
}

/// A pcurve on a net, whose chart is the record's own: its control points as the record holds
/// them, its parameter through `param`.
fn net_pcurve(c: &Curve2, param: Affine) -> Result<model::Pcurve> {
    let of = |knots: &[f64], points: Vec<[f64; 2]>, weights| -> Result<model::NurbsPcurve> {
        let degree = knots.len().checked_sub(points.len() + 1).ok_or_else(|| refused("a pcurve whose knots do not fit its points"))?;
        Ok(model::NurbsPcurve { degree: self::degree(degree)?, knots: knots.iter().map(|t| param.at(*t)).collect(), points, weights })
    };
    Ok(match c {
        Curve2::Spline { knots, points } => model::Pcurve::Nurbs(of(knots, points.clone(), None)?),
        Curve2::RationalSpline { knots, homogeneous } => {
            let points = homogeneous.iter().map(|h| [h[0], h[1]]).collect();
            model::Pcurve::NurbsWeighted(of(knots, points, Some(homogeneous.iter().map(|h| h[2]).collect()))?)
        }
    })
}

fn sense(forward: bool) -> model::Sense {
    if forward { model::Sense::Forward } else { model::Sense::Reversed }
}

fn degree(d: usize) -> Result<u32> {
    u32::try_from(d).map_err(|_| refused("a spline's degree"))
}

/// Distinct knots with their multiplicities as a full knot vector.
fn full(knots: &[f64], multiplicities: &[usize]) -> Vec<f64> {
    knots.iter().zip(multiplicities).flat_map(|(k, m)| std::iter::repeat_n(*k, *m)).collect()
}

fn frame(p: &geom::Placement) -> model::Frame {
    model::Frame { origin: p.origin, axis: p.axis, x: p.ref_direction }
}

/// The turn of an ellipse's parameter as written: its major axis is along x in the model, so one
/// whose longer radius is along y is turned a quarter back.
fn quarter(c: &Curve) -> f64 {
    match c {
        Curve::Ellipse { radii: [a, b], .. } if a < b => -std::f64::consts::FRAC_PI_2,
        _ => 0.0,
    }
}

/// A STEP curve as the model's, and its parameter as the model's (a line's is its length there).
fn curve_carrier(c: &geom::Curve) -> Result<(model::CurveCarrier, Affine)> {
    use model::CurveCarrier as To;
    Ok(match c {
        geom::Curve::Line { origin, direction, magnitude } => {
            (To::Line { origin: *origin, direction: *direction }, Affine { scale: *magnitude, shift: 0.0 })
        }
        geom::Curve::Circle { position, radius } => (To::Circle { frame: frame(position), radius: *radius }, Affine::SAME),
        geom::Curve::Ellipse { position, semi_axis_1, semi_axis_2 } => {
            (To::Ellipse { frame: frame(position), major: *semi_axis_1, minor: *semi_axis_2 }, Affine::SAME)
        }
        geom::Curve::Polyline(points) => (To::Polyline { points: points.clone() }, Affine::SAME),
        geom::Curve::BSpline(c) => (
            To::Nurbs(model::NurbsCurve {
                degree: degree(c.degree)?,
                knots: full(&c.knots, &c.multiplicities),
                points: c.points.clone(),
                weights: c.weights.clone(),
                periodic: false,
            }),
            Affine::SAME,
        ),
        _ => return Err(refused("a curve of a kind the record does not hold")),
    })
}

/// A circle or ellipse lying in the plane of `plane` in that plane's chart, on its angle; `None`
/// where it does not lie in it.
fn conic_on_plane(conic: &model::CurveCarrier, plane: &model::Frame) -> Option<model::Pcurve> {
    let y = cross(plane.axis, plane.x);
    let flat = |d: P3| [dot(d, plane.x), dot(d, y)];
    let (f, radii) = match conic {
        model::CurveCarrier::Circle { frame, radius } => (frame, [*radius, *radius]),
        model::CurveCarrier::Ellipse { frame, major, minor } => (frame, [*major, *minor]),
        _ => return None,
    };
    let from = sub(f.origin, plane.origin);
    let square = dot(f.axis, plane.axis);
    let size = 1.0 + dot(from, from).sqrt() + radii[0];
    if (square.abs() - 1.0).abs() > ON_PLANE || dot(from, plane.axis).abs() > ON_PLANE * size {
        return None;
    }
    let (centre, x, sense) = (flat(from), flat(f.x), sense(square > 0.0));
    Some(match conic {
        model::CurveCarrier::Circle { radius, .. } => model::Pcurve::Circle { centre, x, radius: *radius, sense },
        _ => model::Pcurve::Ellipse { centre, x, major: radii[0], minor: radii[1], sense },
    })
}

/// Whether the normal of a revolution's NURBS form (the record's natural one) is the model
/// revolution's, ∂angle × ∂profile about `axis`: the two compared at a point of the face, the
/// profile's tangent taken at the form's own profile parameter. `None` where they can't be: the
/// form is not on the profile's parameter, or every point tried is on the axis.
fn revolution_keeps(label: &Surface, form: &Surface, [u, v]: [[f64; 2]; 2], axis: &geom::Axis1) -> Option<bool> {
    let Surface::PlacedRevolution { profile, matrix, forward, .. } = label else { return None };
    let (form, profile) = (SurfaceEval::new(form).ok()?, CurveEval::new(profile).ok()?);
    let k = unit(axis.direction)?;
    let [c0, c1, c2, c3] = matrix;
    let linear = |p: P3| [0, 1, 2].map(|i| c0[i] * p[0] + c1[i] * p[1] + c2[i] * p[2]);
    let cylindrical = |p: P3| {
        let d = sub(p, axis.origin);
        let height = dot(d, k);
        let out = along(d, k, -height);
        (out, dot(out, out).sqrt(), height)
    };
    [0.5, 0.3, 0.7, 0.1, 0.9].into_iter().find_map(|f| {
        let at = [u[0] + f * (u[1] - u[0]), v[0] + f * (v[1] - v[0])];
        let (p, su, sv) = form.derivs(at[0], at[1])?;
        let (q, t) = profile.derivs(if *forward { at[0] } else { at[1] })?;
        let (p, normal) = ([p.x, p.y, p.z], cross([su.x, su.y, su.z], [sv.x, sv.y, sv.z]));
        let q = along(linear([q.x, q.y, q.z]), [c3[0], c3[1], c3[2]], 1.0);
        let t = linear([t.x, t.y, t.z]);
        let ((out_p, r_p, h_p), (out_q, r_q, h_q)) = (cylindrical(p), cylindrical(q));
        let size = 1.0 + r_p + h_p.abs();
        if (r_p - r_q).abs() > 1e-9 * size || (h_p - h_q).abs() > 1e-9 * size {
            return None;
        }
        // The profile's tangent, outward and up, carried round the axis to the form's point.
        let (e_p, e_q) = (unit(out_p)?, unit(out_q)?);
        let tangent = along(e_p.map(|x| x * dot(t, e_q)), k, dot(t, k));
        let side = dot(normal, cross(cross(k, e_p), tangent));
        (side.is_finite() && side != 0.0).then_some(side > 0.0)
    })
}
