//! Temporary, for tangency-labs/solidcraft#37090: a log of what each step of a Boolean decides,
//! off until a test calls [`start`]. It changes no decision, and goes with the fix.

use std::collections::BTreeMap;
use std::sync::Mutex;

use super::topology_intersector::p1::FaceIntersection;
use crate::intersect::curve_class::p1::{CurveClassification, CurveInterval};
use crate::intersect::point_class::{ClassGeometry, ClassObject, PointClassification};
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::surface::surface::p2::{Surface, SurfaceKind};
use crate::topology::proto_topology::{ProtoTopologyManager, ProtoVertexId};
use crate::topology::{edge, vertex, Brep, FaceId, VertexId};
use crate::EntityRef;

/// The lines so far, and those last listed under each key ([`changed`]).
type Log = (Vec<String>, BTreeMap<&'static str, Vec<String>>);

static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// Starts an empty log.
pub fn start() {
    if let Ok(mut log) = LOG.lock() {
        *log = Some(Log::default());
    }
}

/// Stops the log and gives its lines.
pub fn take() -> Vec<String> {
    let log = LOG.lock().ok().and_then(|mut log| log.take());
    log.unwrap_or_default().0
}

/// Adds a line.
pub(crate) fn note(line: impl FnOnce() -> String) {
    if let Ok(mut log) = LOG.lock() {
        if let Some(log) = log.as_mut() {
            log.0.push(line());
        }
    }
}

/// Adds what differs in the list `key` since it was last given: `-` gone, `+` new.
fn changed(stage: &str, key: &'static str, lines: impl FnOnce() -> Vec<String>) {
    if let Ok(mut log) = LOG.lock() {
        if let Some((text, last)) = log.as_mut() {
            let (old, new) = (last.remove(key).unwrap_or_default(), lines());
            text.push(format!("== {stage}"));
            let gone = old.iter().filter(|l| !new.contains(l));
            text.extend(gone.map(|l| format!("- {l}")));
            let added = new.iter().filter(|l| !old.contains(l));
            text.extend(added.map(|l| format!("+ {l}")));
            last.insert(key, new);
        }
    }
}

fn at(p: Point3) -> String {
    format!("({:.8} {:.8} {:.8})", p.x, p.y, p.z)
}

/// A face, edge, or vertex by its letter and index, as [`body`] lists it.
pub(crate) fn name<O: ClassObject>(g: &impl ClassGeometry<O>, o: Option<O>) -> String {
    match o.and_then(|o| g.topology_entity(o)) {
        Some((_, EntityRef::Face(f))) => format!("f{}", f.index()),
        Some((_, EntityRef::Edge(e))) => format!("e{}", e.index()),
        Some((_, EntityRef::Vertex(v))) => format!("v{}", v.index()),
        _ => "?".into(),
    }
}

/// A curve interval: its range and end points, then its start, middle, and end on each face.
pub(crate) fn interval<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    curve: &CurveClassification<O>,
    [i1, i2]: [&CurveInterval<O>; 2],
) -> String {
    let point = |t: f64| {
        let curve = curve.curve().and_then(|c| g.curve(c));
        let p = curve.and_then(|c| c.evaluate_point(k, t).ok());
        p.map_or_else(|| "?".into(), at)
    };
    let class = |pc: &PointClassification<O>| {
        let kind = pc.point_class();
        format!("{kind:?} {}@{:.6}", name(g, pc.object()), pc.t_param())
    };
    let side = |i: &CurveInterval<O>| [&i.start, &i.mid, &i.end].map(class).join(", ");
    let (t0, t1) = (i1.min(), i1.max());
    let (p0, p1, s1, s2) = (point(t0), point(t1), side(i1), side(i2));
    format!("[{t0:.9} {t1:.9}] {p0} to {p1} | {s1} | {s2}")
}

/// Every interval and single point of the face pairs (`*`: a coincident pair).
pub(crate) fn pairs<O: ClassObject>(
    stage: &str,
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    all: &[(O, O, bool, FaceIntersection<O>, Vec<Point3>)],
) {
    changed(stage, "pairs", || {
        let mut lines = Vec::new();
        for (f1, f2, coincident, fi, points) in all {
            let star = if *coincident { "*" } else { "" };
            let pair = format!("{}/{}{star}", name(g, Some(*f1)), name(g, Some(*f2)));
            for (ci, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
                for l in 0..c1.size().min(c2.size()) {
                    if let (Ok(i1), Ok(i2)) = (c1.at(l), c2.at(l)) {
                        lines.push(format!("{pair} c{ci} {}", interval(k, g, c1, [i1, i2])));
                    }
                }
            }
            lines.extend(points.iter().map(|p| format!("{pair} point {}", at(*p))));
        }
        lines
    });
}

/// Every proto vertex with the regions of its points, and every proto edge.
pub(crate) fn proto<O: ClassObject>(
    stage: &str,
    g: &impl ClassGeometry<O>,
    mgr: &ProtoTopologyManager<O>,
) {
    let both = |a: Option<O>, b: Option<O>| format!("{}/{}", name(g, a), name(g, b));
    let end = |v: Option<ProtoVertexId>| v.map_or(-1, |v| i64::from(v.index()));
    changed(stage, "proto", || {
        let mut lines = Vec::new();
        for &id in mgr.proto_vertices() {
            let Some(pv) = mgr.proto_vertex(id) else {
                continue;
            };
            let defs = pv
                .vertex_definitions()
                .iter()
                .filter_map(|&d| mgr.vertex_def(d));
            let defs: Vec<_> = defs.map(|d| both(d.brep1_topo(), d.brep2_topo())).collect();
            let (n, p, tol) = (id.index(), at(pv.position()), pv.raw_tolerance());
            lines.push(format!("pv{n} {p} tol {tol:.3e} {defs:?}"));
            for (_, r) in mgr.regions.iter().filter(|(of, _)| *of == id) {
                let (a, b, radius) = (at(r.a), at(r.b), r.radius);
                lines.push(format!("pv{n} region {a} to {b} radius {radius:.3e}"));
            }
        }
        for &id in mgr.proto_edges() {
            let Some(pe) = mgr.proto_edge(id) else {
                continue;
            };
            let defs = pe
                .edge_definitions()
                .iter()
                .filter_map(|&d| mgr.edge_def(d));
            let defs: Vec<_> = defs.map(|d| both(d.src_topo(1), d.src_topo(2))).collect();
            let (a, b) = (end(pe.start_proto_vertex()), end(pe.end_proto_vertex()));
            lines.push(format!("pe{} pv{a} to pv{b} {defs:?}", id.index()));
        }
        lines
    });
}

/// Every vertex, edge, and face of a body.
pub(crate) fn body(stage: &str, key: &'static str, b: &Brep) {
    changed(stage, key, || {
        let mut lines = Vec::new();
        for &v in b.vertex_list() {
            if let Ok(d) = b.vertex(v) {
                let (n, p, tol) = (v.index(), at(d.point), d.tolerance);
                lines.push(format!("v{n} {p} tol {tol:.3e}"));
            }
        }
        for &e in b.edge_list() {
            let ends = vertex::edge_vertices(b, e).unwrap_or_default();
            let ends: Vec<_> = ends.into_iter().flatten().map(VertexId::index).collect();
            let faces = edge::faces(b, e, None).unwrap_or_default();
            let faces: Vec<_> = faces.into_iter().map(FaceId::index).collect();
            let (n, tol) = (e.index(), b.edge(e).map_or(f64::NAN, |d| d.tolerance));
            lines.push(format!("e{n} v{ends:?} f{faces:?} tol {tol:.3e}"));
        }
        for &f in b.face_list() {
            let surface = b.face(f).ok().and_then(|d| d.surface.as_ref());
            let plane = matches!(surface.map(Surface::kind), Some(SurfaceKind::Plane(_)));
            lines.push(format!("f{} plane {plane}", f.index()));
        }
        lines
    });
}
