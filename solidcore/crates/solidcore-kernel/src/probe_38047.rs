//! Temporary (tangency-labs/solidcraft#38047): what a boolean finds and decides on its way, written
//! down as text for one test to print. The cut of that issue loses a crossing of 1e-5 rad, and
//! this names the step that loses it. It goes away with the fix.
//!
//! Nothing is written unless the calling thread has called [`start`], and nothing here is read
//! back by the kernel: a boolean gives the same body with the recorder on.

use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::boolean::topology_intersector::p1::FaceIntersection;
use crate::curve::curve::{Curve, CurveKind};
use crate::geom::extent1d::Extent1d;
use crate::intersect::curve_class::p1::CurveClassification;
use crate::intersect::point_class::{ClassGeometry, ClassObject, PointClassification};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::surface::SurfaceKind;
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::proto_topology::ProtoTopologyManager;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId};

struct Log {
    lines: Vec<String>,
    /// What takes a point of the boolean's own frame back to the model's: a boolean moves its
    /// operands to the origin first.
    back: Vec3,
    /// Each kind of listing as it was written last, so that a step that changed nothing says so.
    last: BTreeMap<&'static str, String>,
}

std::thread_local! {
    static LOG: RefCell<Option<Log>> = const { RefCell::new(None) };
}

/// Starts writing down what the booleans of this thread do, afresh.
pub fn start() {
    LOG.with(|log| {
        *log.borrow_mut() = Some(Log {
            lines: Vec::new(),
            back: Vec3::ZERO,
            last: BTreeMap::new(),
        });
    });
}

/// Stops writing, and what was written since [`start`].
#[must_use]
pub fn take() -> String {
    LOG.with(RefCell::take)
        .map_or_else(String::new, |log| log.lines.join("\n"))
}

fn on() -> bool {
    LOG.with(|log| log.borrow().is_some())
}

/// Writes `text` down, which is made only while the recorder is on.
pub(crate) fn note(text: impl FnOnce() -> String) {
    if !on() {
        return;
    }
    // made before the log is borrowed: `at` reads it
    let text = text();
    LOG.with(|log| {
        if let Some(log) = log.borrow_mut().as_mut() {
            log.lines.push(text);
        }
    });
}

/// Writes the listing `text` of `kind` as it stands after `stage`, or that it did not change.
fn note_listing(kind: &'static str, stage: &str, text: impl FnOnce() -> String) {
    if !on() {
        return;
    }
    let text = text();
    LOG.with(|log| {
        if let Some(log) = log.borrow_mut().as_mut() {
            if log.last.get(kind) == Some(&text) {
                log.lines.push(format!("{kind}, {stage}: unchanged"));
            } else {
                log.lines.push(format!("{kind}, {stage}:\n{text}"));
                log.last.insert(kind, text);
            }
        }
    });
}

/// Says how far the operands stand from where the model has them.
pub(crate) fn set_back(back: Vec3) {
    LOG.with(|log| {
        if let Some(log) = log.borrow_mut().as_mut() {
            log.back = back;
        }
    });
}

/// The point `p` in the model's coordinates.
pub(crate) fn at(p: Point3) -> String {
    let back = LOG.with(|log| log.borrow().as_ref().map_or(Vec3::ZERO, |log| log.back));
    let p = p + back;
    format!("({:.9}, {:.9}, {:.9})", p.x, p.y, p.z)
}

/// The point of `curve` at `t`.
pub(crate) fn on_curve(k: &Kernel, curve: &Curve, t: f64) -> String {
    curve
        .evaluate_point(k, t)
        .map_or_else(|e| format!("(no point: {e:?})"), at)
}

/// The kind of `curve` and its two ends over `interval`.
pub(crate) fn piece(k: &Kernel, curve: &Curve, interval: &Extent1d) -> String {
    let kind = match curve.kind() {
        CurveKind::Line(_) => "line",
        CurveKind::BSpline(_) => "spline",
        CurveKind::Ellipse(_) => "ellipse",
        _ => "other curve",
    };
    format!(
        "{kind} {} to {}",
        on_curve(k, curve, interval.min()),
        on_curve(k, curve, interval.max())
    )
}

/// The faces of an operand, each with its surface's kind and its corners.
pub(crate) fn operand(name: &str, b: &Brep) {
    note(|| {
        let mut lines = vec![format!("{name} (tolerance {:e})", b.tolerance())];
        for &f in b.face_list() {
            lines.push(format!("  {}", face(b, f)));
        }
        lines.join("\n")
    });
}

/// A face: its id, its surface's kind, its tolerance and its corners.
fn face(b: &Brep, f: FaceId) -> String {
    let kind = match face2::surface(b, f) {
        Ok(Some(s)) => match s.kind() {
            SurfaceKind::Plane(_) => "plane",
            SurfaceKind::BSpline(_) => "spline surface",
            SurfaceKind::SurfOfExtrusion(_) => "extrusion",
            _ => "other surface",
        },
        _ => "no surface",
    };
    let tolerance = face2::tolerance(b, f).unwrap_or(f64::NAN);
    let corners: Vec<String> = face4::vertices(b, f, None, false, None)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| vertex::point(b, v).ok())
        .map(at)
        .collect();
    format!(
        "{f:?} {kind}, tolerance {tolerance:e}, corners {}",
        corners.join(" ")
    )
}

/// The class of a point and the entity it is on.
fn class<O: ClassObject>(geometry: &impl ClassGeometry<O>, pc: &PointClassification<O>) -> String {
    let entity = pc
        .object()
        .and_then(|o| geometry.topology_entity(o))
        .map_or_else(String::new, |(_, e)| format!(" {e:?}"));
    format!("{:?}{entity}", pc.point_class())
}

/// Each interval of a curve's classification: its ends, and the classes of start, middle and end.
pub(crate) fn classification<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    curve: Option<&Curve>,
    cc: &CurveClassification<O>,
) -> String {
    let mut lines = Vec::new();
    for i in cc.intervals() {
        let ends = curve.map_or_else(
            || "curve unknown".to_owned(),
            |curve| piece(k, curve, &i.interval),
        );
        lines.push(format!(
            "      {ends}: {} / {} / {}",
            class(geometry, &i.start),
            class(geometry, &i.mid),
            class(geometry, &i.end)
        ));
    }
    lines.join("\n")
}

/// Two faces, whether their surfaces coincide, their curves and their single points.
type Pair<O> = (O, O, bool, FaceIntersection<O>, Vec<Point3>);

/// The intersections of the face pairs as they stand after `stage`.
pub(crate) fn pairs<O: ClassObject>(
    stage: &str,
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    pairs: &[Pair<O>],
) {
    note_listing("face pairs", stage, || {
        let mut lines = Vec::new();
        for (f1, f2, coincident, found, points) in pairs {
            let entity = |o: O| {
                geometry
                    .topology_entity(o)
                    .map_or_else(|| "?".to_owned(), |(_, e)| format!("{e:?}"))
            };
            let points: Vec<String> = points.iter().copied().map(at).collect();
            lines.push(format!(
                "  target {} with tool {}, coincident {coincident}, single points [{}]",
                entity(*f1),
                entity(*f2),
                points.join(" ")
            ));
            for (n, (cc1, cc2)) in found.cc1.iter().zip(&found.cc2).enumerate() {
                for (side, cc) in [("target", cc1), ("tool", cc2)] {
                    let curve = cc.curve().and_then(|c| geometry.curve(c));
                    lines.push(format!("    curve {n} on the {side}:"));
                    lines.push(classification(k, geometry, curve, cc));
                }
            }
        }
        lines.join("\n")
    });
}

/// The vertices and edges about to be imprinted, as they stand after `stage`.
pub(crate) fn protos<O: ClassObject>(
    stage: &str,
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    mgr: &ProtoTopologyManager<O>,
) {
    note_listing("to imprint", stage, || {
        let entity = |o: Option<O>| {
            o.and_then(|o| geometry.topology_entity(o))
                .map_or_else(|| "?".to_owned(), |(_, e)| format!("{e:?}"))
        };
        let mut lines = vec![format!("  capture distance {:e}", mgr.capture_distance())];
        for &id in mgr.proto_vertices() {
            let Some(v) = mgr.proto_vertex(id) else {
                continue;
            };
            let from: Vec<String> = v
                .vertex_definitions()
                .iter()
                .filter_map(|&d| mgr.vertex_def(d))
                .map(|d| {
                    let on = [entity(d.src_topo(1)), entity(d.src_topo(2))].join("+");
                    format!("{on} {}", at(d.position()))
                })
                .collect();
            lines.push(format!(
                "  {id:?} {} tolerance {:e}, from {}",
                at(v.position()),
                v.tolerance(k),
                from.join("; ")
            ));
        }
        for &id in mgr.proto_edges() {
            let Some(e) = mgr.proto_edge(id) else {
                continue;
            };
            let end = |v| {
                mgr.proto_vertex(v)
                    .map_or_else(|| "?".to_owned(), |p| format!("{v:?} {}", at(p.position())))
            };
            let from: Vec<String> = e
                .edge_definitions()
                .iter()
                .filter_map(|&d| mgr.edge_def(d))
                .map(|d| [entity(d.src_topo(1)), entity(d.src_topo(2))].join("+"))
                .collect();
            lines.push(format!(
                "  {id:?} {} to {}, from {}",
                e.start_proto_vertex()
                    .map_or_else(|| "none".to_owned(), end),
                e.end_proto_vertex().map_or_else(|| "none".to_owned(), end),
                from.join("; ")
            ));
        }
        lines.join("\n")
    });
}

/// The common edges after the imprint, each with its two ends in the target.
pub(crate) fn common_edges(k: &Kernel, b: &Brep, edges: &[EdgeId], mates: &[EdgeId], closed: bool) {
    note(|| {
        let mut lines = vec![format!(
            "common edges after the imprint, {} of them, loop closed {closed}:",
            edges.len()
        )];
        for (&e, mate) in edges.iter().zip(mates) {
            let ends: Vec<String> = [edge::start_vertex(b, e), edge::end_vertex(b, e)]
                .into_iter()
                .map(|v| {
                    v.ok()
                        .flatten()
                        .and_then(|v| vertex::point(b, v).ok())
                        .map_or_else(|| "?".to_owned(), at)
                })
                .collect();
            let middle = b
                .edge(e)
                .ok()
                .and_then(|e| Some((e.curve.as_ref()?, e.interval.mid())))
                .map_or_else(|| "?".to_owned(), |(c, t)| on_curve(k, c, t));
            lines.push(format!(
                "  target {e:?}, tool {mate:?}: {}, middle {middle}",
                ends.join(" to ")
            ));
        }
        lines.join("\n")
    });
}

/// Which class each face piece of an operand has after `stage`, with its corners and the mean
/// of its boundary's points (about its middle).
pub(crate) fn classes(
    stage: &str,
    k: &Kernel,
    name: &str,
    b: &Brep,
    [keep, delete, on]: [&[FaceId]; 3],
) {
    note(|| {
        let mut lines = vec![format!("face pieces of the {name}, {stage}:")];
        for &f in b.face_list() {
            let mut class = Vec::new();
            for (list, word) in [(keep, "kept"), (delete, "dropped"), (on, "on")] {
                if list.contains(&f) {
                    class.push(word);
                }
            }
            if class.is_empty() {
                class.push("no class yet");
            }
            lines.push(format!(
                "  {}: middle {}, {}",
                class.join(" and "),
                middle(k, b, f),
                face(b, f)
            ));
        }
        lines.join("\n")
    });
}

/// The mean of points along the edges of face `f`.
fn middle(k: &Kernel, b: &Brep, f: FaceId) -> String {
    let mut sum = Vec3::ZERO;
    let mut n = 0.0;
    for e in face4::edges(b, f, None, false, None).unwrap_or_default() {
        let Ok(edge) = b.edge(e) else {
            continue;
        };
        let Some(curve) = edge.curve.as_ref() else {
            continue;
        };
        for part in [0.25, 0.5, 0.75] {
            if let Ok(p) = curve.evaluate_point(k, edge.interval.evaluate(part)) {
                sum += p;
                n += 1.0;
            }
        }
    }
    if n > 0.0 {
        at(sum * (1.0 / n))
    } else {
        "?".to_owned()
    }
}
