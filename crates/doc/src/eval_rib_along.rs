//! The curves of a Rib or Web that follows model edges or 3D sketch curves with no sketch of its
//! own (#36518): each found again where it is now, and all of them read as a solved sketch on the
//! plane they lie in, so that the walls are built from them as from sketched curves.

use solidcraft_kernel::curves::{CurvesPlane, curve_point, growth_plane};
use solidcraft_sketch::{LinkKind, LinkSource, Sketch, WireCurve};

use super::{construction_state, lost_blend_edge};
use crate::construct::{Ctx, GeoRef, ObjectAt};
use crate::expr::Value;
use crate::kernel::api::record::brep::Curve;
use crate::{DocError, Document, ModelState, ObjectRef, Result, RibAlong, RibCurve, SolvedSketch};
use cad_geom::plane_geom::PlaneGeom;
use cad_geom::vec_geom::reach_from_origin;
use cad_values::{Plane, Vec3};
use std::collections::BTreeMap;

/// The curves a rib follows, found and laid in their plane, in the frame of its component.
#[derive(Clone)]
pub(super) struct Followed {
    /// The curves on their plane. Curve `n` of the rib is `e<n>` there, and `e<n>.2` and on for
    /// the further pieces of one that a sketch holds in several.
    pub solved: SolvedSketch,
    /// The pieces of each picked curve, in the order picked.
    pub curves: Vec<Vec<String>>,
}

/// Where the curves of `along` are in `st`, which has the bodies as `component` sees them.
pub(super) fn followed(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, component: u64, along: &RibAlong) -> Result<Followed> {
    // The faces of the walls are found by these numbers: two alike would name two walls the same.
    let mut numbers = std::collections::BTreeSet::new();
    if !along.curves.iter().all(|c| numbers.insert(c.number)) {
        return Err(DocError::Invalid("two curves of the rib have the same number: edit the feature and pick its curves again".into()));
    }
    let found = along.curves.iter().map(|c| pieces(doc, st, component, c)).collect::<Result<Vec<_>>>()?;
    let facing = along.plane.as_ref().map(|plane| facing(doc, vals, st, component, plane)).transpose();
    let facing = facing.map_err(|e| DocError::Invalid(format!("the plane the walls grow in: {e}")))?;
    let all: Vec<(Curve, [f64; 2])> = found.iter().flatten().map(|piece| (piece.curve.clone(), piece.interval)).collect();
    let plane = match growth_plane(&all, facing).map_err(|e| DocError::Invalid(format!("the curves cannot be followed: {e}")))? {
        CurvesPlane::In(plane) => plane,
        CurvesPlane::AlongOneLine => {
            return Err(DocError::Invalid(
                "pick the plane the walls grow in: the picked curves run along one line, which lies in many planes".into(),
            ));
        }
        CurvesPlane::Apart => {
            return Err(DocError::Invalid("the picked curves do not lie in one plane: pick curves that do, or make a rib for each part".into()));
        }
        CurvesPlane::Tilted(by) => {
            return Err(DocError::Invalid(format!(
                "the picked curves do not run along the picked plane: they are {}° off it. Pick a plane parallel to them",
                format!("{:.3}", by.to_degrees()).trim_end_matches('0').trim_end_matches('.')
            )));
        }
    };
    laid_in(plane, &along.curves, &found)
}

/// The normal of the picked plane or flat face.
fn facing(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, component: u64, plane: &ObjectRef) -> Result<Vec3> {
    let normal = match &plane.0 {
        GeoRef::Plane { .. } => match crate::construct::object_at(&Ctx { doc, vals, st, depth: 0, component }, plane)? {
            ObjectAt::Plane(plane) => plane.normal(),
            ObjectAt::Point(_) => return Err(DocError::Invalid("pick a plane or flat face".into())),
        },
        g @ GeoRef::SketchPlane { .. } => {
            crate::construct::plane(&Ctx { doc, vals, st: &*construction_state(doc, st, component)?, depth: 0, component }, g)?.normal()
        }
        g => crate::construct::plane(&Ctx { doc, vals, st, depth: 0, component }, g)?.normal(),
    };
    Ok(normal)
}

/// The exact curves of `curve`, end to end; more than one only for a sketch curve drawn in parts.
fn pieces(doc: &Document, st: &ModelState, component: u64, curve: &RibCurve) -> Result<Vec<WireCurve>> {
    match &curve.on.0 {
        GeoRef::Edge { at, name } => {
            let gone = || match name {
                Some(name) => lost_blend_edge(doc, name),
                None => DocError::Invalid(format!("no edge at {at}: pick it again")),
            };
            let (body, index) = crate::construct::saved_edge(st, *at, name).ok_or_else(gone)?;
            let edge = st.bodies.iter().find(|b| b.name == body).and_then(|b| b.body.edge_exact(index));
            let edge =
                edge.ok_or_else(|| DocError::Invalid(format!("the picked edge of {body} has no exact curve: pick an edge of a solid or surface")))?;
            let curve = edge.form.clone().unwrap_or_else(|| edge.curve.clone());
            if matches!(curve, Curve::SurfaceIntersection { .. }) {
                return Err(DocError::Invalid(format!("the picked edge of {body} is known only as where two surfaces cross: pick another edge")));
            }
            Ok(vec![WireCurve { interval: edge.interval, curve }])
        }
        GeoRef::SketchCurve { sketch, curve } => {
            let gone = |what: String| DocError::Invalid(format!("{what}. Undo its deletion, or edit the feature and pick its curves again"));
            let st = construction_state(doc, st, component)?;
            let ss = st.sketch(*sketch).ok_or_else(|| match doc.feature(*sketch) {
                Some(f) => DocError::Invalid(format!("`{}` must come before the feature that follows its curve `{curve}` in the timeline", f.name)),
                None => gone(format!("the sketch of the followed curve `{curve}` is missing")),
            })?;
            if let Some(wire) = ss.sketch.wires.iter().find(|w| w.id == *curve) {
                let exact = crate::project::wire_exact_curves(wire)?;
                if !exact.is_empty() {
                    return Ok(exact);
                }
            } else if ss.sketch.curve_index(curve).is_none() {
                return Err(gone(format!("the sketch {} has no curve `{curve}` any more", ss.name)));
            }
            let (curves, _) = crate::construct::read_sketch_curve(ss, curve)?;
            Ok(curves.into_iter().map(|(curve, interval)| WireCurve { curve, interval }).collect())
        }
        _ => Err(DocError::Invalid("a rib follows edges and sketch curves: pick one of those".into())),
    }
}

/// `found`, the exact pieces of each of `curves`, as curves of a sketch on `plane`.
fn laid_in(plane: Plane, curves: &[RibCurve], found: &[Vec<WireCurve>]) -> Result<Followed> {
    let ends = found.iter().flatten().flat_map(|piece| piece.interval.map(|t| curve_point(&piece.curve, t)));
    let size = reach_from_origin(ends.flatten()).max(1.0);
    let mut sketch = Sketch::new();
    let mut ids = Vec::new();
    for (curve, pieces) in curves.iter().zip(found) {
        let not_exact = || DocError::Invalid(format!("curve {} of the rib cannot be read exactly in its plane", curve.number));
        let mut laid = Vec::new();
        for piece in pieces {
            laid.extend(crate::project::exact_piece(piece, &plane, size)?.ok_or_else(not_exact)?);
        }
        let before = sketch.curves.len();
        sketch.add_link(LinkKind::Project, LinkSource::Origin, &laid).map_err(|e| DocError::Invalid(e.to_string()))?;
        let mut names = Vec::new();
        for (i, made) in sketch.curves.iter_mut().skip(before).enumerate() {
            made.id = if i == 0 { format!("e{}", curve.number) } else { format!("e{}.{}", curve.number, i + 1) };
            made.link = None;
            names.push(made.id.clone());
        }
        ids.push(names);
    }
    sketch.links.clear();
    let report = solidcraft_sketch::solve(&mut sketch);
    let solved = SolvedSketch {
        feature: 0,
        name: String::new(),
        plane,
        sketch,
        report,
        profiles: Vec::new(),
        profiles_3d: Vec::new(),
        ends: Default::default(),
        guessed_side_names: false,
    };
    Ok(Followed { solved, curves: ids })
}
