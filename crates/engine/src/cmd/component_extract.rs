//! Extract: a component's history becomes a design file of its own, and the component a link to
//! that file, as Insert Design would have made it. Replace with Link: a component that builds the
//! same bodies as a linked one becomes more placements of it.
//!
//! The new design is this one cut down to the component: its features, sketches and bodies move
//! to the new design's root, and its subcomponents, their placements and the joints among them
//! come along, all keeping their ids and names, with the parameters they use. A linked part placed
//! inside the component and elsewhere too (a part file that other assemblies use as well) goes into
//! the new design as a link of its own and stays here for its other placements; one defined inside
//! the component and placed outside too stays here, moved up out of it. The new design is evaluated
//! on its own and has to build the bodies the component has here. Then the component's history is
//! replaced by an Import feature of those bodies, linked to the file, and this design has to look
//! as it did before. A body of the component that a feature outside it built (a mirror or
//! pattern into it, a body moved in) takes that history along when nothing else outside depends
//! on it. Anything else that crosses the component's boundary (a feature outside that uses its
//! sketches, one of its sketches on a body outside it, bodies moved out, a joint to one of its
//! subcomponents) is refused.

use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::config::Column;
use solidcraft_doc::construct::GeoRef;
use solidcraft_doc::metadata::{DESCRIPTION, FINISH, MATERIAL, PART_NUMBER, PART_NUMBER_EXPRESSION, REVISION};
use solidcraft_doc::{DesignLink, Document, FeatureKind, Mat, Metadata, ModelBody, ModelState, ObjectRef, PlaneRef};
use solidcraft_sketch::LinkSource;

use super::{
    absolute, component_key, file_sha256, inherit_properties, link_mesh_feature, link_refused, link_target, reply, resolve, same_file,
    same_link_target, session_bodies, stored,
};
use crate::cmd::markups;
use crate::cmd::measured_body::Timeline;
use crate::cmd::measurements;
use crate::params::{bad, str_};
use crate::schema::component_link::{BreakLinkResult, CopiesResult, CopyInfo, ExtractResult, MAX_REPLACE, RenamedParameter, ReplaceWithLinkResult};
use crate::{EngineError, Result, Session};

#[path = "component_extract_annotations.rs"]
mod annotations;
#[path = "component_extract_references.rs"]
pub(in crate::cmd) mod references;

const CMD: &str = "component.extract";

/// Drop the placements down to and including the extracted component's own from `path`, so it
/// starts at the new design's root.
fn local_path(path: &mut Vec<u64>, own: &BTreeSet<u64>) {
    if let Some(i) = path.iter().rposition(|o| own.contains(o)) {
        path.drain(..=i);
    }
}

/// What a solid is compared by: its volume, area, centre and box, measured once. A solid the
/// kernel cannot measure (such as a piece of a body whose region integrates to no volume) is
/// compared by its exact box and its face and edge counts instead.
enum Shape {
    Measured(solidcraft_kernel::MassMeasure),
    Unmeasured { bbox: solidcraft_geom::Aabb3, faces: usize, edges: usize },
}

impl Shape {
    fn of(b: &solidcraft_kernel::Body) -> Result<Shape> {
        Shape::from_measure(b, solidcraft_kernel::measure_mass(b))
    }

    fn from_measure(b: &solidcraft_kernel::Body, measured: solidcraft_kernel::Result<solidcraft_kernel::MassMeasure>) -> Result<Shape> {
        Ok(match measured {
            Ok(m) => Shape::Measured(m),
            Err(_) => Shape::Unmeasured { bbox: b.exact_bounds()?, faces: b.face_count(), edges: b.edge_count() },
        })
    }

    /// Whether two solids measure the same, within what a STEP round trip changes in the measure
    /// of a curved face (a cylinder's volume by about 1e-5). Different solids can: a beam with its
    /// two holes nearer the middle, a plate and its mirror image (#42417). So it only spares
    /// [`Solid::same`] most of the comparisons of faces.
    fn matches(&self, other: &Shape) -> bool {
        let same_box = |a: &solidcraft_geom::Aabb3, b: &solidcraft_geom::Aabb3| {
            let tolerance = 1e-4 * (1.0 + (a.max - a.min).len());
            (a.min.dist(b.min) <= tolerance && a.max.dist(b.max) <= tolerance).then_some(tolerance)
        };
        match (self, other) {
            (Shape::Measured(ma), Shape::Measured(mb)) => same_box(&ma.bbox, &mb.bbox).is_some_and(|tolerance| {
                (ma.volume - mb.volume).abs() <= 1e-4 * (1.0 + ma.volume.abs())
                    && (ma.area - mb.area).abs() <= 1e-4 * (1.0 + ma.area.abs())
                    && ma.centroid.dist(mb.centroid) <= tolerance
            }),
            (Shape::Unmeasured { bbox: ba, faces: fa, edges: ea }, Shape::Unmeasured { bbox: bb, faces: fb, edges: eb }) => {
                fa == fb && ea == eb && same_box(ba, bb).is_some()
            }
            _ => false,
        }
    }
}

/// A solid and its measure.
struct Solid {
    shape: Shape,
    body: solidcraft_kernel::Body,
}

impl Solid {
    fn of(b: &solidcraft_kernel::Body) -> Result<Solid> {
        Ok(Solid { shape: Shape::of(b)?, body: b.clone() })
    }

    /// Whether two solids are the same: they measure the same, and then their corners, edges and
    /// faces lie in the same places, compared as an opened design's rebuild is with its saved model
    /// ([`difference`](crate::cmd::open_saved_model::difference)). A round face's seam is an edge there, and where it lies follows from how the
    /// face was made: from the plane of the sketch, the side it was drilled from, a turn of the
    /// component. The solid has no edge there, so two that differ are compared once more by what
    /// their faces cover and the edges between different faces
    /// ([`divided_otherwise`](crate::cmd::open_saved_model::divided_otherwise)). A mesh, and a solid
    /// the kernel cannot measure, is compared by [`Shape::matches`] alone.
    fn same(&self, other: &Solid) -> bool {
        use crate::cmd::open_saved_model::{difference, divided_otherwise};
        let by_measure = |s: &Solid| s.body.is_mesh() || matches!(s.shape, Shape::Unmeasured { .. });
        let model = |s: &Solid| ModelBody::new(String::new(), s.body.clone(), 0);
        self.shape.matches(&other.shape)
            && (by_measure(self)
                || by_measure(other)
                || same_record(&self.body, &other.body)
                || difference(&model(self), Some(&model(other))).is_none()
                || divided_otherwise(&self.body, &other.body).is_ok())
    }
}

/// Whether two solids are the same (see [`Solid::same`]).
fn same_solid(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> Result<bool> {
    Ok(Solid::of(a)?.same(&Solid::of(b)?))
}

/// Whether two B-rep bodies have the same content ([`solidcraft_kernel::Body::same_content`]): a
/// body built again from the same inputs, which costs a comparison rather than two integrations
/// of its faces.
fn same_record(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> bool {
    !a.is_mesh() && !b.is_mesh() && a.same_content(b)
}

/// Whether two bodies are the same solid, each moved by its offset.
pub(in crate::cmd) fn same_shape(a: &ModelBody, a_offset: &solidcraft_doc::Mat, b: &ModelBody, b_offset: &solidcraft_doc::Mat) -> Result<bool> {
    if a_offset == b_offset && (a.body.same(&b.body) || same_record(&a.body, &b.body)) {
        return Ok(true);
    }
    same_solid(&solidcraft_kernel::transform_matrix(&a.body, *a_offset)?, &solidcraft_kernel::transform_matrix(&b.body, *b_offset)?)
}

/// `f` of each of `items` on all cores, results in item order: the comparisons below measure
/// each body, an integration over its faces, and a large assembly has thousands of them to
/// compare. A failure is the item's error, as text.
fn on_all_cores<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> std::result::Result<R, String> + Sync) -> Vec<Result<R>> {
    solidcraft_kernel::map_on_threads(items, 16, f)
        .into_iter()
        .map(|r| match r {
            Some(r) => r.map_err(EngineError::Other),
            None => Err(EngineError::Other("a body could not be measured".into())),
        })
        .collect()
}

/// Each piece of each body of `bodies`, measured on all cores.
fn pieces_of(bodies: &[&ModelBody]) -> Vec<Result<Vec<Solid>>> {
    on_all_cores(bodies, |b| b.body.lumps().map_err(|e| e.to_string())?.iter().map(|lump| Solid::of(lump).map_err(|e| e.to_string())).collect())
}

/// Whether `a` and `b` are the same solids, whatever they are called.
fn same_solids(a: &[&ModelBody], b: &[&ModelBody]) -> Result<bool> {
    Ok(unmatched(a, b)?.is_none())
}

/// The first body of `a` that `b` has no same solids for, or what `b` has more of, whatever they
/// are called. A body rebuilt under the same name is compared with that body first, by its record
/// and then as a solid ([`Solid::same`]): a change early in the timeline rebuilds every later body,
/// and measuring them all against each other cost a large assembly minutes. The others are compared
/// piece by piece: a link brings a body made of separate pieces back as one body per piece. Each
/// piece is measured once, and its faces are compared only with a piece that measures the same.
fn unmatched(a: &[&ModelBody], b: &[&ModelBody]) -> Result<Option<String>> {
    let mut left: Vec<&ModelBody> = b.to_vec();
    let mut rest = Vec::new();
    for x in a {
        match left.iter().position(|y| y.name == x.name && y.body.same(&x.body)) {
            Some(i) => drop(left.swap_remove(i)),
            None => rest.push(*x),
        }
    }
    // Each body rebuilt under its name beside the body of that name, compared all at once (the
    // first of a name, as the loop below finds it while names are not repeated)
    let mut named: std::collections::HashMap<&str, &ModelBody> = std::collections::HashMap::new();
    for y in left.iter().copied() {
        named.entry(y.name.as_str()).or_insert(y);
    }
    let pairs: Vec<(&ModelBody, &ModelBody)> = rest.iter().filter_map(|x| named.get(x.name.as_str()).map(|y| (*x, *y))).collect();
    let alike: std::collections::HashMap<(*const ModelBody, *const ModelBody), Result<bool>> = pairs
        .iter()
        .map(|(x, y)| (std::ptr::from_ref(*x), std::ptr::from_ref(*y)))
        .zip(on_all_cores(&pairs, |(x, y)| Ok(same_record(&x.body, &y.body) || same_solid(&x.body, &y.body).map_err(|e| e.to_string())?)))
        .collect();
    let mut changed = Vec::new();
    for x in rest {
        let same = |y: &ModelBody| -> Result<bool> {
            match alike.get(&(std::ptr::from_ref(x), std::ptr::from_ref(y))) {
                Some(Ok(same)) => Ok(*same),
                Some(Err(e)) => Err(EngineError::Other(e.to_string())),
                None => Ok(same_record(&x.body, &y.body) || same_solid(&x.body, &y.body)?),
            }
        };
        if let Some(i) = left.iter().position(|y| y.name == x.name)
            && same(left[i])?
        {
            left.swap_remove(i);
        } else {
            changed.push(x);
        }
    }
    let mut pieces = Vec::new();
    for solids in pieces_of(&left) {
        pieces.extend(solids?);
    }
    // The changed bodies a few at a time: the first one with no same pieces ends the comparison
    for chunk in changed.chunks(64) {
        for (x, solids) in chunk.iter().zip(pieces_of(chunk)) {
            for solid in solids? {
                match pieces.iter().position(|y| solid.same(y)) {
                    Some(i) => drop(pieces.swap_remove(i)),
                    None => return Ok(Some(format!("body {}", x.name))),
                }
            }
        }
    }
    Ok((!pieces.is_empty()).then(|| format!("{} more pieces of bodies", pieces.len())))
}

/// The new design is the component `comp` of `source`, so what a design says about its own part
/// comes from that component, not from the assembly around it: part number, description,
/// revision, material, finish and free properties. The rest (author, license and the like) stays.
fn take_part_properties(source: &Document, comp: u64, metadata: &mut Metadata) {
    let Some(c) = source.components.iter().find(|c| c.id == comp) else { return };
    for key in [PART_NUMBER, PART_NUMBER_EXPRESSION, DESCRIPTION, REVISION, MATERIAL, FINISH] {
        match c.metadata.0.get(key) {
            Some(value) => metadata.0.insert(key.to_string(), value.clone()),
            None => metadata.0.remove(key),
        };
    }
    // A design holds no free properties of its own: they go where an imported part's are kept,
    // which a design that links or inserts this one reads.
    // Also when there are none: a missing mirror lets a link fall back to the first
    // subcomponent's properties, as for an imported STEP file.
    let properties: serde_json::Map<String, Value> = c.properties.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect();
    metadata.0.insert("step.properties".to_string(), Value::Object(properties));
}

/// Remove the parameters nothing in `doc` uses any more, directly or through other parameters.
fn prune_params(doc: &mut Document) {
    use solidcraft_doc::expr::references;
    while !doc.params.is_empty() {
        let mut used: BTreeSet<String> = BTreeSet::new();
        for f in &doc.features {
            used.extend(f.param_names.iter().cloned());
            used.extend(f.kind.expressions().into_iter().flat_map(references));
            if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                used.extend(sketch.dimension_params().into_iter().cloned());
                used.extend(sketch.text_exprs().into_iter().flat_map(|(_, e)| references(e)));
            }
        }
        used.extend(doc.assembly.exprs().into_iter().flat_map(|(_, _, e)| references(e)));
        // So do a motion study's curves, where `step` and `t` are their own variables, and its
        // parameter keys.
        used.extend(doc.assembly.study_curve_exprs().into_iter().flat_map(references).filter(|name| name != "step" && name != "t"));
        for key in doc.assembly.studies.iter().flat_map(|study| &study.params) {
            used.insert(key.name.clone());
            used.extend(match solidcraft_doc::text_params::is_built(&key.value) {
                true => solidcraft_doc::text_params::references(&key.value),
                false => references(&key.value),
            });
        }
        used.extend(doc.occurrences.iter().flat_map(|o| &o.expressed_moves).flat_map(|m| m.exprs()).flat_map(|(_, e)| references(e)));
        // A quantity and a built part number name parameters too.
        for m in std::iter::once(&doc.metadata).chain(doc.components.iter().map(|c| &c.metadata)) {
            used.extend(m.bom_quantity().into_iter().flat_map(references));
            used.extend(m.text(solidcraft_doc::metadata::PART_NUMBER_EXPRESSION).into_iter().flat_map(solidcraft_doc::text_params::references));
        }
        used.extend(doc.sheet.rules.iter().flat_map(|r| r.fields()).flat_map(|(f, e, _)| solidcraft_doc::sheet::rule_references(f, e)));
        used.extend(doc.params.iter().flat_map(|p| references(&p.expr)));
        used.extend(doc.text_params.iter().filter(|p| p.built).flat_map(|p| solidcraft_doc::text_params::references(&p.text)));
        let before = doc.params.len();
        doc.params.retain(|p| used.contains(&p.name));
        if doc.params.len() == before {
            break;
        }
    }
    let names: BTreeSet<String> = doc
        .params
        .iter()
        .map(|p| p.name.clone())
        .chain(doc.text_params.iter().map(|p| p.name.clone()))
        .chain(doc.features.iter().flat_map(|f| f.param_names.clone()))
        .collect();
    doc.user_parameter_groups.retain_members(&names);
    doc.favorites.retain(|n| names.contains(n));
    doc.param_comments.retain(|n, _| names.contains(n));
}

/// A component's look on its bodies that have none of their own, for when the component goes.
fn keep_component_looks(doc: &mut Document, owners: &BTreeMap<String, u64>, components: &BTreeSet<u64>) {
    for (body, owner) in owners {
        if components.contains(owner)
            && !doc.appearances.bodies.contains_key(body)
            && let Some(look) = doc.appearances.components.get(owner).cloned()
        {
            doc.appearances.bodies.insert(body.clone(), look);
        }
    }
}

/// Whether [`surface_agreement`] can tell how closely other faces lie like this one: a plane, a
/// cylinder or a cone.
fn has_a_lie(body: &ModelBody, face: usize) -> bool {
    use solidcraft_kernel::FaceSurface;
    matches!(
        solidcraft_kernel::face_surface(&body.body, face),
        Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. })
    )
}

/// How closely face `new_face` of `new` lies the way face `old_face` of `old` did: the kernel's
/// cosine between two planes' outward normals, or between two axes whichever way they point (1
/// when they are alike); 0 for other surfaces. A cylinder and a cone on one axis agree fully.
fn surface_agreement(old: &ModelBody, old_face: usize, new: &ModelBody, new_face: usize) -> f64 {
    use solidcraft_kernel::FaceSurface;
    let cosine = |a: [f64; 3], b: [f64; 3]| solidcraft_kernel::direction_cosine(a, b).unwrap_or(0.0);
    match (solidcraft_kernel::face_surface(&old.body, old_face), solidcraft_kernel::face_surface(&new.body, new_face)) {
        (Some(FaceSurface::Plane { normal: a, .. }), Some(FaceSurface::Plane { normal: b, .. })) => {
            let (a, b) = (a.vec(), b.vec());
            cosine([a.x, a.y, a.z], [b.x, b.y, b.z])
        }
        (
            Some(FaceSurface::Cylinder { axis: a, .. } | FaceSurface::Cone { axis: a, .. }),
            Some(FaceSurface::Cylinder { axis: b, .. } | FaceSurface::Cone { axis: b, .. }),
        ) => {
            let (a, b) = (a.vec(), b.vec());
            cosine([a.x, a.y, a.z], [b.x, b.y, b.z]).abs()
        }
        _ => 0.0,
    }
}

/// Whether two round faces widen alike along their axes: two cylinders, or two cones of one half
/// angle. [`surface_agreement`] compares axes only, so it cannot tell a countersink's cone from
/// the bore under it. True for every pair with a face that is not round.
fn same_taper(old: &ModelBody, old_face: usize, new: &ModelBody, new_face: usize) -> bool {
    use solidcraft_kernel::FaceSurface;
    match (solidcraft_kernel::face_surface(&old.body, old_face), solidcraft_kernel::face_surface(&new.body, new_face)) {
        (Some(FaceSurface::Cone { half_angle: a, .. }), Some(FaceSurface::Cone { half_angle: b, .. })) => (a - b).abs() <= 1e-9,
        (Some(FaceSurface::Cylinder { .. }), Some(FaceSurface::Cone { .. }))
        | (Some(FaceSurface::Cone { .. }), Some(FaceSurface::Cylinder { .. })) => false,
        _ => true,
    }
}

/// Whether two faces have compatible analytic surface orientations for automatic re-binding:
/// planar normals must agree within 60° (rejecting perpendicular/opposite faces), cylindrical or
/// conical axes must align within 60°, and planar vs. round classes must not swap.
fn compatible_face_surface(old: &ModelBody, old_face: usize, new: &ModelBody, new_face: usize) -> bool {
    use solidcraft_kernel::FaceSurface;
    const MIN_COS: f64 = 0.5;
    match (solidcraft_kernel::face_surface(&old.body, old_face), solidcraft_kernel::face_surface(&new.body, new_face)) {
        (Some(FaceSurface::Plane { normal: a, .. }), Some(FaceSurface::Plane { normal: b, .. })) => {
            let (a, b) = (a.vec(), b.vec());
            solidcraft_kernel::directions_aligned([a.x, a.y, a.z], [b.x, b.y, b.z], MIN_COS, false)
        }
        (
            Some(FaceSurface::Cylinder { axis: a, .. } | FaceSurface::Cone { axis: a, .. }),
            Some(FaceSurface::Cylinder { axis: b, .. } | FaceSurface::Cone { axis: b, .. }),
        ) => {
            let (a, b) = (a.vec(), b.vec());
            solidcraft_kernel::directions_aligned([a.x, a.y, a.z], [b.x, b.y, b.z], MIN_COS, true)
        }
        (Some(FaceSurface::Plane { .. }), Some(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. }))
        | (Some(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. }), Some(FaceSurface::Plane { .. })) => false,
        _ => true,
    }
}

/// What the bodies `new` call the face or edge that `old` calls `name`, found where it is: on the
/// body of the same name first. Where two bodies meet, a point of one body's face or edge lies on a
/// face of the other body too (a post whose end butts against a rail). When the other body came
/// first in `new`, it took the name, and the joint then looked for its face on the wrong body.
fn renamed(old: &ModelState, new: &[&ModelBody], name: &str, near: Vec3) -> Option<String> {
    renamed_with(old, new, name, near, false)
}

/// How far from a face of `b` a point may lie and still be on it for [`renamed_with`]: 1e-4 of
/// the body's size (10 µm on a 100 mm part), at least 0.1 µm. Far above the kernel's own
/// tolerance and the rounding a saved or re-imported point carries, far below any change a
/// design makes on purpose.
fn at_point_tolerance(b: &ModelBody) -> f64 {
    (b.body.size() * 1e-4).max(1e-4)
}

/// [`renamed`]; `in_place` takes a face only when it holds the point the face named had (within
/// [`at_point_tolerance`]), and an edge only when it runs as near that point as the edge named
/// did, and names that edge by its exact curve ([`same_edge`]). A face that moved (a block made
/// 1 mm taller) is not the face, however near it is.
fn renamed_with(old: &ModelState, new: &[&ModelBody], name: &str, near: Vec3, in_place: bool) -> Option<String> {
    use solidcraft_doc::{
        appearance::{face_index_at, faces_within},
        naming,
    };
    // `new` with the bodies called `body` first, each group in its order.
    let same_first = |body: &str| -> Vec<&ModelBody> {
        let (same, rest): (Vec<&ModelBody>, Vec<&ModelBody>) = new.iter().copied().partition(|b| b.name == body);
        same.into_iter().chain(rest).collect()
    };
    if let Some(hit) = naming::locate_face(old, name, near) {
        let old_body = old.bodies.get(hit.body);
        let ranked = old_body.is_some_and(|ob| has_a_lie(ob, hit.face));
        // The point the face named had, on the face itself as trimmed: `hit.point` is on its display
        // mesh, off a curved face by the mesh's sag, and off a flat one too beside a hole. For a
        // joint on a hole's edge it can be the middle of a mesh segment, inside the hole and too
        // far from both faces of the edge for `faces_within` to find them (#39269).
        let exact = |ob: &ModelBody| {
            let at = [hit.point.x, hit.point.y, hit.point.z];
            ob.body.closest_to_point(&[hit.face], &[], at).ok().flatten().map(|c| Vec3::from(c.to))
        };
        let was = old_body.and_then(exact).unwrap_or(hit.point);
        return same_first(old_body.map_or("", |b| b.name.as_str())).into_iter().find_map(|b| {
            let i = face_index_at(b, hit.point)?;
            // In place, only the faces that still hold that point can be the face.
            let held = in_place.then(|| faces_within(b, was, at_point_tolerance(b)));
            let holds = |j: usize| held.as_ref().is_none_or(|h| h.contains(&j));
            let Some(ob) = old_body else {
                return holds(i).then(|| b.picked_face_name(i, was)).flatten();
            };
            let agreement = |j: usize| surface_agreement(ob, hit.face, b, j);
            let tapers_alike = |j: usize| same_taper(ob, hit.face, b, j);
            // A face within 60° of the face named that lies just as it did, or any such face when
            // the face named has no lie to compare: no other face at the point can do better.
            if holds(i) && compatible_face_surface(ob, hit.face, b, i) && (!ranked || (agreement(i) >= 1.0 - 1e-12 && tapers_alike(i))) {
                return b.picked_face_name(i, was);
            }
            // A point on an edge (an edge snap's) lies on both faces of the edge, and `face_index_at`
            // takes either. Of the faces at the point within 60° of the face named, the one whose
            // normal or axis agrees best is the face: the other face of the edge can be within 60°
            // too (the end of a tube mitred at 45°), and the first of them used to take the name.
            // Of faces that agree equally (a bore and its countersink, on one axis), the first that
            // tapers as the face named did is the face, else the one picked at the point, else the first.
            let at: Vec<usize> = match held {
                Some(held) => held,
                None => std::iter::once(i).chain(faces_within(b, was, at_point_tolerance(b)).into_iter().filter(|&j| j != i)).collect(),
            };
            let fits: Vec<(usize, f64)> =
                at.into_iter().filter(|&j| compatible_face_surface(ob, hit.face, b, j)).map(|j| (j, agreement(j))).collect();
            let most = fits.iter().map(|&(_, a)| a).fold(f64::NEG_INFINITY, f64::max);
            let equal: Vec<usize> = fits.into_iter().filter(|&(_, a)| a >= most - 1e-9).map(|(j, _)| j).collect();
            let best =
                equal.iter().copied().find(|&j| tapers_alike(j)).or_else(|| equal.contains(&i).then_some(i)).or_else(|| equal.first().copied())?;
            b.picked_face_name(best, was)
        });
    }
    let (from, hit) = old.bodies.iter().find_map(|b| naming::locate_edge(b, name, near).ok().map(|hit| (b, hit)))?;
    let p = hit.point;
    // In place, the edge must run as near the point as the edge named did (`p` can be a point of
    // its display line, off a curved edge by the line's sag).
    let reach = |b: &ModelBody| solidcraft_kernel::comb_edge_near(&b.body, p).ok().flatten().map(|(d, _)| d);
    let was = if in_place { reach(from) } else { None };
    let runs_there = |b: &ModelBody| !in_place || was.zip(reach(b)).is_some_and(|(was, now)| now <= was + at_point_tolerance(b));
    let b = same_first(&from.name).into_iter().find(|b| face_index_at(b, p).is_some() && runs_there(b))?;
    // In place it is the edge itself, or else the one whose curve is nearest to the point on its own
    // curve: the nearest display line can be another edge's, as at a small chamfer of a large disc.
    let exact = |b: &ModelBody| {
        let on = || solidcraft_kernel::edge_closest_point(&from.body, hit.edge, p).ok().flatten();
        let nearest = || solidcraft_kernel::comb_edge_near(&b.body, on()?).ok().flatten().map(|(_, e)| e);
        let e = same_edge(from, hit.edge, b).or_else(nearest)?;
        naming::edge_names(b).get(e).filter(|n| !n.is_empty()).cloned()
    };
    in_place.then(|| exact(b)).flatten().or_else(|| naming::edge_names_at(b, &[p]).pop())
}

/// What the bodies `new` call the face or edge `name` of one of the `old_bodies`, if it is one.
/// An edge a feature picked may be gone from the bodies now (a fillet's), so it is named by the
/// faces it separated, each found where it is.
fn linked_rename(old: &ModelState, old_bodies: &[&ModelBody], new: &[&ModelBody], name: &str, near: Vec3) -> Option<String> {
    use solidcraft_doc::{naming, persistent_name::EdgeName};
    let own = |body: &str| old_bodies.iter().any(|b| b.name == body);
    if let Some(hit) = naming::locate_face(old, name, near) {
        return old.bodies.get(hit.body).is_some_and(|b| own(&b.name)).then(|| renamed(old, new, name, near)).flatten();
    }
    if old_bodies.iter().any(|b| naming::find_edge(b, name, near).is_ok()) {
        return renamed(old, new, name, near);
    }
    let edge = EdgeName::parse(name).ok().filter(|e| e.faces.len() > 1 && e.to_string() == name)?;
    let mut mapped = 0;
    let mut faces: Vec<String> = edge
        .faces
        .iter()
        .map(|face| {
            let text = face.to_string();
            let hit = naming::locate_face(old, &text, Vec3::ZERO).filter(|h| old.bodies.get(h.body).is_some_and(|b| own(&b.name)));
            match hit.and_then(|_| renamed(old, new, &text, Vec3::ZERO)) {
                Some(n) => {
                    mapped += 1;
                    n
                }
                None => text,
            }
        })
        .collect();
    if mapped == 0 {
        return None;
    }
    faces.sort();
    let tie = edge.tie.map(|k| format!("~{k}")).unwrap_or_default();
    Some(format!("{}{tie}", faces.join("|")))
}

/// The features of the design that pick faces and edges of the linked bodies name them as the
/// history that now builds the bodies does: the Import feature's face names (`F<import>:link:...`)
/// do not exist once it is gone.
/// `now`: those bodies as the history builds them, under the names of `old_bodies` and where
/// those are.
fn rename_picks_of_linked_bodies(next: &mut Session, old: &ModelState, old_bodies: &[&ModelBody], now: &[&ModelBody], ids: &BTreeSet<u64>) {
    let mut features: Vec<(u64, Vec<String>, Vec<String>)> = Vec::new();
    for f in next.doc.features.iter().filter(|f| !ids.contains(&f.id)) {
        if f.face_names.is_empty() && f.edge_names.is_empty() {
            continue;
        }
        let points = f.kind.face_points();
        // A blend's picks are looked for near where they were kept. The places a surface feature
        // keeps only judge what its names find (#37158).
        let blend = matches!(f.kind, FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. } | FeatureKind::Dogbone { .. });
        let near = |i: usize| f.edge_refs.get(i).filter(|_| blend).map_or(Vec3::ZERO, |r| r.min);
        let faces: Vec<String> = f
            .face_names
            .iter()
            .enumerate()
            .map(|(i, n)| linked_rename(old, old_bodies, now, n, points.get(i).copied().unwrap_or(Vec3::ZERO)).unwrap_or_else(|| n.clone()))
            .collect();
        let edges: Vec<String> =
            f.edge_names.iter().enumerate().map(|(i, n)| linked_rename(old, old_bodies, now, n, near(i)).unwrap_or_else(|| n.clone())).collect();
        if faces != f.face_names || edges != f.edge_names {
            features.push((f.id, faces, edges));
        }
    }
    let d = next.doc_mut();
    for (id, faces, edges) in features {
        if let Some(f) = d.features.iter_mut().find(|f| f.id == id) {
            f.face_names = faces;
            f.edge_names = edges;
        }
    }
}

/// A face that a curve of a sketch is made on and that its link keeps by name ([`faces_of_curves`]).
struct CurveFace {
    sketch: u64,
    link: String,
    /// Which side of an intersection curve it is; `None` for a curve made on this face alone.
    side: Option<usize>,
    name: String,
    /// The body it is on, as the sketch finds it, and the point the link keeps, both where the design has them.
    was: ModelBody,
    near: Vec3,
}

/// Body `body` of `state`, a state of `doc`, where the design has its first placement, or the further
/// placement the world calls by this name.
fn as_designed(doc: &Document, state: &ModelState, body: &str) -> Option<ModelBody> {
    let Some(own) = state.body(body) else {
        return solidcraft_doc::world_state(doc, state).ok()?.body(body).cloned();
    };
    let at = doc.component_transform(doc.model_body_component(own));
    let at = doc.model_body_offset(own).map_or(at, |offset| solidcraft_doc::mat_mul(&at, offset));
    state.body_in_frame(own, &at).ok()
}

/// The faces that the curves of the design's sketches keep by name: of a curve made on a face, and of the
/// sides of an intersection curve. Taken before a swap, for [`follow_faces_of_curves`]. A sketch that
/// fails keeps the names it has: it lost a face before.
fn faces_of_curves(s: &Session) -> Vec<CurveFace> {
    let mut out = Vec::new();
    for f in &s.doc.features {
        let FeatureKind::Sketch { sketch, .. } = &f.kind else { continue };
        if s.model.result(f.id).is_some_and(|r| r.error.is_some()) {
            continue;
        }
        for link in &sketch.links {
            let mut kept: Vec<(Option<usize>, &str, Vec3, &str)> = Vec::new();
            if let Some(((body, at), name)) = link.source.on_one_face().zip(link.kept_face()) {
                kept.push((None, body, at, name));
            }
            for (k, (side, name)) in link.source.sides().into_iter().flatten().zip(link.kept_sides()).enumerate() {
                if let (LinkSource::Face { body, at }, Some(name)) = (side, name) {
                    kept.push((Some(k), body, *at, name));
                }
            }
            if kept.is_empty() {
                continue;
            }
            let Some(frame) = crate::cmd::sketch_project::built_frame(&s.doc, f.id) else { continue };
            let state = s.model.state_before(f.id);
            for (side, body, at, name) in kept {
                if let Some(was) = as_designed(&s.doc, &state, body) {
                    let near = solidcraft_doc::apply_point(&frame, at);
                    out.push(CurveFace { sketch: f.id, link: link.id.clone(), side, name: name.to_string(), was, near });
                }
            }
        }
    }
    out
}

/// The body that has the face `kept` now, and the name its link is to keep: the face in the very same place,
/// as another feature builds the body now. `None` where there is none, or none with a name to keep.
fn face_of_curve_now(doc: &Document, state: &ModelState, kept: &CurveFace) -> Option<(String, String)> {
    use solidcraft_doc::naming::{face_on_body, level_face_pick_on_body};
    let body = as_designed(doc, state, &kept.was.name)?;
    // One body in pieces is a body a piece behind a link.
    let pieces = state.bodies.iter().filter(|b| b.feature == body.feature && b.name != body.name);
    let mut now: Vec<ModelBody> = pieces.filter_map(|b| as_designed(doc, state, &b.name)).collect();
    now.insert(0, body);
    let alone = |b: &ModelBody| {
        let mut state = ModelState::default();
        state.bodies.push(b.clone());
        state
    };
    // Looked for from a point clear of the face's edges: the point kept can be on one, as can the nearest
    // point of a face that has moved off it, and the face beside it has that edge too.
    let was = alone(&kept.was);
    let (_, pick) = level_face_pick_on_body(&kept.was, &kept.name, kept.near)?;
    let name = renamed_with(&was, &now.iter().collect::<Vec<_>>(), &kept.name, pick, true)?;
    let (body, index) = now.iter().find_map(|b| Some((b, face_on_body(b, &name, pick)?.0)))?;
    let on = solidcraft_doc::project::Resolved {
        source: LinkSource::Iso { body: body.name.clone(), at: kept.near, dir: String::new() },
        face_index: Some(index),
        ..Default::default()
    };
    let name = solidcraft_doc::project::resolved_curve_face_name(doc, &alone(body), &on)?;
    Some((body.name.clone(), name))
}

/// After a swap the curves of the design's other sketches name their faces as the features do that build
/// the bodies now, in both directions: behind a link, and out of one. The point a link keeps is in the
/// sketch's frame, where the face still is, so it stays. A curve whose face is not found again goes by that
/// point, as one saved without a name does. Called once the design's own features on those bodies find their
/// faces and edges again: until then a body lacks what they make of it. One sketch after the other, as a
/// feature that uses one can make the face that a later one is on.
fn follow_faces_of_curves(next: &mut Session, kept: &[CurveFace]) {
    for faces in kept.chunk_by(|a, b| a.sketch == b.sketch) {
        let Some(sketch) = faces.first().map(|face| face.sketch).filter(|id| next.doc.sketch(*id).is_ok()) else {
            continue; // it went with the history
        };
        let state = next.model.state_before(sketch);
        let has_it = |face: &&CurveFace| {
            let body = as_designed(&next.doc, &state, &face.was.name);
            body.is_some_and(|b| solidcraft_doc::naming::face_on_body(&b, &face.name, face.near).is_some())
        };
        let gone = faces.iter().filter(|face| !has_it(face));
        let moved: Vec<_> = gone.map(|face| (face, face_of_curve_now(&next.doc, &state, face))).collect();
        if moved.is_empty() {
            continue;
        }
        let Ok(sketch) = next.doc_mut().sketch_mut(sketch) else { continue };
        for (face, now) in moved {
            if let Some(link) = sketch.links.iter_mut().find(|link| link.id == face.link) {
                put_on_face(link, face.side, now);
            }
        }
        next.refresh();
    }
}

/// Curve `link`, or its side `side`, is on the face `now` of a body from now on: the body, and the name to
/// keep. With `None` it goes by its point.
fn put_on_face(link: &mut solidcraft_sketch::Link, side: Option<usize>, now: Option<(String, String)>) {
    let (holder, name) = now.unzip();
    let Some(side) = side else {
        if let Some((holder, (body, _))) = holder.zip(link.source.on_one_face_mut()) {
            *body = holder;
        }
        link.keep_face(name);
        return;
    };
    let mut names = link.kept_sides().map(|name| name.map(str::to_string));
    if let Some(kept) = names.get_mut(side) {
        *kept = name;
    }
    if let (Some(holder), Some(LinkSource::Face { body, .. })) = (holder, link.source.sides_mut().into_iter().flatten().nth(side)) {
        *body = holder;
    }
    link.keep_sides(names);
}

/// Which body of a link each body of the design it is made of is, in each of its placements there.
#[derive(Default)]
struct LinkBodies {
    /// What the design shows each body as, by its own name and the way to it.
    shown: BTreeMap<(String, Vec<u64>), String>,
    /// What the design shows each of the link's bodies as, by its name here.
    source: BTreeMap<String, String>,
}

impl LinkBodies {
    /// The bodies of `link` in `s`, whose design is `part`.
    fn of(part: &Session, s: &Session, link: &DesignLink) -> LinkBodies {
        let state = part.model.state();
        let shown =
            part.placed_document().body_frames_with_source(&state).into_iter().map(|(shown, name, _, path, _)| ((name, path), shown)).collect();
        let here = s.doc.feature(link.feature).map(|f| f.body_names.as_slice()).unwrap_or_default();
        LinkBodies { shown, source: here.iter().cloned().zip(link.source_names.iter().cloned()).collect() }
    }

    /// Whether the link's body `here` is the body `name` in its placement `path`, or a piece of it.
    fn is_it(&self, here: &str, name: &str, path: &[u64]) -> bool {
        let (Some(source), Some(shown)) = (self.source.get(here), self.shown.get(&(name.to_string(), path.to_vec()))) else { return false };
        source == shown || solidcraft_doc::disambiguated_body_name_base(source) == Some(shown.as_str())
    }
}

/// Kept measurements of the bodies of `old` that `names` picks, in one of the placements `own` of
/// their component and each `stood` where it was before, measure the bodies `new` picks, which
/// took their places there: the same solid where the design shows it. Where several placements of a
/// part are at one place, that is the body `link` made of the placement measured, else the one of
/// the same name. A body in separate pieces has a body for each piece now: a face or an edge of it is on
/// the one that has it where it was, and the body as a whole is no one body any more, so what
/// measured it is lost. So is one whose face or edge none of them has there. Called once the bodies
/// have the names the command leaves them with: those are stored here, as at the end of every
/// command, since storing them later reads as a rename.
fn rename_measured_bodies(
    s: &mut Session,
    old: &ModelState,
    stood: &[Option<measurements::Stood>],
    names: &dyn Fn(&ModelBody) -> bool,
    new: &dyn Fn(&ModelBody) -> bool,
    own: &BTreeSet<u64>,
    link: &LinkBodies,
) {
    if stood.iter().all(Option::is_none) {
        return;
    }
    s.pin_body_names();
    let state = s.model.state();
    let makers: BTreeMap<&str, u64> = state.bodies.iter().filter(|b| new(b)).map(|b| (b.definition_name(), b.feature)).collect();
    let world = s.world_state().ok();
    let placed = s.placed_document().body_frames_with_source(&state);
    // Each placement of each of the new bodies: as it is shown, the feature that made it, its own
    // name, component, path and frame.
    let now: Vec<_> = placed
        .iter()
        .filter_map(|(shown, name, component, path, frame)| {
            Some((world.as_ref()?.body(shown)?, *makers.get(name.as_str())?, name, *component, path, frame))
        })
        .collect();
    let timeline = Timeline::of(s);
    // Each body measured is compared once in each placement: that takes the measure of both.
    let mut same: BTreeMap<(String, Vec<u64>), Option<usize>> = BTreeMap::new();
    measurements::follow(s, stood, |item, was| {
        if !old.body(&was.body).is_some_and(names) {
            return;
        }
        let Some(inside) = was.path.iter().position(|o| own.contains(o)).and_then(|i| was.path.get(..=i)) else { return };
        let mut here: Vec<usize> = (0..now.len()).filter(|i| now.get(*i).is_some_and(|(.., path, _)| path.starts_with(inside))).collect();
        let below = was.path.get(inside.len()..).unwrap_or_default();
        here.sort_by_key(|i| now.get(*i).map(|(_, _, name, ..)| (!link.is_it(name.as_str(), &was.body, below), **name != was.body)));
        let is_it = |i: &usize| now.get(*i).is_some_and(|(b, ..)| same_where_shown(&was.shown, b));
        let whole = *same.entry((was.body.clone(), was.path.clone())).or_insert_with(|| here.iter().copied().find(is_it));
        let found = if was.name.is_empty() {
            whole.map(|i| (i, None))
        } else {
            let near = solidcraft_doc::apply_point(&was.frame, was.at.unwrap_or(Vec3::ZERO));
            let mut alone = ModelState::default();
            alone.bodies.push(was.shown.clone());
            let named = |i: usize| {
                let b = now.get(i)?.0;
                let name = match was.edge {
                    Some(edge) => same_edge(&was.shown, edge, b).and_then(|e| markups::edge_face_names(b).get(e).cloned()).filter(|n| !n.is_empty()),
                    None => renamed_with(&alone, &[b], &was.name, near, true),
                };
                name.map(|name| (i, Some((name, near))))
            };
            whole.into_iter().chain(here.into_iter().filter(|i| Some(*i) != whole)).find_map(named)
        };
        let Some(((_, maker, name, component, path, frame), picked)) = found.and_then(|(i, picked)| Some((now.get(i)?, picked))) else {
            item.gone = true;
            return;
        };
        (item.body, item.maker, item.component, item.path, item.gone) = ((*name).clone(), *maker, *component, (*path).clone(), false);
        if let Some((name, near)) = picked {
            item.name = name;
            let own =
                if **frame == was.frame { was.at } else { solidcraft_doc::mat_inverse(frame).map(|back| solidcraft_doc::apply_point(&back, near)) };
            item.at = own.and_then(|at| timeline.made_at(&item.body, item.maker, at)).map(|at| [at.x, at.y, at.z]);
        }
    });
}

/// The edge `edge` of `a` on `b`, where it is there: the one edge of `b` that goes through the middle
/// of that one, and that one through its middle, by their exact curves. The display lines can't
/// tell: beside a chord of one circle runs the next circle.
fn same_edge(a: &ModelBody, edge: usize, b: &ModelBody) -> Option<usize> {
    let middle = |b: &ModelBody, e: usize| solidcraft_kernel::edge_middle(&b.body, e).ok().flatten();
    let off = |b: &ModelBody, e: usize, p: Vec3| {
        let d = solidcraft_kernel::edge_closest_point(&b.body, e, p).ok().flatten().map(|q| q.dist(p));
        d.filter(|d| *d <= at_point_tolerance(b))
    };
    let was = middle(a, edge)?;
    let both = |e: usize| Some((off(b, e, was)?.max(off(a, edge, middle(b, e)?)?), e));
    let mut there: Vec<(f64, usize)> = (0..b.body.topology().edge_count()).filter_map(both).collect();
    there.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (d, e) = *there.first()?;
    markups::told_apart(d, there.get(1).map(|n| n.0)).then_some(e)
}

/// Whether two bodies are the same solid where the design shows them.
fn same_where_shown(a: &ModelBody, b: &ModelBody) -> bool {
    a.body.is_mesh() == b.body.is_mesh() && (a.body.same(&b.body) || same_record(&a.body, &b.body) || same_solid(&a.body, &b.body).unwrap_or(false))
}

/// The references the design's drawings keep to the linked bodies `old_bodies` (dimensions,
/// balloons, notes and the like) follow them to the features of the history that build them now
/// (#43002): the body keeps its name, but another feature makes it and names its faces and edges,
/// and a body the history puts in a component of the part is placed through that one too. `matched`
/// has the placement each of them is now, `now` the bodies there, in that order. `s` is
/// the design before, `comp` the linked component. Undo and Redo follow it too
/// ([`solidcraft_doc::Document::remake_drawing_references`]). Returns each drawing with references
/// that still read lost, and how many: those whose face or edge the history doesn't build, or
/// whose body is a further placement of another now, with no name of its own.
fn follow_drawings(
    next: &mut Session,
    s: &Session,
    comp: u64,
    old: &ModelState,
    matched: &[(&ModelBody, &PlacedBody)],
    now: &[&ModelBody],
) -> Vec<(String, usize)> {
    use solidcraft_doc::drawing::remade::{RemadeBody, names_used};
    if next.doc.drawings.is_empty() {
        return Vec::new();
    }
    let placements: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.component == comp).map(|o| o.id).collect();
    let old_bodies: Vec<&ModelBody> = matched.iter().map(|(was, _)| *was).collect();
    let mut remade = Vec::new();
    for ((was, placed), new) in matched.iter().zip(now).filter(|((was, _), _)| !was.body.is_mesh()) {
        let mut used: Vec<String> = Vec::new();
        for drawing in &next.doc.drawings {
            for name in names_used(drawing, &was.name, was.feature, &placements) {
                if !used.contains(&name) {
                    used.push(name);
                }
            }
        }
        if used.is_empty() {
            continue;
        }
        // The names of a further placement follow none, so its references read lost and are counted.
        let names = if placed.first {
            used.iter().filter_map(|n| Some((n.clone(), linked_rename(old, &old_bodies, now, n, Vec3::ZERO)?))).collect()
        } else {
            Vec::new()
        };
        remade.push(RemadeBody {
            body: was.name.clone(),
            placements: placements.clone(),
            from: was.feature,
            to: new.feature,
            below: placed.path.clone(),
            names,
        });
    }
    if remade.is_empty() {
        return Vec::new();
    }
    next.doc_mut().remake_drawing_references(remade)
}

/// What the splits, cuts and joins of the design record of the piece of a linked body that keeps its
/// name (`Feature::name_kept_by`) names the body's feature and its faces as the history that now builds
/// the body does. `s` is the design before. One at a time: a later one may be on a piece of an earlier.
fn rename_kept_pieces(next: &mut Session, s: &Session, ids: &BTreeSet<u64>) {
    // An Unstitch names its pieces by the faces' names of before: it counts them, as they are all there
    // under the names stored in their order, until the edit ends and stores today's (#46046).
    let unstitched: Vec<u64> = next.doc.features.iter().filter(|f| !ids.contains(&f.id) && !f.pieces_by_face.is_empty()).map(|f| f.id).collect();
    for id in &unstitched {
        if let Some(f) = next.doc_mut().feature_mut(*id) {
            f.pieces_by_face.clear();
        }
    }
    if !unstitched.is_empty() {
        next.refresh();
    }
    let recorded = |f: &&solidcraft_doc::Feature| !ids.contains(&f.id) && f.name_kept_by.as_ref().is_some_and(|record| !record.is_empty());
    let features: Vec<u64> = next.doc.features.iter().filter(recorded).map(|f| f.id).collect();
    for id in features {
        let Some(f) = next.doc.feature(id) else { continue };
        let Some(record) = &f.name_kept_by else { continue };
        let split = match &f.kind {
            FeatureKind::Split { body, .. } => Some(body.as_ref()),
            _ => None,
        };
        let (was, now) = (s.model.state_before(id), next.model.state_before(id));
        let mut moved: Vec<(u64, String)> = Vec::new();
        for (maker, piece) in record {
            let mut found: BTreeMap<u64, String> = BTreeMap::new();
            for old in was.bodies.iter().filter(|b| split.map_or(b.feature == *maker, |body| b.name == body)) {
                let Some(new) = now.body(&old.name).filter(|b| ids.contains(&b.feature)) else { continue };
                // Of several bodies one feature made, the one that has the face tells its name.
                match renamed_piece(&was, old, new, piece) {
                    Some(name) => _ = found.insert(new.feature, name),
                    None => _ = found.entry(new.feature).or_insert_with(|| piece.clone()),
                }
            }
            if found.is_empty() {
                moved.push((*maker, piece.clone()));
            }
            moved.extend(found);
        }
        if moved == *record {
            continue;
        }
        if let Some(f) = next.doc_mut().feature_mut(id) {
            f.name_kept_by = Some(moved);
        }
        next.refresh();
    }
}

/// `piece`, what a record says of a piece of body `old` of `was`, with the faces of `old` it names
/// called as they are on `new`. `None` when it names none of them.
fn renamed_piece(was: &ModelState, old: &ModelBody, new: &ModelBody, piece: &str) -> Option<String> {
    use solidcraft_doc::naming::{face_names, strip_piece};
    let faces: BTreeMap<String, Option<String>> = face_names(old)
        .iter()
        .filter(|name| !name.is_empty() && piece.contains(strip_piece(name)))
        .filter_map(|name| Some((name.clone(), Some(renamed(was, &[new], name, Vec3::ZERO)?))))
        .collect();
    // A split, a join, and a cut beside the face it made (#43524), record a face of the body,
    // without the number of its piece.
    if let Some(face) = faces.iter().filter(|(name, _)| strip_piece(name) == piece).find_map(|(_, now)| now.as_deref()) {
        return Some(strip_piece(face).to_string());
    }
    // A cut records a face it made, which may be told from others by faces of the body.
    let (no_ids, no_bodies) = (BTreeMap::new(), BTreeMap::new());
    solidcraft_doc::remap_topology_faces(piece, &no_ids, &no_bodies, &faces).ok().filter(|now| now != piece)
}

/// Joints on the placements `own` name faces of features that are gone: give them the names of
/// the same faces of the linked bodies (Import feature `import`).
pub(super) fn rename_joint_faces(s: &mut Session, old: &ModelState, import: u64, own: &BTreeSet<u64>) {
    {
        let state = s.model.state();
        let linked: Vec<&ModelBody> = state.bodies.iter().filter(|b| b.feature == import).collect();
        rename_joint_faces_on(s, old, &linked, own, false, None);
    }
    rename_lost_corners(s, old);
}

/// A component's history that becomes one import can bring the parts after it back under the naming
/// limit, where their faces have names and not only numbers. A joint origin on a corner of such a
/// part that no longer finds the corner's other edge takes the name that edge has now.
fn rename_lost_corners(s: &mut Session, old: &ModelState) {
    use solidcraft_doc::joints::{self, JointOrigin, Snap};
    let state = s.model.state();
    let doc = &s.doc;
    let fix = |o: &mut JointOrigin| {
        if !matches!(o.snap, Snap::Edge { corner: Some(_), .. }) || joints::resolve_origin(doc, &state, o).is_ok() {
            return;
        }
        if let Snap::Edge { corner: Some(name), .. } = &mut o.snap
            && let Some(now) = joints::renumbered_corner(old, &state, name)
        {
            *name = now;
        }
    };
    let mut asm = doc.assembly.clone();
    for j in &mut asm.joints {
        fix(&mut j.a);
        fix(&mut j.b);
    }
    for o in &mut asm.origins {
        fix(&mut o.origin);
    }
    if asm != doc.assembly {
        s.doc_mut().assembly = asm;
        super::super::joints::resolve(s);
    }
}

/// The joints and joint origins on the placements `own` that no longer find their face or edge
/// on the bodies of Import feature `import` (the linked design names it otherwise now: its
/// feature was made again, a STEP imported again) take the name of the face or edge at the same
/// place, as [`rename_joint_faces`] gives them, but only a face that holds the point the old face
/// had (see [`renamed_with`]). One that still finds its face is left as it is, and one with no
/// face at that place (none there, or one that moved) stays in error. Returns the names of those
/// moved.
pub(super) fn recover_lost_joint_faces(s: &mut Session, old: &ModelState, import: u64, own: &BTreeSet<u64>) -> Vec<String> {
    let state = s.model.state();
    let linked: Vec<&ModelBody> = state.bodies.iter().filter(|b| b.feature == import).collect();
    rename_joint_faces_on(s, old, &linked, own, true, None)
}

/// The motion link `l` of `doc`, by its joints.
fn link_name(doc: &Document, l: &solidcraft_doc::joints::MotionLink) -> String {
    let joint_name = |id: u64| doc.assembly.joints.iter().find(|j| j.id == id).map_or_else(|| format!("#{id}"), |j| j.name.clone());
    format!("motion link {} -> {}", joint_name(l.a), joint_name(l.b))
}

/// The motion links of `now` whose gear or rack circle, roller, or cam tip or profile gave them
/// their motion in the design `before` (`old`: its model), and does not any more, or gives
/// another one.
fn lost_couplings(before: &Document, old: &ModelState, now: &Session) -> Vec<String> {
    use solidcraft_doc::joints::coupling_values;
    let same = |a: f64, b: f64| (a - b).abs() <= 1e-3 * (1e-3 + a.abs());
    let state = now.model.state();
    let mut lost = Vec::new();
    for was in before.assembly.links.iter().filter(|l| l.coupling.is_some()) {
        let Some(Ok((ratio, lift))) = coupling_values(before, old, was) else { continue };
        let key = (was.a, was.ia, was.b, was.ib);
        let Some(link) = now.doc.assembly.links.iter().find(|l| (l.a, l.ia, l.b, l.ib) == key) else { continue };
        // A cam's lift is compared as a whole: near a turning point its samples are near 0.
        let kept = coupling_values(&now.doc, &state, link).is_some_and(|v| {
            v.is_ok_and(|(r, l)| {
                let reach = lift.iter().fold(1.0_f64, |m, v| m.max(v.abs()));
                same(ratio, r) && l.len() == lift.len() && l.iter().zip(&lift).all(|(a, b)| (a - b).abs() <= 1e-3 * reach)
            })
        });
        if !kept {
            lost.push(link_name(before, was));
        }
    }
    lost
}

/// [`rename_joint_faces`] onto the bodies `linked`; with `lost_only`, only for the origins that
/// no longer resolve. With `held`, the design as it was with `old` for its model, a side or origin
/// on a face or edge that its new name doesn't find where it stood (the part that has the face is
/// placed inside the component now), or the tip of a cam's follower, becomes a frame there, as a
/// link that starts to keep its design's components makes it, and is added to the list. Returns
/// the joints, joint origins and motion links whose names changed.
fn rename_joint_faces_on(
    s: &mut Session,
    old: &ModelState,
    linked: &[&ModelBody],
    own: &BTreeSet<u64>,
    lost_only: bool,
    held: Option<(&Document, &mut Vec<String>)>,
) -> Vec<String> {
    use solidcraft_doc::joints::{Coupling, JointOrigin, Size, Snap, cam::CamProfile};
    let state = s.model.state();
    // Recovering a lost origin takes only a face or edge where the old one was: one that moved
    // is not it, and the joint stays in error.
    let rename = |name: &mut String, near: Vec3| {
        if let Some(new) = renamed_with(old, linked, name, near, lost_only) {
            *name = new;
        }
    };
    let doc = s.doc.clone();
    let resolves = |o: &JointOrigin| solidcraft_doc::joints::resolve_origin(&doc, &state, o).is_ok();
    let fix = |o: &mut JointOrigin| {
        if own.contains(&o.part()) && !(lost_only && resolves(o)) {
            let near = match &o.snap {
                Snap::FaceCenter { pick, .. } | Snap::CircleCenter { pick, .. } | Snap::Edge { pick, .. } => *pick,
                _ => Vec3::ZERO,
            };
            for name in o.snap.face_names_mut() {
                rename(name, near);
            }
        }
    };
    let mut asm = s.doc.assembly.clone();
    for j in &mut asm.joints {
        fix(&mut j.a);
        fix(&mut j.b);
    }
    for o in &mut asm.origins {
        fix(&mut o.origin);
    }
    for coupling in asm.links.iter_mut().filter_map(|l| l.coupling.as_mut()) {
        for size in coupling.sizes_mut() {
            if let Size::Circle(o) = size {
                fix(o);
            }
        }
        if let Coupling::Cam(cam) = coupling {
            if let Some(tip) = &mut cam.tip {
                fix(tip);
            }
            if let CamProfile::Edges { occurrence, names, .. } = &mut cam.profile
                && own.contains(occurrence)
            {
                for name in names.iter_mut() {
                    if !(lost_only && linked.iter().any(|b| solidcraft_doc::naming::find_edge(b, name, Vec3::ZERO).is_ok())) {
                        rename(name, Vec3::ZERO);
                    }
                }
            }
        }
    }
    if let Some((before, held)) = held {
        let hold = |o: &mut JointOrigin, was: &JointOrigin| {
            let on_geometry = matches!(was.snap, Snap::FaceCenter { .. } | Snap::CircleCenter { .. } | Snap::Edge { .. } | Snap::BetweenFaces { .. });
            if !on_geometry || !own.contains(&was.part()) {
                return false;
            }
            let Ok(stood) = solidcraft_doc::joints::resolve_origin(before, old, was) else { return false };
            let there = solidcraft_doc::joints::resolve_origin(&doc, &state, o).is_ok_and(|now| {
                let (shift, tilt) = super::frame_deviation(&stood, &now);
                shift <= super::RELINK_SHIFT_TOL_MM && tilt <= super::RELINK_ANGLE_TOL_DEG
            });
            if !there {
                *o = JointOrigin::new(was.occurrence, solidcraft_doc::joints::frame_snap(&stood));
            }
            !there
        };
        for (j, was) in asm.joints.iter_mut().zip(&doc.assembly.joints) {
            let (a, b) = (hold(&mut j.a, &was.a), hold(&mut j.b, &was.b));
            if a || b {
                held.push(format!("joint {}", j.name));
            }
        }
        for (l, was) in asm.links.iter_mut().zip(&doc.assembly.links) {
            if let (Some(Coupling::Cam(cam)), Some(Coupling::Cam(was))) = (&mut l.coupling, &was.coupling)
                && let (Some(tip), Some(was)) = (&mut cam.tip, &was.tip)
                && hold(tip, was)
            {
                held.push(format!("the cam follower's tip of {}", link_name(&doc, l)));
            }
        }
        for (o, was) in asm.origins.iter_mut().zip(&doc.assembly.origins) {
            if hold(&mut o.origin, &was.origin) {
                held.push(format!("joint origin {}", o.name));
            }
        }
    }
    let joints = asm.joints.iter().filter(|j| doc.assembly.joints.iter().any(|was| was.id == j.id && was != *j)).map(|j| format!("joint {}", j.name));
    let origins = asm.origins.iter().filter(|o| !doc.assembly.origins.iter().any(|was| was == *o)).map(|o| format!("joint origin {}", o.name));
    // A motion link whose gear or rack circle, cam tip or cam profile was renamed, by its joints.
    let links = asm.links.iter().zip(&doc.assembly.links).filter(|(now, was)| now != was).map(|(l, _)| link_name(&doc, l));
    let moved: Vec<String> = joints.chain(origins).chain(links).collect();
    // Let go of the copy before the design is written, so it is not copied again.
    drop(doc);
    if asm != s.doc.assembly {
        s.doc_mut().assembly = asm;
        super::super::joints::resolve(s);
    }
    moved
}

/// A component that can leave the design, and what goes with it.
struct Scope {
    comp: u64,
    name: String,
    /// The component and its subcomponents.
    subtree: BTreeSet<u64>,
    children: Vec<u64>,
    /// The component's own placements.
    own: BTreeSet<u64>,
    /// The placements of its subcomponents.
    inner: BTreeSet<u64>,
    /// Its features and its subcomponents', and the features outside that built its bodies, with the
    /// sketches drawn on those bodies: they all leave this design.
    inside: BTreeSet<u64>,
    /// The other sketches outside that those features use, and the Import features of the linked
    /// parts that go along ([`Scope::along`]): copied to the new design, kept here.
    carried: BTreeSet<u64>,
    /// The features outside that built its bodies.
    pulled: BTreeSet<u64>,
    /// Its bodies and its subcomponents'.
    bodies: BTreeSet<String>,
    /// The component of every body of the design.
    owners: BTreeMap<String, u64>,
    /// Placements in this design to placements in its own: the subcomponents' keep their ids, and
    /// the component's own, when it has only one, becomes the new design's root.
    occurrences: BTreeMap<u64, u64>,
    /// Linked parts placed inside the component and also elsewhere: they go into the new design
    /// as links of their own, with their placements inside it, and stay here for the others.
    along: BTreeSet<u64>,
    /// Their bodies.
    along_bodies: BTreeSet<String>,
    /// Linked parts defined inside the component and placed outside it too: they stay here,
    /// moved up to the component's parent.
    stay: BTreeSet<u64>,
}

impl Scope {
    /// Whether body `name` goes with the component: its own, or one of a linked part placed in it.
    fn has(&self, name: &str) -> bool {
        self.bodies.contains(name) || self.along_bodies.contains(name)
    }
}

/// Whether component `c` is a linked part that can be placed in two designs at once: a link to a
/// design or STEP file that keeps no components of its own here, with nothing defined or placed
/// inside it.
fn shareable(s: &Session, c: u64) -> bool {
    let doc = &s.doc;
    doc.links.get(&c).is_some_and(|link| {
        // A link can follow its file's structure even while that file has no children.
        !link.path.trim().is_empty() && link.tree.as_ref().is_none_or(|tree| *tree == Default::default())
    }) && !doc.parts.contains_key(&c)
        && !doc.components.iter().any(|k| k.parent == c)
        && !doc.occurrences.iter().any(|o| o.parent == c)
        && super::kept_component_refusal(s, c).is_none()
}

/// The bodies `after` has that `before` did not have the same, and those it lost: what a feature
/// built, changed, moved to another component or used up.
pub(in crate::cmd) fn touched(doc: &Document, before: &ModelState, after: &ModelState) -> BTreeSet<String> {
    // Each state's bodies by name, the first of a name kept, as `ModelState::body` finds it: a
    // search along the state for every body made each call cost the square of the bodies.
    fn by_name(state: &ModelState) -> std::collections::HashMap<&str, &ModelBody> {
        let mut named = std::collections::HashMap::new();
        for b in &state.bodies {
            named.entry(b.name.as_str()).or_insert(b);
        }
        named
    }
    #[cfg(test)]
    tests::BODIES_INDEXED.with(|n| n.set(n.get() + before.bodies.len() + after.bodies.len()));
    let (was, now) = (by_name(before), by_name(after));
    let mut out: BTreeSet<String> = before.bodies.iter().filter(|b| !now.contains_key(b.name.as_str())).map(|b| b.name.clone()).collect();
    for b in &after.bodies {
        let same = was.get(b.name.as_str()).is_some_and(|old| old.body.same(&b.body) && doc.model_body_component(old) == doc.model_body_component(b));
        if !same {
            out.insert(b.name.clone());
        }
    }
    out
}

/// The features outside a component (`inside` are its own) that built, changed or moved in
/// `wanted`, its bodies built outside it, back to where they started; or the feature that also
/// builds or changes a body that stays outside, which keeps the history from going along.
fn history_from_outside(
    s: &Session,
    inside: &BTreeSet<u64>,
    mut wanted: BTreeSet<String>,
    owned: &dyn Fn(&str) -> bool,
    name: &str,
    cmd: &str,
) -> Result<BTreeSet<u64>> {
    let empty = ModelState::default();
    let mut steps: Vec<(&solidcraft_doc::Feature, BTreeSet<String>)> = Vec::new();
    let mut before: &ModelState = &empty;
    for f in &s.doc.features {
        let Some(r) = s.model.result(f.id) else { continue };
        steps.push((f, touched(&s.doc, before, &r.state)));
        before = &r.state;
    }
    let state = s.model.state();
    let mut pulled = BTreeSet::new();
    for (f, t) in steps.iter().rev() {
        if !t.iter().any(|b| wanted.contains(b)) {
            continue;
        }
        if inside.contains(&f.id) {
            // Already going; a body it used up from outside is checked where that was built
            wanted.extend(t.iter().filter(|b| state.body(b).is_none()).cloned());
            continue;
        }
        if let Some(other) = t.iter().find(|b| state.body(b).is_some() && !owned(b)) {
            let mine = t.iter().find(|b| wanted.contains(*b)).cloned().unwrap_or_default();
            return Err(bad(cmd, format!("{} builds body {mine} of {name} and also body {other} outside it, so it can't go with {name}", f.name)));
        }
        pulled.insert(f.id);
        wanted.extend(t.iter().cloned());
    }
    Ok(pulled)
}

/// Of `sketches`, the sketches outside that the features `leaving` use, those that read a body they
/// built: drawn on a face, or projecting from a body that `leaves`, or from another such sketch. One
/// that a feature staying here uses too, or a picture that is not in `subtree` follows, is not among
/// them.
fn sketches_on_bodies(
    doc: &Document,
    subtree: &BTreeSet<u64>,
    leaving: &BTreeSet<u64>,
    sketches: &BTreeSet<u64>,
    leaves: &dyn Fn(&str) -> bool,
) -> BTreeSet<u64> {
    let projected = |f: &solidcraft_doc::Feature| -> Vec<LinkSource> {
        match &f.kind {
            FeatureKind::Sketch { sketch, .. } => sketch.links.iter().filter(|link| !link.frozen).map(|link| link.source.clone()).collect(),
            _ => Vec::new(),
        }
    };
    // The sketches a feature uses, or projects from
    let used_by = |f: &solidcraft_doc::Feature| -> BTreeSet<u64> {
        let from = projected(f).iter().filter_map(|source| solidcraft_doc::project::source_sketches(source).ok()).flatten().collect::<Vec<_>>();
        f.kind.input_sketches().into_iter().chain(from).collect()
    };
    let reads_body = |source: &LinkSource| {
        source.bodies().into_iter().any(leaves) || matches!(source, LinkSource::FeatureBodies { feature } if leaving.contains(feature))
    };
    let mut found: BTreeSet<u64> = BTreeSet::new();
    // In timeline order, so a sketch comes after the ones it projects from
    for f in doc.features.iter().filter(|f| sketches.contains(&f.id)) {
        if !face_anchors(f).is_empty() || projected(f).iter().any(reads_body) || !used_by(f).is_disjoint(&found) {
            found.insert(f.id);
        }
    }
    let pictures = doc.canvases.iter().filter(|c| !subtree.contains(&c.component));
    let followed: BTreeSet<u64> = pictures.filter_map(|c| c.anchor.as_ref()).map(|anchor| anchor.sketch).collect();
    found.retain(|id| !followed.contains(id));
    while !found.is_empty() {
        let staying = doc.features.iter().filter(|f| !leaving.contains(&f.id) && !found.contains(&f.id));
        let used: BTreeSet<u64> = staying.flat_map(used_by).filter(|id| found.contains(id)).collect();
        if used.is_empty() {
            break;
        }
        found.retain(|id| !used.contains(id));
    }
    found
}

/// The last feature that put body `body` in another component.
fn mover(s: &Session, body: &str) -> Option<String> {
    let mut found = None;
    let mut was = None;
    for f in &s.doc.features {
        let Some(r) = s.model.result(f.id) else { continue };
        let now = r.state.body(body).map(|b| s.doc.model_body_component(b));
        if was.is_some() && now.is_some() && now != was {
            found = Some(f.name.clone());
        }
        was = now.or(was);
    }
    found
}

/// The faces a feature attaches to: the plane it is built on, and the planes of its frame parts.
pub(super) fn face_anchors(f: &solidcraft_doc::Feature) -> Vec<&solidcraft_doc::FaceAnchor> {
    use crate::cmd::sketch::face::anchor;
    let mut out = Vec::new();
    match &f.kind {
        FeatureKind::Sketch { plane, .. }
        | FeatureKind::ConstructionPlane { plane }
        | FeatureKind::FramePlate { plane, .. }
        | FeatureKind::Mirror { plane, .. } => out.extend(anchor(plane)),
        FeatureKind::Revolve { to_ref: Some(ObjectRef(GeoRef::Plane { plane })), .. } => out.extend(anchor(plane)),
        FeatureKind::FrameEndCap { ends, .. } => out.extend(ends.iter().filter_map(|end| anchor(&end.plane))),
        FeatureKind::FrameEndPlate { ends, .. } => out.extend(ends.iter().filter_map(|end| anchor(&end.plane))),
        FeatureKind::FrameJointPlate { joints, .. } => out.extend(joints.iter().filter_map(|joint| anchor(&joint.plane))),
        FeatureKind::FrameGusset { supports, .. } => out.extend(supports.iter().filter_map(|support| anchor(&support.plane))),
        FeatureKind::FrameTrim { to, .. } => out.extend(to.iter().filter_map(|target| match target {
            solidcraft_doc::frame::TrimTarget::Plane { plane } => anchor(plane),
            _ => None,
        })),
        _ => {}
    }
    out
}

/// The planes [`face_anchors`] reads, to change.
pub(super) fn attached_planes(kind: &mut FeatureKind) -> Vec<&mut PlaneRef> {
    match kind {
        FeatureKind::Sketch { plane, .. }
        | FeatureKind::ConstructionPlane { plane }
        | FeatureKind::FramePlate { plane, .. }
        | FeatureKind::Mirror { plane, .. }
        | FeatureKind::Revolve { to_ref: Some(ObjectRef(GeoRef::Plane { plane })), .. } => vec![plane],
        FeatureKind::FrameEndCap { ends, .. } => ends.iter_mut().map(|end| &mut end.plane).collect(),
        FeatureKind::FrameEndPlate { ends, .. } => ends.iter_mut().map(|end| &mut end.plane).collect(),
        FeatureKind::FrameJointPlate { joints, .. } => joints.iter_mut().map(|joint| &mut joint.plane).collect(),
        FeatureKind::FrameGusset { supports, .. } => supports.iter_mut().map(|support| &mut support.plane).collect(),
        FeatureKind::FrameTrim { to, .. } => to
            .iter_mut()
            .filter_map(|target| match target {
                solidcraft_doc::frame::TrimTarget::Plane { plane } => Some(plane),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The construction plane a plane is, or is derived from by moving or turning it.
fn construction_under(plane: &PlaneRef) -> Option<u64> {
    match plane {
        PlaneRef::Construction { feature, .. } => Some(**feature),
        PlaneRef::Offset { base, .. }
        | PlaneRef::Attached { base, .. }
        | PlaneRef::ThroughPoint { base, .. }
        | PlaneRef::AtAngle { base, .. }
        | PlaneRef::Flipped { base, .. } => construction_under(base),
        _ => None,
    }
}

/// Adds to `subtree` the components made outside it that are placed only inside it, with what
/// was made in them. Moving placements in one at a time moves a component's definition only once
/// all of them are in, so deleting the last one left outside keeps it where it was made, though
/// it is no longer placed anywhere else. A linked part that can be shared goes along as a link.
fn placed_only_inside(s: &Session, comp: u64, subtree: &mut BTreeSet<u64>) {
    let doc = &s.doc;
    loop {
        let mut only_inside: BTreeMap<u64, bool> = BTreeMap::new();
        for o in doc.occurrences.iter().filter(|o| !subtree.contains(&o.component)) {
            *only_inside.entry(o.component).or_insert(true) &= subtree.contains(&o.parent);
        }
        let adopted: Vec<u64> =
            only_inside.into_iter().filter(|(c, only)| *only && !doc.component_within(comp, *c) && !shareable(s, *c)).map(|(c, _)| c).collect();
        if adopted.is_empty() {
            return;
        }
        subtree.extend(doc.components.iter().filter(|c| adopted.iter().any(|a| doc.component_within(c.id, *a))).map(|c| c.id));
        subtree.extend(adopted);
    }
}

/// What goes with component `comp`, or why it can't go on its own.
fn scope(s: &Session, comp: u64, cmd: &str) -> Result<Scope> {
    let source = &s.doc;
    let name = source.components.iter().find(|c| c.id == comp).map(|c| c.name.clone()).ok_or_else(|| bad(cmd, "pick a component, not the design"))?;
    if let Some(link) = source.links.get(&comp) {
        // Replace with Link would swap a link for a link: Relink Source changes its file, for a
        // design's link only (it refuses an imported file's).
        let relink = if cmd == "component.replace_with_link" && link.is_design() {
            ": to point it at another file, use Relink Source (component.relink)"
        } else {
            ""
        };
        return Err(bad(cmd, format!("{name} is linked to a design file already{relink}")));
    }
    if let Some(why) = super::kept_component_refusal(s, comp) {
        return Err(bad(cmd, why));
    }
    if source.parts.contains_key(&comp) {
        return Err(bad(cmd, format!("{name} is a standard part")));
    }
    if source.marker.is_some_and(|m| m < source.features.len()) {
        return Err(bad(cmd, "move the timeline marker to the end first"));
    }
    if !s.uncaptured_moves().is_empty() {
        return Err(bad(cmd, "capture or revert the moved components first"));
    }
    let mut subtree: BTreeSet<u64> = source.components.iter().filter(|c| source.component_within(c.id, comp)).map(|c| c.id).collect();
    placed_only_inside(s, comp, &mut subtree);
    if let Some(why) = super::flexible_inside_refusal(s, &subtree) {
        return Err(bad(cmd, why));
    }
    let own: BTreeSet<u64> = source.occurrences.iter().filter(|o| o.component == comp).map(|o| o.id).collect();
    let inner: BTreeSet<u64> = source.occurrences.iter().filter(|o| subtree.contains(&o.parent)).map(|o| o.id).collect();
    let part_name = |c: u64, or: &str| source.components.iter().find(|x| x.id == c).map_or(or.to_string(), |x| x.name.clone());
    // A linked part placed inside and outside goes along as a link of its own and stays here: one
    // file, placed in both designs. Anything else would have to be in two places at once.
    let placed_out = |o: &&solidcraft_doc::Occurrence| o.component != comp && subtree.contains(&o.component) && !subtree.contains(&o.parent);
    let placed_in = |o: &&solidcraft_doc::Occurrence| subtree.contains(&o.parent) && !subtree.contains(&o.component);
    if let Some(o) = source.occurrences.iter().filter(placed_out).find(|o| !shareable(s, o.component)) {
        return Err(bad(
            cmd,
            format!(
                "{} is placed outside {name} too: extract {} to a file of its own first, and it goes with {name} as a link",
                o.name,
                part_name(o.component, &o.name)
            ),
        ));
    }
    // A component placed inside and outside keeps its parent outside, so it would be left out of
    // the new design and the placement inside lost
    if let Some(o) = source.occurrences.iter().filter(placed_in).find(|o| !shareable(s, o.component)) {
        let shared = part_name(o.component, &o.name);
        return Err(bad(
            cmd,
            format!(
                "{shared} is placed inside {name} and elsewhere in the design, so it can't go with {name}: extract {shared} to a file of its own first, and it goes with {name} as a link"
            ),
        ));
    }
    let stay: BTreeSet<u64> = source.occurrences.iter().filter(placed_out).map(|o| o.component).collect();
    subtree.retain(|c| !stay.contains(c));
    let along: BTreeSet<u64> =
        source.occurrences.iter().filter(|o| subtree.contains(&o.parent) && !subtree.contains(&o.component)).map(|o| o.component).collect();
    let children: Vec<u64> = subtree.iter().copied().filter(|c| *c != comp).collect();
    let along_features: BTreeSet<u64> = along.iter().filter_map(|c| source.links.get(c).map(|link| link.feature)).collect();
    // Only the shared file's Import can live in both designs. A feature added to the linked
    // component in this assembly has local history, even if it currently produces no body.
    if let Some(f) = source.features.iter().find(|f| along.contains(&f.component) && !along_features.contains(&f.id)) {
        let part = part_name(f.component, &name);
        return Err(bad(cmd, format!("linked part {part} has local feature {}, so its history can't be shared with {name}", f.name)));
    }
    let mut inside: BTreeSet<u64> = source.features.iter().filter(|f| subtree.contains(&f.component)).map(|f| f.id).collect();
    let state = s.model.state();
    let owners: BTreeMap<String, u64> = state.bodies.iter().map(|b| (b.name.clone(), source.model_body_component(b))).collect();
    let owned = |b: &str| owners.get(b).is_some_and(|c| subtree.contains(c));
    let built_outside: BTreeSet<String> =
        state.bodies.iter().filter(|b| owned(&b.name) && !inside.contains(&b.feature)).map(|b| b.name.clone()).collect();
    let pulled = if built_outside.is_empty() { BTreeSet::new() } else { history_from_outside(s, &inside, built_outside, &owned, &name, cmd)? };
    inside.extend(pulled.iter().copied());
    let mut carried = BTreeSet::new();
    let mut todo: Vec<u64> = pulled.iter().flat_map(|id| source.feature(*id).map(|f| f.kind.input_sketches()).unwrap_or_default()).collect();
    while let Some(id) = todo.pop() {
        if !inside.contains(&id) && carried.insert(id) {
            todo.extend(source.feature(id).map(|f| f.kind.input_sketches()).unwrap_or_default());
        }
    }
    // A sketch drawn on a body that was moved in, or projecting from it, leaves with that body's
    // history, unless something that stays uses it.
    for id in sketches_on_bodies(source, &subtree, &inside, &carried, &|b| !owners.contains_key(b) || owned(b)) {
        carried.remove(&id);
        inside.insert(id);
    }
    // The Import features of the linked parts that go along are copied too, and kept here
    carried.extend(along_features.iter().copied());
    if let Some(f) = source.features.iter().find(|f| inside.contains(&f.id) && s.model.result(f.id).is_some_and(|r| r.error.is_some())) {
        return Err(bad(cmd, format!("{} fails; fix it first", f.name)));
    }
    if let Some(f) = source.features.iter().find(|f| !inside.contains(&f.id) && f.kind.input_sketches().iter().any(|id| inside.contains(id))) {
        return Err(bad(cmd, format!("{} uses a sketch of {name}", f.name)));
    }
    // What the component reads from outside does not go with it: a sketch on a face of a body
    // that stays behind, or its projection of one, cannot build in the new design (#25099).
    let of = |owner: u64| source.components.iter().find(|c| c.id == owner).map(|c| format!(" of {}", c.name)).unwrap_or_default();
    for f in source.features.iter().filter(|f| inside.contains(&f.id) || carried.contains(&f.id)) {
        for anchor in face_anchors(f) {
            let owner = source
                .anchored_body(&state, &anchor.target)
                .map(|body| source.model_body_component(body))
                .or_else(|| owners.get(&anchor.target.body).copied());
            if let Some(owner) = owner.filter(|owner| !subtree.contains(owner)) {
                return Err(bad(cmd, format!("{} sits on {}{}, which stays outside {name}", f.name, anchor.target.body, of(owner))));
            }
        }
        if let FeatureKind::Sketch { plane, sketch } = &f.kind {
            // Nor does a construction plane that belongs outside it (#30330), also under one
            // of its own: each plane is made before what is built on it, so the chain ends.
            let mut next = construction_under(plane);
            while let Some(id) = next {
                let used = source.feature(id);
                if !inside.contains(&id) && !carried.contains(&id) {
                    let used = used.map_or("a construction plane", |p| p.name.as_str());
                    return Err(bad(cmd, format!("{} is drawn on {used}, which stays outside {name}", f.name)));
                }
                next = match used.map(|u| &u.kind) {
                    Some(FeatureKind::ConstructionPlane { plane }) => construction_under(plane).filter(|under| *under < id),
                    _ => None,
                };
            }
            for link in sketch.links.iter().filter(|link| !link.frozen) {
                let outside = link
                    .source
                    .bodies()
                    .into_iter()
                    .find_map(|body| owners.get(body).filter(|owner| !subtree.contains(owner)).map(|owner| (body, *owner)));
                if let Some((body, owner)) = outside {
                    return Err(bad(cmd, format!("{} reads {}{}, which stays outside {name}", f.name, body, of(owner))));
                }
            }
        }
    }
    if let Some(f) = source
        .features
        .iter()
        // Bodies moved in are checked below: they go when what built them goes too
        .find(|f| matches!(&f.kind, FeatureKind::BodyTransfer { from, to, .. } if subtree.contains(from) && !subtree.contains(to)))
    {
        return Err(bad(cmd, format!("{} moves bodies out of {name}", f.name)));
    }
    let mut occurrences: BTreeMap<u64, u64> = inner.iter().map(|o| (*o, *o)).collect();
    if let [single] = own.iter().copied().collect::<Vec<_>>().as_slice() {
        occurrences.insert(*single, 0);
    }
    if let Some(j) = source
        .assembly
        .joints
        .iter()
        .find(|j| j.uses_any_occurrence(&inner) && !j.a.occurrences().chain(j.b.occurrences()).all(|o| occurrences.contains_key(&o)))
    {
        return Err(bad(cmd, format!("joint {} connects a part of {name} to the rest of the design", j.name)));
    }
    let mut bodies = BTreeSet::new();
    let mut along_bodies = BTreeSet::new();
    for b in &state.bodies {
        let owned = owned(&b.name);
        if owned != inside.contains(&b.feature) {
            return Err(bad(
                cmd,
                match mover(s, &b.name) {
                    Some(f) => format!("{f} moves body {} out of {name}", b.name),
                    None => format!("body {} was moved into or out of {name}", b.name),
                },
            ));
        }
        let shared_owner = owners.get(&b.name).copied().filter(|c| along.contains(c));
        if (owned || shared_owner.is_some()) && b.body.is_mesh() {
            return Err(bad(cmd, format!("mesh body {} can't be linked", b.name)));
        }
        if owned {
            bodies.insert(b.name.clone());
        } else if let Some(owner) = shared_owner {
            // Built by the link's own Import feature: a body changed by a feature here stays here
            if !along_features.contains(&b.feature) {
                return Err(bad(
                    cmd,
                    format!("body {} of linked part {} is changed in this design, so it can't go with {name}", b.name, part_name(owner, &b.name)),
                ));
            }
            along_bodies.insert(b.name.clone());
        }
    }
    Ok(Scope { comp, name, subtree, children, own, inner, inside, carried, pulled, bodies, owners, occurrences, along, along_bodies, stay })
}

/// The design `sc` makes on its own, called `stem`, evaluated and checked to build the bodies it
/// has here, with notes on what stays behind and where its link belongs in the original timeline.
fn part_design(s: &Session, sc: &Scope, stem: &str, cmd: &str) -> Result<(Session, Vec<String>, usize)> {
    #[cfg(test)]
    tests::PART_DESIGNS.with(|n| n.set(n.get() + 1));
    let source = &s.doc;
    let (comp, name) = (sc.comp, &sc.name);
    // Its bodies, and those of the linked parts placed inside it and elsewhere
    let bodies: &BTreeSet<String> = &sc.bodies.union(&sc.along_bodies).cloned().collect();
    // Features from outside that built its bodies come along at the new design's root; linked
    // parts placed inside it and elsewhere come along as they are
    let goes = |c: &u64| sc.subtree.contains(c) || sc.along.contains(c);
    let to_root = |c: u64| if c == comp || !goes(&c) { 0 } else { c };
    // A placement in the new design. What was built in a component that stays here, for a body moved
    // in from it, is at the new design's root, which has no placement.
    let outside: BTreeSet<u64> = source.occurrences.iter().filter(|o| !goes(&o.component)).map(|o| o.id).collect();
    let rebase_path = |path: &mut Vec<u64>| {
        local_path(path, &sc.own);
        if path.last().is_some_and(|o| outside.contains(o)) {
            path.clear();
        }
    };
    // A plane on a face of the component is on that face in the new design.
    let rebase = |plane: &mut PlaneRef| {
        if let Some(anchor) = crate::cmd::sketch::face::anchor_mut(plane) {
            anchor.component = to_root(anchor.component);
            rebase_path(&mut anchor.path);
            rebase_path(&mut anchor.author_path);
        }
    };
    let mut part = (**source).clone();
    part.name = stem.to_string();
    part.marker = None;
    // What was asked of the Assistant about this design is not the part file's (#33142).
    part.design_notes = Default::default();
    take_part_properties(source, comp, &mut part.metadata);
    part.features.retain(|f| sc.inside.contains(&f.id) || sc.carried.contains(&f.id));
    // A name may be used again after Remove. Follow each body from the feature that created it.
    let results = &s.model.results;
    let positions: BTreeMap<_, _> = results.iter().enumerate().map(|(i, r)| (r.id, (i, r))).collect();
    let mut removed = BTreeMap::new();
    let mut property_bodies = bodies.clone();
    let mut removed_owners = BTreeMap::new();
    for f in &mut part.features {
        f.component = to_root(f.component);
        // An insert that made the extracted component (now the new design itself) made nothing.
        f.made_component = f.made_component.map(to_root).filter(|made| *made != 0);
        // Bodies numbered or suffixed after the other bodies here (Body2, `X (2)`) keep those
        // names in the new design, where later features and sketches still look them up by them
        if let Some(&(i, result)) = positions.get(&f.id) {
            let mut built = Vec::new();
            for b in result.state.bodies.iter().filter(|b| b.feature == f.id) {
                built.push(b.name.clone());
                if !bodies.contains(&b.name)
                    && let Some(consumer) =
                        results.iter().skip(i + 1).filter(|r| !r.skipped).find(|r| r.state.body(&b.name).is_none_or(|old| old.feature != f.id))
                    && !sc.inside.contains(&consumer.id)
                {
                    removed.insert((f.id, b.name.as_str()), consumer.id);
                    removed_owners.insert(b.name.clone(), source.model_body_component(b));
                    // Settings keyed by name belong to the present body if the name has been reused.
                    if !sc.owners.contains_key(&b.name) {
                        property_bodies.insert(b.name.clone());
                    }
                }
            }
            if !built.is_empty() && (f.body_names.is_empty() || super::super::component_clone::named_by(&f.body_names, &built)) {
                f.body_names = built;
            }
        }
        match &mut f.kind {
            FeatureKind::BodyTransfer { from, to, .. } => {
                *from = to_root(*from);
                *to = to_root(*to);
            }
            FeatureKind::Mirror { placements, .. } => {
                placements.iter_mut().for_each(rebase_path);
            }
            FeatureKind::Pattern { pattern, placements, .. } => {
                placements.iter_mut().for_each(rebase_path);
                let members = match pattern {
                    solidcraft_doc::PatternKind::Rectangular { skip_members, .. }
                    | solidcraft_doc::PatternKind::Circular { skip_members, .. }
                    | solidcraft_doc::PatternKind::Path { skip_members, .. } => skip_members,
                };
                // A saved body identity uses the same occurrence path as its source pick.
                // Rebase dormant identities too, so they can match when the copy returns.
                for member in members {
                    if let solidcraft_doc::PatternMemberKey::Stable(solidcraft_doc::PatternMemberIdentity::Body { path, .. }) = &mut member.2 {
                        rebase_path(path);
                    }
                }
            }
            FeatureKind::Emboss { face: Some(face), .. } => {
                rebase_path(&mut face.path);
                rebase_path(&mut face.author_path);
            }
            _ => {}
        }
        attached_planes(&mut f.kind).into_iter().for_each(rebase);
    }
    // A body moved in from outside is already at the root
    part.features.retain(|f| !matches!(f.kind, FeatureKind::BodyTransfer { from: 0, to: 0, .. }));
    part.components.retain(|c| sc.children.contains(&c.id) || sc.along.contains(&c.id));
    for c in &mut part.components {
        c.parent = to_root(c.parent);
    }
    part.occurrences.retain(|o| sc.inner.contains(&o.id));
    for o in &mut part.occurrences {
        o.parent = to_root(o.parent);
    }
    part.parts.retain(|c, _| sc.children.contains(c));
    part.gears.retain(|c, _| sc.children.contains(c));
    part.links.retain(|c, _| sc.children.contains(c) || sc.along.contains(c));
    part.body_components = part.body_components.iter().filter(|(_, c)| goes(c)).map(|(b, c)| (b.clone(), to_root(*c))).collect();
    let moved = part.body_components.clone();
    part.body_offsets.retain(|b, _| moved.contains_key(b));
    keep_component_looks(&mut part, &sc.owners, &BTreeSet::from([comp]));
    part.materials.retain(|b, _| property_bodies.contains(b));
    part.collision_shapes.retain(|b, _| property_bodies.contains(b));
    part.body_visual_styles.retain(|b, _| property_bodies.contains(b));
    part.massless_bodies.retain(|b| property_bodies.contains(b));
    part.body_masses.retain(|b, _| property_bodies.contains(b));
    part.appearances.bodies.retain(|b, _| property_bodies.contains(b));
    part.appearances.faces.retain(|f| property_bodies.contains(&f.body));
    // The host's root colour belongs to the assembly. Only marks on objects in the new file travel with it.
    part.identification.root = None;
    part.identification.bodies.retain(|b, _| property_bodies.contains(b));
    part.identification.assemblies.retain(|c, _| sc.children.contains(c) || sc.along.contains(c));
    if !part.identification.features.is_empty() {
        let kept: BTreeSet<_> = part.features.iter().map(|f| f.id).collect();
        part.identification.features.retain(|id, _| kept.contains(id));
    }
    // A later body can reuse the name and have its own look. Discard that override before
    // giving the removed body the look it inherited from the component being extracted.
    keep_component_looks(&mut part, &removed_owners, &BTreeSet::from([comp]));
    part.appearances.components.retain(|c, _| sc.children.contains(c) || sc.along.contains(c));
    part.canvases.retain(|c| goes(&c.component));
    let (values, _) = source.param_values();
    let shown = s.model.state();
    for c in &mut part.canvases {
        let mut plane = c.plane.clone();
        rebase(&mut plane);
        // The face, or the placement it was picked in, can stay outside: the picture then keeps its
        // place on a fixed plane. So does one on a face of another placement of the component.
        let own = |path: &[u64]| path.iter().rfind(|o| sc.own.contains(o)).copied();
        let outside = crate::cmd::sketch::face::anchor(&c.plane).is_some_and(|a| !goes(&a.component) || own(&a.path) != own(&a.author_path))
            || crate::cmd::sketch::face::anchor(&plane).is_some_and(|a| a.path.iter().chain(&a.author_path).any(|o| !sc.inner.contains(o)));
        if !outside {
            c.plane = plane;
        } else if let Ok(plane) = source.canvas_plane_local(&values, c, &shown) {
            c.plane = PlaneRef::Custom { plane };
        }
        c.component = to_root(c.component);
    }
    part.browser_groups.retain(|g| goes(&g.component));
    for g in &mut part.browser_groups {
        g.component = to_root(g.component);
    }
    part.browser_order = source
        .browser_order
        .iter()
        .filter_map(|(key, items)| {
            let (c, folder) = key.split_once('/')?;
            let c = c.parse::<u64>().ok().filter(|c| goes(c))?;
            Some((format!("{}/{folder}", to_root(c)), items.clone()))
        })
        .collect();
    for g in &mut part.timeline_groups {
        g.features.retain(|f| sc.inside.contains(f));
    }
    part.named_views.clear();
    part.home_view = None;
    part.saved_sections.clear();
    part.measurements.clear();
    part.configs = Default::default();
    part.assembly = Default::default();
    // Routes belong to the host root, even when all their anchors are inside the extracted component.
    part.cable_routes.clear();
    keep_own_welds(&mut part, s, bodies);
    let features: BTreeMap<u64, u64> = sc.inside.iter().chain(&sc.carried).map(|f| (*f, *f)).collect();
    let body_map: BTreeMap<String, String> =
        bodies.iter().map(String::as_str).chain(removed.keys().map(|(_, name)| *name)).map(|b| (b.to_owned(), b.to_owned())).collect();
    // Joints from the component to the rest of the design stay here, so they are not copied
    let mut scope = Document { assembly: source.assembly.clone(), ..Document::default() };
    let mapped = |o: &u64| sc.occurrences.contains_key(o);
    scope.assembly.joints.retain(|j| j.a.occurrences().chain(j.b.occurrences()).all(|o| mapped(&o)));
    scope.assembly.origins.retain(|o| o.origin.occurrences().all(|o| mapped(&o)));
    scope.assembly.contact_sets.retain(|c| c.occurrences.iter().all(mapped));
    scope.assembly.exploded.retain(|v| v.moves.iter().all(|(o, _)| mapped(o)));
    let (mut notices, joints) =
        super::super::component_clone_assembly::clone_assembly_with_joint_ids(&mut part, &scope, &sc.occurrences, &features, &body_map)?;
    // Extracted joints receive new ids. References to joints outside the extracted part go away.
    for group in &mut part.timeline_groups {
        group.joints = group.joints.iter().filter_map(|id| joints.get(id).copied()).collect();
    }
    let parents: BTreeSet<solidcraft_doc::ids::ObjectId> = part.timeline_groups.iter().filter_map(|g| g.parent).collect();
    part.timeline_groups.retain(|g| !g.features.is_empty() || !g.joints.is_empty() || parents.contains(&g.id));
    let own = annotations::Along { s, sc, stem };
    notices.extend(own.take_annotations(&mut part));
    prune_params(&mut part);
    if !source.configs.is_empty() {
        notices.push(format!("the configurations stay in this design; {stem} has none"));
    }
    // The imports here are as their checks healed them (SMLib's check of an import's parts found
    // some to repair after the import had shown), and so are the new design's from the start:
    // as read, its bodies would not be the ones here, and the link would bring them in
    // unrepaired. A heal kept here only as its digest (a model read back from the file) has no
    // parts to take: the new design's own check makes it again, and is waited for.
    let mut part = Session::opened_taking_heals(part, s.validation(), &s.model);
    let owed: Vec<_> = part
        .model
        .running_import_checks()
        .filter(|(id, _)| s.model.import_heal_digest(*id).is_some_and(|d| part.model.import_heal_digest(*id) != Some(d)))
        .map(|(_, checks)| checks)
        .collect();
    for checks in owed {
        checks.wait();
    }
    part.settle_import_checks();
    let failing: Vec<String> = part.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{} ({e})", r.name))).take(5).collect();
    if !failing.is_empty() {
        return Err(bad(cmd, format!("{name} does not build on its own: {}", failing.join("; "))));
    }
    notices.extend(own.settle(&mut part));
    let (state, built) = (s.model.state(), part.model.state());
    let mut at = source.features.iter().rposition(|f| sc.inside.contains(&f.id)).unwrap_or(source.features.len());
    let mut used_up = 0;
    for b in built.bodies.iter().filter(|b| !bodies.contains(&b.name)) {
        if let Some(index) = removed.get(&(b.feature, b.name.as_str())).and_then(|id| source.feature_index(*id)) {
            if b.body.is_mesh() {
                return Err(bad(cmd, format!("mesh body {} can't be linked", b.name)));
            }
            // An outside feature may read this body and keep it before a later feature removes it.
            let first_reader = source.feature_index(b.feature).and_then(|start| {
                source
                    .features
                    .get(start + 1..index)?
                    .iter()
                    .position(|f| {
                        !sc.inside.contains(&f.id) && positions.get(&f.id).is_some_and(|(_, r)| !r.skipped) && f.kind.input_bodies().contains(&b.name)
                    })
                    .map(|offset| start + 1 + offset)
            });
            at = at.min(first_reader.unwrap_or(index));
            used_up += 1;
        }
    }
    if built.bodies.len() != bodies.len() + used_up {
        return Err(bad(cmd, format!("{name} builds {} bodies on its own instead of {}", built.bodies.len(), bodies.len() + used_up)));
    }
    let identity = solidcraft_doc::IDENTITY;
    let mut compared = Vec::new();
    for b in bodies {
        let (Some(was), Some(now)) = (state.body(b), built.body(b)) else {
            return Err(bad(cmd, format!("{name} does not build body {b} on its own")));
        };
        let offsets = (*source.model_body_offset(was).unwrap_or(&identity), *part.doc.model_body_offset(now).unwrap_or(&identity));
        compared.push((b, was, now, offsets));
    }
    // Compared on all cores, the first that differs said
    let same = on_all_cores(&compared, |(_, was, now, (at, now_at))| same_shape(was, at, now, now_at).map_err(|e| e.to_string()));
    for ((b, was, _, _), same) in compared.iter().zip(same) {
        if !same? {
            if let Some(f) = source.feature(was.feature).filter(|f| sc.pulled.contains(&f.id)) {
                return Err(bad(cmd, format!("body {b} comes out differently on its own: {} builds it from outside {name}", f.name)));
            }
            return Err(bad(cmd, format!("body {b} comes out differently on its own: something outside {name} changes it")));
        }
    }
    let names = |ids: Vec<&u64>| {
        ids.iter()
            .map(|c| source.components.iter().find(|x| x.id == **c).map_or_else(|| c.to_string(), |x| x.name.clone()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (only, also): (Vec<&u64>, Vec<&u64>) =
        sc.along.iter().partition(|c| !source.occurrences.iter().any(|o| o.component == **c && !sc.inner.contains(&o.id)));
    if !also.is_empty() {
        notices.push(format!("linked parts placed inside {name} and elsewhere go into {stem} as links of their own and stay here: {}", names(also)));
    }
    if !only.is_empty() {
        notices.push(format!("linked parts now placed only in {stem}, with no placements left here: {}", names(only)));
    }
    if !sc.stay.is_empty() {
        notices.push(format!(
            "linked parts defined in {name} and placed outside it stay in this design, moved up out of it: {}",
            names(sc.stay.iter().collect())
        ));
    }
    Ok((part, notices, at))
}

/// Leave in `part`, cut out of the design of `s`, only its own welds: those with a converted bead among `bodies`, the
/// bodies that go with it, those whose parts all are, and those on a sketch that goes along.
fn keep_own_welds(part: &mut Document, s: &Session, bodies: &BTreeSet<String>) {
    let state = s.model.state();
    let made: BTreeSet<u64> = part.features.iter().map(|f| f.id).collect();
    part.weld_bodies.retain(|b| made.contains(&b.feature));
    let there = |b: &&solidcraft_doc::weld::WeldBody| state.bodies.iter().any(|body| body.feature == b.feature);
    let converted: BTreeSet<u64> = part.weld_bodies.iter().filter(there).map(|b| b.weld).collect();
    let ties = s.doc.weld_touches.lock().map(|ties| ties.clone()).unwrap_or_default();
    let stays = |w: &solidcraft_doc::weld::WeldRecord| {
        let picked = w.settings.picks.values().flatten().filter_map(|p| p.body.as_ref());
        let parts: BTreeSet<&String> = picked.chain(ties.get(&w.id).into_iter().flatten()).collect();
        let placed = w.settings.path.as_ref().map_or(!parts.is_empty(), |path| made.contains(&path.sketch));
        converted.contains(&w.id) || (placed && parts.iter().all(|b| bodies.contains(*b)))
    };
    let gone: Vec<u64> = part.welds.iter().filter(|w| !stays(w)).map(|w| w.id).collect();
    part.remove_welds(&gone);
    // (a copied design shares this one's: what its beads touch is its own)
    part.weld_touches = Default::default();
}

/// What [`clear_history`] did with the converted welds whose beads all went.
#[derive(Default)]
struct WeldsGone {
    /// The names of those that went too: the new design has them, with their parts.
    names: Vec<String>,
    /// The weld whose beads were all the component held: its parts stay, so it does, converted, once this names the
    /// link's Import feature.
    stays: Option<solidcraft_doc::weld::WeldBody>,
}

/// The converted welds that have no bead left once the history of `sc` is gone. Left as they are they would lay their
/// beads anew, over those the link brings in.
fn welds_going(s: &Session, sc: &Scope) -> (BTreeSet<u64>, WeldsGone) {
    let mut left = s.converted_welds();
    if left.is_empty() {
        return Default::default();
    }
    let mut without = s.scratch();
    without.doc_mut().weld_bodies.retain(|b| !sc.inside.contains(&b.feature));
    let still = without.converted_welds();
    left.retain(|id| !still.contains(id));
    let state = s.model.state();
    let bead_of = |name: &String| {
        let feature = state.body(name)?.feature;
        s.doc.weld_bodies.iter().find(|b| b.feature == feature).map(|b| b.weld)
    };
    let held: BTreeSet<Option<u64>> = sc.bodies.iter().map(bead_of).collect();
    let mut gone = WeldsGone::default();
    if let (Some(Some(only)), 1) = (held.first().copied(), held.len())
        && left.remove(&only)
    {
        gone.stays = s.doc.weld_bodies.iter().find(|b| b.weld == only && sc.inside.contains(&b.feature)).cloned();
    }
    gone.names = s.doc.welds.iter().filter(|w| left.contains(&w.id)).map(|w| w.name()).collect();
    (left, gone)
}

/// Take the history of `sc` out of this design: its features, subcomponents, their placements
/// and the joints among them. The component itself and its own placements stay.
fn clear_history(s: &mut Session, sc: &Scope) -> WeldsGone {
    let (leaving, gone) = welds_going(s, sc);
    s.visibility.hidden_weld_symbols.retain(|id| !leaving.contains(id));
    let beads: Vec<String> = leaving.iter().map(|id| Session::weld_bead_key(*id)).collect();
    s.visibility.hidden_folders.retain(|key| !beads.contains(key));
    let d = s.doc_mut();
    d.remove_welds(&leaving.iter().copied().collect::<Vec<_>>());
    d.weld_bodies.retain(|b| !sc.inside.contains(&b.feature));
    // An inserted import owns its component tree. Detach imports on the extracted component
    // and those pulled in from outside so deleting their history keeps the components they own.
    for f in d.features.iter_mut().filter(|f| f.made_component.is_some() && sc.inside.contains(&f.id)) {
        if f.component == sc.comp || sc.pulled.contains(&f.id) {
            f.made_component = None;
        }
    }
    for id in &sc.inside {
        // A sketch's own features went with it already.
        let _ = d.delete_feature(*id);
    }
    let comp = sc.comp;
    let (children, inner) = (&sc.children, &sc.inner);
    keep_component_looks(d, &sc.owners, &children.iter().copied().collect());
    d.components.retain(|c| !children.contains(&c.id));
    // A linked part defined inside and placed outside too stays, where the component is
    let up = d.components.iter().find(|c| c.id == comp).map_or(0, |c| c.parent);
    for c in d.components.iter_mut().filter(|c| sc.stay.contains(&c.id)) {
        c.parent = up;
    }
    d.remove_configuration_components(children);
    d.remove_configuration_occurrences(inner);
    d.occurrences.retain(|o| !inner.contains(&o.id));
    d.body_components.retain(|_, c| !sc.subtree.contains(c));
    d.body_offsets.retain(|b, _| !sc.bodies.contains(b));
    d.parts.retain(|c, _| !children.contains(c));
    // The component keeps its link but not the gear's teeth: Edit Gear would delete the link with them.
    d.gears.retain(|c, _| !children.contains(c) && *c != comp);
    d.links.retain(|c, _| !children.contains(c));
    d.appearances.components.retain(|c, _| !children.contains(c));
    d.identification.assemblies.retain(|c, _| !children.contains(c));
    d.canvases.retain(|c| !sc.subtree.contains(&c.component));
    d.browser_groups.retain(|g| !children.contains(&g.component) && (g.component != comp || g.folder == "bodies"));
    d.browser_order.retain(|key, _| {
        key.split_once('/')
            .and_then(|(c, folder)| Some((c.parse::<u64>().ok()?, folder)))
            .is_none_or(|(c, folder)| !children.contains(&c) && (c != comp || folder == "bodies"))
    });
    let a = &mut d.assembly;
    // The groups owned by the extracted tree held placements that leave this design.
    a.rigid_groups.retain(|g| !sc.subtree.contains(&g.component));
    for group in &mut a.rigid_groups {
        group.members.retain(|o| !inner.contains(o));
    }
    a.joints.retain(|j| !j.uses_any_occurrence(inner));
    a.origins.retain(|o| !o.origin.occurrences().any(|id| inner.contains(&id)));
    let joints: BTreeSet<u64> = a.joints.iter().map(|j| j.id).collect();
    a.links.retain(|l| joints.contains(&l.a) && joints.contains(&l.b));
    a.studies.retain(|study| study.keys.iter().all(|k| joints.contains(&k.joint)));
    for set in &mut a.contact_sets {
        set.occurrences.retain(|o| !inner.contains(o));
    }
    for view in &mut a.exploded {
        view.moves.retain(|(o, _)| !inner.contains(o));
    }
    s.visibility.hidden_sketches.retain(|f| !sc.inside.contains(f));
    s.visibility.hidden_sketch_copies.retain(|f, _| !sc.inside.contains(f));
    s.visibility.shown_sketches.retain(|f| !sc.inside.contains(f));
    s.visibility.hidden_occurrences.retain(|p| !p.iter().any(|o| inner.contains(o)));
    if !s.visibility.opacity.is_empty() {
        std::sync::Arc::make_mut(&mut s.visibility.opacity).retain_placements(|p| !p.iter().any(|o| inner.contains(o)));
    }
    s.visibility.disabled_occurrences.retain(|p| !p.iter().any(|o| inner.contains(o)));
    if children.contains(&s.active_component) {
        s.active_component = 0;
        s.active_occurrence_path = None;
    }
    s.clear_selection();
    gone
}

/// A canvas or decal outside a component that loses its history, as it was before.
struct OutsidePicture {
    id: solidcraft_doc::ids::ObjectId,
    plane: cad_values::Plane,
    /// The component's face it is on, and the path of the component's placement it is on there.
    face: Option<(solidcraft_doc::canvas::LinkedCanvasFace, Vec<u64>)>,
}

/// The canvases and decals of this design that are not the component's, for [`keep_outside_pictures`].
fn outside_pictures(s: &Session, sc: &Scope) -> Vec<OutsidePicture> {
    let (values, state) = (s.doc.param_values().0, s.model.state());
    let outside = s.doc.canvases.iter().filter(|c| !sc.subtree.contains(&c.component));
    outside
        .filter_map(|c| {
            let plane = s.doc.canvas_plane_local(&values, c, &state).ok()?;
            let placed = crate::cmd::sketch::face::anchor(&c.plane).and_then(|anchor| {
                let own = anchor.path.iter().rposition(|o| sc.own.contains(o))?;
                Some(anchor.path.iter().take(own + 1).copied().collect::<Vec<u64>>())
            });
            // The face is said in the design's coordinates, and attached in those of the picture's component.
            let placed = placed.filter(|_| solidcraft_doc::is_identity(&s.doc.component_transform(c.component)));
            let face = placed.and_then(|placed| Some((s.doc.linked_canvas_face(&values, c, &state)?, placed)));
            Some(OutsidePicture { id: c.id, plane, face })
        })
        .collect()
}

/// Of `pictures`, those that were on a face or plane that went with the component's history: each goes
/// on the same face of the bodies the link's Import `feature` makes, in the same placement, or keeps
/// its place on a fixed plane where that can't be done.
fn keep_outside_pictures(s: &mut Session, pictures: &[OutsidePicture], feature: u64) {
    let (values, state) = (s.doc.param_values().0, s.model.state());
    let picture = |doc: &Document, id: solidcraft_doc::ids::ObjectId| doc.canvases.iter().find(|c| c.id == id).cloned();
    let plane_of = |doc: &Document, id| picture(doc, id).and_then(|c| doc.canvas_plane_local(&values, &c, &state).ok());
    let lost: Vec<&OutsidePicture> = pictures.iter().filter(|p| plane_of(&s.doc, p.id).is_none()).collect();
    if lost.is_empty() {
        return;
    }
    let mut doc = (*s.doc).clone();
    for OutsidePicture { id, plane, face } in lost {
        let attached = face.as_ref().is_some_and(|(face, placed)| {
            doc.attach_linked_canvas(*id, face, feature, &state)
                && picture(&doc, *id).is_some_and(|c| crate::cmd::sketch::face::anchor(&c.plane).is_some_and(|anchor| anchor.path == *placed))
                && plane_of(&doc, *id).is_some_and(|now| now.matches_oriented_face(plane.origin, plane.normal(), 1.0 - 1e-7, 1e-6))
        });
        if !attached && let Some(c) = doc.canvases.iter_mut().find(|c| c.id == *id) {
            c.plane = PlaneRef::Custom { plane: *plane };
        }
    }
    s.set_doc(doc);
}

/// What a command does with a component's history, for what `Before::check` says when a feature
/// would fail.
#[derive(Clone, Copy)]
enum HistoryChange {
    /// Extract and Replace with Link take it out of the design.
    Removed,
    /// Break Link puts a linked design's in.
    BroughtIn,
}

/// The design as it was before a swap, to check the swap against.
struct Before {
    world: std::sync::Arc<ModelState>,
    placements: BTreeMap<u64, solidcraft_doc::Mat>,
    errors: BTreeMap<u64, bool>,
    joint_errors: BTreeSet<String>,
}

impl Before {
    fn take(s: &Session) -> Result<Before> {
        let sol = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
        Ok(Before {
            world: s.world_state()?,
            placements: s.doc.occurrences.iter().map(|o| (o.id, o.transform)).collect(),
            errors: s.model.results.iter().map(|r| (r.id, r.error.is_some())).collect(),
            joint_errors: sol.errors.iter().chain(&sol.conflicts).map(|(_, n, _)| n.clone()).collect(),
        })
    }

    /// Refuse a swap that made a feature fail or changed a body; warn about joints it broke and
    /// placements the joints changed.
    fn check(&self, s: &Session, cmd: &str, name: &str, history: HistoryChange) -> Result<Vec<String>> {
        let broken: Vec<&str> =
            s.model.results.iter().filter(|r| r.error.is_some() && self.errors.get(&r.id) == Some(&false)).map(|r| r.name.as_str()).take(5).collect();
        if !broken.is_empty() {
            let one = broken.len() == 1;
            let list = broken.join(", ");
            let why = match history {
                HistoryChange::Removed => format!("{list} {} on the history of {name}", if one { "depends" } else { "depend" }),
                HistoryChange::BroughtIn => {
                    let (subject, pronoun) = if one { ("it", "it") } else { ("they", "them") };
                    format!(
                        "{list} may depend on a face or edge of {name} that its history names differently, and {subject} would fail once the history comes in: delete {pronoun} and redo {pronoun} after Break Link, or keep the link"
                    )
                }
            };
            return Err(bad(cmd, why));
        }
        // With nothing grounded, the solver holds the first joint's part still, so a joint that
        // goes with the history can make it place a chain it left alone before. Bodies are
        // compared where the placements were.
        let mut placed = (*s.doc).clone();
        let mut moved = Vec::new();
        for o in &mut placed.occurrences {
            if let Some(t) = self.placements.get(&o.id).filter(|t| **t != o.transform) {
                moved.push(o.name.clone());
                o.transform = *t;
            }
        }
        let world = if moved.is_empty() { s.world_state()? } else { std::sync::Arc::new(solidcraft_doc::world_state(&placed, &s.model.state())?) };
        let (was, now): (Vec<&ModelBody>, Vec<&ModelBody>) = (self.world.bodies.iter().collect(), world.bodies.iter().collect());
        if let Some(what) = unmatched(&was, &now)? {
            return Err(bad(cmd, format!("{what} would look different without the history of {name}")));
        }
        let mut warnings = Vec::new();
        if !moved.is_empty() {
            warnings.push(format!("the joints now place {}: nothing in their chain is grounded", moved.join(", ")));
        }
        let sol = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
        warnings.extend(
            sol.errors
                .iter()
                .chain(&sol.conflicts)
                .filter(|(_, n, _)| !self.joint_errors.contains(n))
                .map(|(_, joint, why)| format!("joint {joint}: {why}")),
        );
        Ok(warnings)
    }
}

/// Every body in `state` that the link `link` of component `linked` brings in: its solids, and its
/// design's mesh bodies, which the Mesh Import feature beside them holds. A component with fewer
/// bodies is no copy of it.
fn linked_bodies<'a>(s: &Session, state: &'a ModelState, linked: u64, link: &DesignLink) -> Vec<&'a ModelBody> {
    let meshes = link_mesh_feature(s, linked, link).map(|(id, _)| id);
    state.bodies.iter().filter(|b| b.feature == link.feature || Some(b.feature) == meshes).collect()
}

/// Why linked component `linked` can't be what a component is compared with (Replace with Link,
/// Find Identical Copies): its link keeps its design's components. Its Import feature then has
/// one body for a part that design places several times, where a component that builds the same
/// assembly has a body at each place, and a joint to a face of a replaced component would have
/// to go to a component kept inside the link. `None` for a link that holds its design in one
/// component, which is compared body for body.
fn kept_refusal(s: &Session, linked: u64) -> Option<String> {
    let tree = s.doc.links.get(&linked)?.tree.as_ref()?;
    if tree.occurrences.is_empty() {
        return None;
    }
    let name = s.doc.components.iter().find(|c| c.id == linked).map(|c| c.name.clone()).unwrap_or_default();
    Some(format!(
        "{name} keeps its linked design's components (a linked subassembly). Replace with Link and Find Identical Copies compare a component body for body with a link that holds its design in one component: use component.link_mode with `structure: false` on {name} first, and `structure: true` again afterwards"
    ))
}

/// The components other than `linked`, a linked component, whose design on its own builds the
/// same bodies as its link.
fn copies_of(s: &Session, linked: u64) -> Result<Vec<u64>> {
    let Some(link) = s.doc.links.get(&linked) else { return Ok(Vec::new()) };
    let state = s.model.state();
    let reference = linked_bodies(s, &state, linked, link);
    let volume = |bodies: &[&ModelBody]| bodies.iter().filter_map(|b| solidcraft_kernel::measure(&b.body).ok()).map(|m| m.volume).sum::<f64>();
    let expected = volume(&reference);
    let mut out = Vec::new();
    for c in &s.doc.components {
        if c.id == linked
            || s.doc.links.contains_key(&c.id)
            || s.doc.parts.contains_key(&c.id)
            || s.doc.component_within(linked, c.id)
            || s.doc.component_within(c.id, linked)
        {
            continue;
        }
        // Cheap first: as many bodies with as much material, within what the link's STEP round
        // trip changes (see same_solid)
        let owned: Vec<&ModelBody> = state.bodies.iter().filter(|b| s.doc.component_within(s.doc.model_body_component(b), c.id)).collect();
        if reference.is_empty() || owned.len() != reference.len() || (volume(&owned) - expected).abs() > 1e-4 * (1.0 + expected.abs()) {
            continue;
        }
        let Ok(sc) = scope(s, c.id, CMD) else { continue };
        let Ok((part, _, _)) = part_design(s, &sc, &c.name, CMD) else { continue };
        let world = part.world_state()?;
        let built: Vec<&ModelBody> = world.bodies.iter().collect();
        if same_solids(&reference, &built)? {
            out.push(c.id);
        }
    }
    Ok(out)
}

fn named(s: &Session, ids: &[u64]) -> Vec<CopyInfo> {
    ids.iter().map(|id| CopyInfo { component: *id, name: s.doc.components.iter().find(|c| c.id == *id).map(|c| c.name.clone()) }).collect()
}

impl Session {
    /// Whether component `id` can leave the design for a file of its own or a link: what
    /// `component.extract` and `component.replace_with_link` check before they build anything.
    pub fn can_extract(&self, id: u64) -> bool {
        self.extract_refusal(id).is_none()
    }

    /// Why component `id` can't be extracted, as a sentence for a disabled menu entry's hover
    /// text (#18623), or `None` when it can: the same check as [`Session::can_extract`].
    pub fn extract_refusal(&self, id: u64) -> Option<String> {
        scope(self, id, CMD).err().map(sentence)
    }

    /// Why `component.extract` would refuse component `id` once it takes the history out: a
    /// feature that stays depends on it, or a body would change. The command's own steps and
    /// check, run on a copy of the design, so it costs a rebuild: ask it off the window thread.
    /// [`Session::extract_refusal`] is the cheap part.
    pub fn extract_trial_refusal(&self, id: u64) -> Option<String> {
        let sc = match scope(self, id, CMD) {
            Ok(sc) => sc,
            Err(e) => return Some(sentence(e)),
        };
        // Nothing can depend on the history when no feature that stays comes after its first.
        let first = self.doc.features.iter().position(|f| sc.inside.contains(&f.id))?;
        if self.doc.features.iter().skip(first).all(|f| sc.inside.contains(&f.id)) {
            return None;
        }
        let mut trial = self.scratch();
        // The links read their files from the design's folder.
        trial.path = self.path.clone();
        // Never written: the file is saved after the check.
        let file = absolute(Path::new(&format!("{}.sc", sc.name.replace(['/', '\\'], "_"))));
        swap_for_link(&mut trial, &sc, &file).err().map(sentence)
    }
}

/// A refusal of [`CMD`] as a sentence for a menu entry's hover text.
fn sentence(e: EngineError) -> String {
    let why = match e {
        EngineError::BadParams { msg, .. } => msg,
        other => other.to_string(),
    };
    let mut chars = why.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or(why)
}

/// Why `file` can't hold a new part: it is this design's own file, or one a link here reads,
/// under that path or another name for it. A link the design-path rule refuses (a network
/// location, a device) is compared by its text alone, so nothing connects to it.
pub(in crate::cmd) fn file_in_use(s: &Session, file: &Path) -> Option<String> {
    let own = s.design_path();
    if own.is_some_and(|own| same_file(Path::new(own), file)) {
        return Some("choose another file than this design's own".to_string());
    }
    let link = s.doc.links.values().find(|link| {
        let source = resolve(own, &link.path);
        absolute(&source) == absolute(file) || (link_refused(own, &link.path).is_ok() && same_file(&source, file))
    })?;
    Some(format!("{} is a file this design links ({}): choose another file", file.display(), link.path))
}

/// `component.extract`, as the module comment describes it. The new design's file is written
/// last, once this design is found to look as it did before.
pub(in crate::cmd) fn extract(s: &mut Session, p: &Value) -> Result<Value> {
    extract_finding_copies(s, p, true)
}

/// [`extract`] without its search for identical copies, which builds each component alike as a
/// part design of its own: Split into Part Files replies without them (#28831).
pub(in crate::cmd) fn extract_for_split(s: &mut Session, p: &Value) -> Result<Value> {
    extract_finding_copies(s, p, false)
}

fn extract_finding_copies(s: &mut Session, p: &Value, find_copies: bool) -> Result<Value> {
    let comp = component_key(s, p, "component", CMD)?;
    let sc = scope(s, comp, CMD)?;
    let given = str_(p, "path").filter(|x| !x.trim().is_empty() && x.len() < 4096).ok_or_else(|| bad(CMD, "`path` is required"))?;
    let file = absolute(Path::new(given));
    if !solidcraft_io::is_design_container_path(&file) {
        return Err(bad(CMD, "the new design must be a design file: .sc, .scprt or .scasm"));
    }
    if let Some(why) = file_in_use(s, &file) {
        return Err(bad(CMD, why));
    }
    let structure = super::keep_param(p, super::tree::Keep::ONE_COMPONENT, CMD)?.structure();
    let looks = structure.then(|| InnerLooks::of(s, &sc));
    let pictures = outside_pictures(s, &sc);
    let Swapped { mut part, notices, mut bodies, feature: id, path, mut warnings } = swap_for_link(s, &sc, &file)?;
    // Replace with Link refuses a link that keeps its design's components (`kept_refusal`), so
    // none are offered for one.
    let copies = if find_copies && !structure { copies_of(s, comp)? } else { Vec::new() };
    let shown = file.display().to_string();

    part.path = s.path.clone();
    part.execute("file.save", &json!({"path": shown}))?;
    // The link keeps what the new file holds, as Insert Design's does (#9739).
    if let Some(read) = file_sha256(&file, s.path.as_deref(), false)
        && let Some(link) = s.doc_mut().links.get_mut(&comp)
    {
        link.file_sha256 = Some(read);
    }
    if structure {
        // As `component.link_mode` does it on the finished link: the parts of the saved design
        // come back as components inside this one (#30404). An error undoes this design's side.
        let kept = super::link_mode(s, &json!({"component": comp, "structure": true}))
            .map_err(|e| bad(CMD, format!("{} was written, but its components can't be kept here: {}", file.display(), sentence(e))))?;
        warnings.extend(kept["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
        bodies = s.model.state().bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect();
        bodies.sort();
        if let Some(looks) = looks {
            looks.put_back(s, comp);
        }
    }
    // The component's own canvases and decals went with its history. The link brings them back once
    // the bodies are in the components they stay in, as Insert Design's does, and Update Links then
    // follows them.
    let images = super::design_images(&part, &shown);
    super::bring_design_images(s, comp, &sc.name, images.images)?;
    warnings.extend(images.warnings);
    keep_outside_pictures(s, &pictures, id);
    s.refresh();
    let copies = named(s, &copies);
    reply(CMD, ExtractResult { component: comp, feature: id, path, file: shown, bodies, notices, warnings, copies, param_warnings: Vec::new() })
}

/// What this design says of the placements inside the component it extracts: the ones hidden, turned off or
/// drawn see-through, each by its path here. Where the component's own components stay in this design, so do
/// these (#30404).
struct InnerLooks {
    hidden: Vec<Vec<u64>>,
    disabled: Vec<Vec<u64>>,
    opacity: Vec<(Vec<u64>, u8)>,
    /// The component's own placements: what follows one of them in a path is inside it.
    own: BTreeSet<u64>,
}

impl InnerLooks {
    fn of(s: &Session, sc: &Scope) -> Self {
        let inside = |path: &[u64]| path.iter().rposition(|o| sc.own.contains(o)).is_some_and(|i| i + 1 < path.len());
        let paths = |all: &[Vec<u64>]| all.iter().filter(|p| inside(p)).cloned().collect();
        InnerLooks {
            hidden: paths(&s.visibility.hidden_occurrences),
            disabled: paths(&s.visibility.disabled_occurrences),
            opacity: s.visibility.opacity.placements().filter(|e| inside(&e.path)).map(|e| (e.path, e.percent)).collect(),
            own: sc.own.clone(),
        }
    }

    /// Say it again of the placements linked component `comp` now keeps for the same ones of its design.
    fn put_back(self, s: &mut Session, comp: u64) {
        let Some(here) = s.doc.links.get(&comp).and_then(|link| link.tree.as_ref()).map(|tree| tree.occurrences.clone()) else { return };
        let InnerLooks { hidden, disabled, opacity, own } = self;
        let now = |path: Vec<u64>| -> Option<Vec<u64>> {
            let inside = path.iter().rposition(|o| own.contains(o))? + 1;
            path.iter().enumerate().map(|(i, o)| if i < inside { Some(*o) } else { here.get(o).copied() }).collect()
        };
        for (was, list) in [(hidden, &mut s.visibility.hidden_occurrences), (disabled, &mut s.visibility.disabled_occurrences)] {
            for path in was.into_iter().filter_map(now) {
                if !list.contains(&path) {
                    list.push(path);
                }
            }
        }
        for (path, percent) in opacity {
            if let Some(path) = now(path) {
                std::sync::Arc::make_mut(&mut s.visibility.opacity).set_placement(&path, percent);
            }
        }
        s.refresh_display();
    }
}

/// What [`swap_for_link`] leaves to write and to say.
struct Swapped {
    /// The new design, not saved yet.
    part: Session,
    notices: Vec<String>,
    bodies: Vec<String>,
    /// The Import feature that links the new design here, and the path it keeps.
    feature: u64,
    path: String,
    warnings: Vec<String>,
}

/// `component.extract` up to and including its check, writing no file: the history of `sc`
/// becomes a link to the new design at `file`, and this design has to look as it did before. The
/// command and [`Session::extract_trial_refusal`] both ask it, so they refuse alike.
fn swap_for_link(s: &mut Session, sc: &Scope, file: &Path) -> Result<Swapped> {
    let comp = sc.comp;
    let stem = crate::cmd::file::import::file_stem_name(file).unwrap_or_else(|| sc.name.clone());
    let (mut part, mut notices, last) = part_design(s, sc, &stem, CMD)?;
    // The display opacity of the placements inside it goes along, from where the component was.
    let mut opacity = solidcraft_doc::display_opacity::DisplayOpacity::default();
    for entry in s.visibility.opacity.placements() {
        let mut path = entry.path;
        if path.iter().any(|o| sc.own.contains(o)) {
            local_path(&mut path, &sc.own);
            // Of several placements of the component, the first one's.
            if !path.is_empty() && opacity.placement(&path) == solidcraft_doc::display_opacity::OPAQUE {
                opacity.set_placement(&path, entry.percent);
            }
        }
    }
    part.visibility.opacity = opacity.into();
    // So do the placements turned off inside it (#23999).
    for path in &s.visibility.disabled_occurrences {
        let mut path = path.clone();
        if path.iter().any(|o| sc.own.contains(o)) {
            local_path(&mut path, &sc.own);
            if !path.is_empty() && !part.visibility.disabled_occurrences.contains(&path) {
                part.visibility.disabled_occurrences.push(path);
            }
        }
    }

    // This design: the component's history becomes an Import feature of the new design's bodies
    let shown = file.display().to_string();
    // No mesh bodies: `scope` refuses a component that holds one.
    let ((_, sf, faces, _, properties, _, _), _) = session_bodies(&part, &shown, false, false)?;
    // The link has a body per piece: a body in pieces keeps its name on the first
    let mut solids = Vec::new();
    let mut shared = Vec::new();
    for b in part.world_state()?.bodies.iter().filter(|b| !b.body.is_mesh()) {
        let pieces = b.body.lumps()?.len().max(1);
        let copy = sc.along.contains(&b.component);
        for n in 1..=pieces {
            shared.push(copy);
            solids.push(if n == 1 { b.name.clone() } else { format!("{} ({n})", b.name) });
        }
    }
    let state = s.model.state();
    let mut body_names = sc.bodies.clone();
    if !sc.along_bodies.is_empty() {
        // A shared placement becomes another body in the new Import. Preserve every existing
        // body's name, including names needed by features later in the assembly timeline.
        let preferred: BTreeSet<_> = solids.iter().cloned().collect();
        let mut taken: BTreeSet<_> = state.bodies.iter().map(|b| b.name.clone()).collect();
        taken.extend(solids.iter().zip(&shared).filter(|(_, copy)| !**copy).map(|(n, _)| n.clone()));
        for (name, _) in solids.iter_mut().zip(shared).filter(|(_, copy)| *copy) {
            if !taken.insert(name.clone()) {
                let base = solidcraft_doc::disambiguated_body_name_base(name).unwrap_or(name);
                *name = (2usize..)
                    .map(|i| format!("{base} ({i})"))
                    .find(|n| !preferred.contains(n) && taken.insert(n.clone()))
                    .ok_or_else(|| bad(CMD, "no free name for the shared part's body"))?;
            }
            body_names.insert(name.clone());
        }
    }
    let before = Before::take(s)?;
    let measured = measurements::standing(s);
    annotations::leave(s, sc, &part.doc);
    // The bodies the link has in the same frame, for what the design keeps on their faces: the component's own,
    // not its subcomponents'. (One whose offset moves it is refused below: the design would look different.)
    let in_frame = |b: &&ModelBody| sc.bodies.contains(&b.name) && s.doc.model_body_component(b) == comp;
    let was: Vec<ModelBody> = state.bodies.iter().filter(in_frame).cloned().collect();
    let at = s.doc.features.iter().take(last).filter(|f| !sc.inside.contains(&f.id)).count();
    let curves = faces_of_curves(s);
    let gone = clear_history(s, sc);
    if !gone.names.is_empty() {
        notices.push(format!("converted welds that go into {stem} with their bodies: {}", gone.names.join(", ")));
    }
    let d = s.doc_mut();
    let id = d.add_feature_in(sf.kind, Some(&stem), comp)?;
    if let Some(i) = d.feature_index(id)
        && i != at
    {
        let f = d.features.remove(i);
        let end = d.features.len();
        d.features.insert(at.min(end), f);
    }
    let source_names = sf.body_names.clone();
    if let Some(f) = d.feature_mut(id) {
        f.body_names = if solids.len() == sf.body_names.len() { solids } else { sf.body_names };
        f.link_faces = faces.into();
    }
    d.weld_bodies.extend(gone.stays.map(|bead| solidcraft_doc::weld::WeldBody { feature: id, ..bead }));
    let path = stored(s.path.as_deref(), file);
    s.doc_mut().links.insert(comp, DesignLink { path: file.to_string_lossy().into_owned(), feature: id, source_names, ..Default::default() });
    s.refresh();
    follow_faces_of_curves(s, &curves);
    rename_joint_faces(s, &state, id, &sc.own);
    let from = s.doc.links.get(&comp).map(|link| LinkBodies::of(&part, s, link)).unwrap_or_default();
    rename_measured_bodies(s, &state, &measured, &|b| sc.has(&b.name), &|b| b.feature == id, &sc.own, &from);
    if let Some(e) = s.model.result(id).and_then(|r| r.error.clone()) {
        return Err(EngineError::Other(e));
    }
    inherit_properties(s, comp, &properties)?;
    s.refresh();
    crate::cmd::weld_along::onto_new_bodies(s, &before.world, &|b| sc.inside.contains(&b.feature), &|b| b.feature == id, &BTreeMap::new());
    {
        let state = s.model.state();
        let now = state.bodies.iter().filter(|b| b.feature == id).collect();
        references::follow_faces(s, &references::InPlace::new(&was, &before.world, now));
    }
    let mut warnings = sf.warnings;
    warnings.extend(before.check(s, CMD, &sc.name, HistoryChange::Removed)?);
    Ok(Swapped { part, notices, bodies: body_names.into_iter().collect(), feature: id, path, warnings })
}

/// `component.copies`: the components, not linked themselves, whose own history builds the same
/// bodies as linked component `component`. Refused for a link that keeps its design's components
/// (`kept_refusal` says why).
pub(super) fn copies(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.copies";
    let linked = component_key(s, p, "component", cmd)?;
    if !s.doc.links.contains_key(&linked) {
        return Err(bad(cmd, "that component is not linked to a design"));
    }
    if let Some(why) = kept_refusal(s, linked) {
        return Err(bad(cmd, why));
    }
    let found = copies_of(s, linked)?;
    reply(cmd, CopiesResult { copies: named(s, &found), param_warnings: Vec::new() })
}

/// What component `t` has that the linked component `linked` it is replaced with does not: the
/// materials of its bodies and its own part number, description, revision and finish (#42758).
/// The shape is the same, so the call goes on; this is what the reply's warnings tell.
fn differences_from_link(s: &Session, t: u64, linked: u64, own: &BTreeSet<String>, reference: &[&ModelBody]) -> Vec<String> {
    let mut out = Vec::new();
    let mut ours: Vec<String> = own.iter().map(|b| s.doc.body_material(b)).collect();
    let mut theirs: Vec<String> = reference.iter().map(|b| s.doc.body_material(&b.name)).collect();
    ours.sort();
    theirs.sort();
    if ours != theirs {
        out.push("material".to_string());
    }
    let meta = |id: u64| s.doc.components.iter().find(|c| c.id == id).map(|c| c.metadata.clone());
    if let (Some(mine), Some(link)) = (meta(t), meta(linked)) {
        let mut changed = Vec::new();
        for (key, label) in [(PART_NUMBER, "part number"), (DESCRIPTION, "description"), (REVISION, "revision"), (FINISH, "finish")] {
            if mine.text(key).is_some_and(|v| !v.is_empty()) && mine.text(key) != link.text(key) {
                changed.push(label);
            }
        }
        out.extend(changed.into_iter().map(String::from));
    }
    out
}

/// `component.replace_with_link`: each component given loses its history, and its placements
/// become placements of a linked component: the one `with` names, or a link to `path` (one that
/// holds the design in one component first), made here when there is none. A component that
/// does not build the same bodies as the link refuses the call, and so does a link that keeps
/// its design's components (`kept_refusal`).
pub(super) fn replace_with_link(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.replace_with_link";
    let mut targets = Vec::new();
    if p.get("component").is_some() {
        targets.push(component_key(s, p, "component", cmd)?);
    }
    let listed = p.get("components").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    for v in listed.iter().take(MAX_REPLACE) {
        targets.push(component_key(s, &json!({"component": v}), "component", cmd)?);
    }
    targets.dedup();
    if targets.is_empty() {
        return Err(bad(cmd, "`component` or `components` is required"));
    }
    // The linked component to place instead: given, one already linked to the file, or a new one
    let mut inserted = None;
    let linked = if p.get("with").is_some() {
        component_key(s, p, "with", cmd)?
    } else {
        let given = str_(p, "path").filter(|x| !x.trim().is_empty() && x.len() < 4096).ok_or_else(|| bad(cmd, "`with` or `path` is required"))?;
        link_refused(s.path.as_deref(), given).map_err(|e| bad(cmd, e.to_string()))?;
        let target = link_target(&absolute(Path::new(given)));
        // A link that keeps its design's components can't be compared with (`kept_refusal`): of
        // the links to the file, one that holds the design in one component is taken first.
        let to_file: Vec<u64> = s
            .doc
            .links
            .iter()
            .filter(|(_, l)| {
                l.configuration.is_none() && same_link_target(s.path.as_deref(), &link_target(&resolve(s.path.as_deref(), &l.path)), &target)
            })
            .map(|(c, _)| *c)
            .collect();
        let existing = to_file.iter().copied().min_by_key(|c| kept_refusal(s, *c).is_some());
        match existing {
            Some(c) => c,
            None => {
                let parent = targets.first().and_then(|t| s.doc.components.iter().find(|c| c.id == *t)).map(|c| c.parent).unwrap_or(0);
                // Every body in the one component, as Extract to File leaves a link: the
                // components replaced are compared with it body for body.
                let made = super::insert_design(s, &json!({"path": given, "parent": parent, "structure": false}))?;
                inserted = made["occurrence"].as_u64();
                made["component"].as_u64().ok_or_else(|| bad(cmd, "the linked component was not created"))?
            }
        }
    };
    let link = s.doc.links.get(&linked).cloned().ok_or_else(|| bad(cmd, "the replacement is not linked to a design"))?;
    let lname = s.doc.components.iter().find(|c| c.id == linked).map(|c| c.name.clone()).unwrap_or_default();
    if let Some(why) = kept_refusal(s, linked) {
        return Err(bad(cmd, why));
    }
    let mut warnings = Vec::new();
    let mut replaced = Vec::new();
    // Each component replaced with the bodies and the kept measurements as they were before.
    let mut left = Vec::new();
    for t in targets {
        if t == linked || s.doc.component_within(linked, t) || s.doc.component_within(t, linked) {
            return Err(bad(cmd, format!("{lname} can't replace itself")));
        }
        let sc = scope(s, t, cmd)?;
        let (part, _, _) = part_design(s, &sc, &sc.name, cmd)?;
        let state = s.model.state();
        let reference = linked_bodies(s, &state, linked, &link);
        let world = part.world_state()?;
        let built: Vec<&ModelBody> = world.bodies.iter().collect();
        if !same_solids(&reference, &built)? {
            return Err(bad(cmd, format!("{} is not the same as {lname}", sc.name)));
        }
        let differs = differences_from_link(s, t, linked, &sc.bodies, &reference);
        let before = Before::take(s)?;
        let pictures = outside_pictures(s, &sc);
        let measured = measurements::standing(s);
        let from = LinkBodies::of(&part, s, &link);
        let curves = faces_of_curves(s);
        let gone = clear_history(s, &sc);
        if !gone.names.is_empty() {
            warnings.push(format!("converted welds that went with the history of {}: {}", sc.name, gone.names.join(", ")));
        }
        let d = s.doc_mut();
        d.weld_bodies.extend(gone.stays.map(|bead| solidcraft_doc::weld::WeldBody { feature: link.feature, ..bead }));
        // Named as the linked component's next placements, as add_occurrence names them: the
        // next number, else the first one no other placement's name has.
        let mut k = d.occurrences.iter().filter(|o| o.component == linked).count();
        let mut taken: BTreeSet<String> = d.occurrences.iter().filter(|o| o.component != t).map(|o| o.name.clone()).collect();
        for o in d.occurrences.iter_mut().filter(|o| o.component == t) {
            k += 1;
            let name = std::iter::once(k).chain(1..).map(|n| format!("{lname}:{n}")).find(|name| !taken.contains(name)).unwrap_or_default();
            taken.insert(name.clone());
            o.component = linked;
            o.name = name;
        }
        d.components.retain(|c| c.id != t);
        d.remove_configuration_components(&[t]);
        d.appearances.components.remove(&t);
        d.identification.assemblies.remove(&t);
        // What was set on its bodies by name (materials, looks, offsets, configuration columns and
        // the like): a later body given one of those names must not take it up.
        d.forget_bodies(&sc.bodies);
        d.browser_groups.retain(|g| g.component != t);
        d.browser_order.retain(|key, _| key.split_once('/').is_none_or(|(c, _)| c != t.to_string()));
        if s.active_component == t {
            s.active_component = 0;
            s.active_occurrence_path = None;
        }
        s.refresh();
        follow_faces_of_curves(s, &curves);
        rename_joint_faces(s, &state, link.feature, &sc.own);
        crate::cmd::weld_along::onto_new_bodies(
            s,
            &before.world,
            &|b| sc.inside.contains(&b.feature),
            &|b| b.feature == link.feature,
            &BTreeMap::new(),
        );
        keep_outside_pictures(s, &pictures, link.feature);
        s.refresh();
        warnings.extend(before.check(s, cmd, &sc.name, HistoryChange::Removed)?);
        if !differs.is_empty() {
            warnings.push(format!("{} takes {lname}'s {}: the shape is the same, but not what {} had", sc.name, differs.join(" and "), sc.name));
        }
        replaced.push(sc.name.clone());
        left.push((state, measured, sc, from));
    }
    if let Some(o) = inserted {
        s.doc_mut().occurrences.retain(|x| x.id != o);
        s.refresh();
    }
    for (state, measured, sc, from) in &left {
        rename_measured_bodies(s, state, measured, &|b| sc.has(&b.name), &|b| b.feature == link.feature, &sc.own, from);
    }
    // A longer list is read only so far: the reply says so.
    if listed.len() > MAX_REPLACE {
        let ignored = listed.len() - MAX_REPLACE;
        warnings.push(format!("only the first {MAX_REPLACE} of {} `components` were read (ignored: {ignored})", listed.len()));
    }
    reply(cmd, ReplaceWithLinkResult { component: linked, name: lname, replaced, warnings, param_warnings: Vec::new() })
}

/// How deep Break Link follows links inside linked designs.
const MAX_LINK_DEPTH: usize = 16;

/// Break the link of `comp` (its record `link`): the linked design's history becomes the
/// component's own ([`bring_history`]), or, when it can't, the component keeps the bodies it has
/// and the reply says why. The reply's `component` and `path` are the caller's to fill in.
pub(super) fn break_link(s: &mut Session, comp: u64, link: &DesignLink) -> Result<BreakLinkResult> {
    let cmd = "component.break_link";
    let mut out = BreakLinkResult { component: comp, ..empty_reply() };
    let name = s.doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone()).unwrap_or_default();
    // A link that keeps the design's components already holds them here as components of this
    // design: bringing the design's history in would add a second copy of them. They stay as
    // ordinary components with the bodies the link read; `component.break_link` forgot each
    // flexible occurrence's own joints and pose first, so they show the design as it was saved.
    if link.tree.as_ref().is_some_and(|tree| !tree.components.is_empty() || !tree.occurrences.is_empty()) {
        s.doc_mut().links.remove(&comp);
        out.notices.push(format!(
            "{name} kept the linked design's components: they stay as ordinary components with the bodies the link read, since the design's history would add its components a second time. Open the linked design to edit the parts it places; any configuration table of that design also stays in its file"
        ));
        return Ok(out);
    }
    if !link.is_design() {
        s.doc_mut().links.remove(&comp);
        out.notices.push(format!(
            "{name} was linked to a file a STEP reader or an importer read, which has no history: it keeps its bodies as imported bodies"
        ));
        return Ok(out);
    }
    if s.doc.marker.is_some_and(|m| m < s.doc.features.len()) {
        return Err(bad(cmd, "move the timeline marker to the end before Break Link"));
    }
    let mut stack: Vec<std::path::PathBuf> = s.design_path().into_iter().map(|own| absolute(Path::new(own))).collect();
    // A suppressed link shows no bodies to hold the history against: it is brought in with the
    // link unsuppressed, and then suppressed as the link was. Suppressing a link leaves its
    // meshes, a feature of their own, shown: when they were, the meshes brought in stay shown.
    let meshes_shown = link_mesh_feature(s, comp, link).and_then(|(id, _)| s.doc.feature(id)).is_some_and(|f| !f.suppressed);
    let hidden = s.doc.feature(link.feature).is_some_and(|f| f.suppressed);
    // A configuration that switches the link switches its feature, and the column would go with
    // it: the features brought in suppressed would stay so in every configuration.
    let switched = hidden && {
        let driven = s.doc.configuration_suppression_targets();
        let meshes = link_mesh_feature(s, comp, link).map(|(id, _)| id);
        [Some(link.feature), meshes].into_iter().flatten().any(|id| driven.contains(&id))
    };
    let shown = (hidden && !switched).then(|| {
        let mut t = s.scratch();
        t.path = s.path.clone();
        if let Some(f) = t.doc_mut().feature_mut(link.feature) {
            f.suppressed = false;
        }
        t.refresh();
        t
    });
    let brought = if switched {
        Err("a configuration switches it on and off".to_string())
    } else {
        bring_history(shown.as_ref().unwrap_or(s), comp, link, &mut stack, &mut out, &mut None)
    };
    match brought {
        Ok(mut next) => {
            if shown.is_some() {
                let added: Vec<u64> = next.doc.features.iter().map(|f| f.id).filter(|id| s.doc.feature(*id).is_none()).collect();
                // Those the linked design had suppressed itself look like the rest afterwards.
                let already: Vec<String> =
                    next.doc.features.iter().filter(|f| f.suppressed && added.contains(&f.id)).map(|f| format!("`{}`", f.name)).collect();
                if !already.is_empty() {
                    out.notices.push(format!("{name}: already suppressed in the linked design: {}", already.join(", ")));
                }
                for &id in &added {
                    if let Some(f) = next.doc_mut().feature_mut(id)
                        && !(meshes_shown && matches!(f.kind, FeatureKind::MeshImport { .. }))
                    {
                        f.suppressed = true;
                    }
                }
                let back = brought_back_by_a_row(&next.doc, &added);
                if !back.is_empty() {
                    out.notices.push(format!("{name} is suppressed: activating a configuration row can bring back {}", back.join(", ")));
                }
                next.refresh();
            }
            // Break Link selects nothing of its own (bringing the history in selects the component,
            // as a paste does): what was picked stays, less what it removed.
            next.selection = next.surviving_picks(&s.selection);
            next.selection_all_bodies = s.selection_all_bodies;
            s.accept_computed(next)?;
            out.history = true;
        }
        Err(why) => {
            s.doc_mut().links.remove(&comp);
            let warning = format!("the history of {name} couldn't be brought in, so it keeps its bodies as they are, without history: {why}");
            out.missed.push(warning.clone());
            out.warnings.push(warning);
        }
    }
    Ok(out)
}

/// The names of those of the features `ids` that are suppressed in `doc` and that activating some
/// row of its configuration table unsuppresses.
fn brought_back_by_a_row(doc: &Document, ids: &[u64]) -> Vec<String> {
    let driven = doc.configuration_suppression_targets();
    let mut left: BTreeSet<u64> = ids.iter().copied().filter(|id| driven.contains(id) && doc.feature(*id).is_some_and(|f| f.suppressed)).collect();
    let switched = left.clone();
    for row in &doc.configs.rows {
        if left.is_empty() {
            break;
        }
        let mut with_row = doc.clone();
        if with_row.apply_configuration(row.name.as_str()).is_ok() {
            left.retain(|id| with_row.feature(*id).is_none_or(|f| f.suppressed));
        }
    }
    doc.features.iter().filter(|f| switched.contains(&f.id) && !left.contains(&f.id)).map(|f| format!("`{}`", f.name)).collect()
}

/// A design with every link broken: what [`unlinked`] makes.
pub(crate) struct Unlinked {
    /// A copy of the design (the session's own design is not changed) with no links left: each
    /// linked design, and each design those link, all the way down, is a component with its own
    /// history, as Break Link makes it. Its file is the session's, so it reads as from there.
    pub session: Session,
    /// The linked files whose history came in, nested ones too, as their links name them.
    pub brought_in: Vec<String>,
    /// The links whose history did not come in (a file that is missing, unreadable or not
    /// allowed, or a history that doesn't build what the link showed): each keeps the bodies
    /// the link last read, without history, and the sentence says which and why.
    pub not_included: Vec<String>,
    /// What came in as it was: a STEP or importer link has no history and keeps its bodies, a
    /// link that kept the design's components keeps them.
    pub notices: Vec<String>,
    /// Other warnings Break Link gave (joints the history now places, and the like).
    pub warnings: Vec<String>,
}

/// `s`'s design with every link broken the way Break Link breaks one ([`break_link`]): File →
/// Package saves it as one self-contained file. Pure: `s` is not changed. A link that can't be
/// brought in never stops it: it keeps the bodies it has and is listed in `not_included`. A
/// timeline marker before the end stays before the same features.
pub(crate) fn unlinked(s: &Session) -> Result<Unlinked> {
    let mut t = s.scratch();
    // The links read their files from the design's folder.
    t.path = s.path.clone();
    // The copy holds its drawings itself: saving it must not rewrite the design's drawing files
    // to draw the package.
    t.drawing_files.clear();
    let (mut brought_in, mut not_included, mut notices, mut warnings) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    // Break Link needs the whole timeline built; the marker comes back once every link is broken.
    let mut marker = t.doc.marker.filter(|m| *m < t.doc.features.len());
    if marker.is_some() {
        t.doc_mut().marker = None;
        t.refresh();
    }
    let links: Vec<(u64, DesignLink)> = t.doc.links.iter().map(|(c, l)| (*c, l.clone())).collect();
    for (comp, link) in links {
        if !t.doc.links.contains_key(&comp) {
            continue;
        }
        let ids = |t: &Session| t.doc.features.iter().map(|f| f.id).collect::<Vec<u64>>();
        let before = ids(&t);
        let active: BTreeSet<u64> = marker.map(|m| before.iter().take(m).copied().collect()).unwrap_or_default();
        let import_active = active.contains(&link.feature);
        let file = resolve(s.path.as_deref(), &link.path).display().to_string();
        let broken = break_link(&mut t, comp, &link)?;
        if broken.history {
            brought_in.push(file);
        }
        brought_in.extend(broken.nested_links);
        notices.extend(broken.notices);
        warnings.extend(broken.warnings.into_iter().filter(|w| !broken.missed.contains(w)));
        not_included.extend(broken.missed);
        // What the link's Import feature became sits where it was: before the marker when it was.
        if let Some(m) = marker.as_mut() {
            let after = ids(&t);
            let old: BTreeSet<u64> = before.iter().copied().collect();
            let kept = after.iter().filter(|id| active.contains(id)).count();
            let new = after.iter().filter(|id| !old.contains(id)).count();
            *m = kept + if import_active { new } else { 0 };
        }
    }
    if let Some(m) = marker.filter(|m| *m < t.doc.features.len()) {
        t.doc_mut().marker = Some(m);
        t.refresh();
    }
    Ok(Unlinked { session: t, brought_in, not_included, notices, warnings })
}

/// The linked design of `comp` in `s`, opened on its own in the configuration the link selects,
/// with its own links broken the same way (`stack`: the files being read, which a link back to
/// one of them would loop through). `table_in` is told the file the configuration table it ends
/// up with is from: this one, or one it links.
fn open_linked(
    s: &Session,
    link: &DesignLink,
    stack: &mut Vec<std::path::PathBuf>,
    out: &mut BreakLinkResult,
    table_in: &mut Option<String>,
) -> std::result::Result<Session, String> {
    if link.path.is_empty() {
        return Err("it was linked from a design open in the session that has no file, so there is no history to read".into());
    }
    let file = resolve(s.design_path(), &link.path);
    let shown = file.display().to_string();
    if stack.iter().any(|f| super::same_file(f, &file)) {
        return Err(format!("{shown} links back to a design it is linked into"));
    }
    if stack.len() > MAX_LINK_DEPTH {
        return Err(format!("{shown}: links inside linked designs go more than {MAX_LINK_DEPTH} deep"));
    }
    let bytes = super::read_linked_file(&file, s.design_path(), false).map_err(|p| p.reason)?;
    let (mut doc, saved) = super::parse_design_bytes(&super::Source::File(file.clone()), &bytes).map_err(|e| e.to_string())?;
    doc.runs_on = solidcraft_doc::kernel_stamp::RunsOn::as_here();
    let mut part = Session::opened_at_validating(doc, saved.as_ref(), Some(&shown), s.validation());
    out.notices.extend(super::super::kept_body::settle_linked(&mut part, &bytes).into_iter().map(|note| format!("{shown}: {note}")));
    if !part.doc.configs.is_empty() {
        *table_in = Some(shown.clone());
    }
    as_linked(&mut part, link, &shown)?;
    stack.push(absolute(&file));
    let nested: Vec<(u64, DesignLink)> = part.doc.links.iter().map(|(c, l)| (*c, l.clone())).collect();
    for (c, inner) in nested {
        let name = part.doc.components.iter().find(|x| x.id == c).map(|x| x.name.clone()).unwrap_or_default();
        let inner_file = resolve(part.design_path(), &inner.path).display().to_string();
        if !inner.is_design() {
            part.doc_mut().links.remove(&c);
            out.notices.push(format!("{name} in {shown} was linked to {inner_file}, which has no history: it comes in as imported bodies"));
            continue;
        }
        let mut inner_out = empty_reply();
        let mut inner_table = None;
        match bring_history(&part, c, &inner, stack, &mut inner_out, &mut inner_table) {
            Ok(next) => {
                if table_in.is_none() && !next.doc.configs.is_empty() {
                    *table_in = inner_table;
                }
                part = next;
                out.nested_links.push(inner_file);
            }
            Err(why) => {
                part.doc_mut().links.remove(&c);
                let warning =
                    format!("the history of {name} in {shown} couldn't be brought in, so it comes in as its bodies, without history: {why}");
                out.missed.push(warning.clone());
                out.warnings.push(warning);
            }
        }
        out.nested_links.extend(inner_out.nested_links);
        out.notices.extend(inner_out.notices);
        out.warnings.extend(inner_out.warnings);
        out.missed.extend(inner_out.missed);
    }
    stack.pop();
    if let Some(e) = part.model.results.iter().find_map(|r| r.error.as_ref()) {
        return Err(format!("{shown} has a feature that fails ({e})"));
    }
    Ok(part)
}

/// Brings `part`, opened from its file `shown`, to the configuration `link` selects and the values it sets.
fn as_linked(part: &mut Session, link: &DesignLink, shown: &str) -> std::result::Result<(), String> {
    if let Some(row) = link.configuration {
        if part.doc.configs.row_identity(row) != link.configuration_identity {
            let why = super::configuration_mismatch(&part.doc, row);
            return Err(format!("{shown}: configuration `{row}` {why}; select a configuration again"));
        }
        part.execute("config.activate", &json!({"row": row})).map_err(|e| format!("{shown}: {e}"))?;
    }
    if !link.parameters.is_empty() {
        // The link's own values on top of the row, as the linked part is built.
        let values: Vec<(String, String)> = link.parameters.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut next = (*part.doc).clone();
        next.set_parameters_within_limits(&values).map_err(|e| format!("{shown}: {e}"))?;
        *part.doc_mut() = next;
        part.refresh();
    }
    Ok(())
}

/// The design `link` of `s` brings in, opened from its own file as the link has it, for its welds, which no link carries; its own
/// links are kept. `None` where it has no weld and links no design.
pub(in crate::cmd) fn opened_for_welds(s: &Session, link: &DesignLink) -> std::result::Result<Option<Session>, String> {
    if link.path.is_empty() {
        return Err("it was linked from a design open in the session that has no file".into());
    }
    let file = resolve(s.path.as_deref(), &link.path);
    let shown = file.display().to_string();
    let bytes = super::read_linked_file(&file, s.path.as_deref(), false).map_err(|p| p.reason)?;
    let (doc, saved) = super::parse_design_bytes(&super::Source::File(file), &bytes).map_err(|e| e.to_string())?;
    if doc.welds.is_empty() && doc.links.is_empty() {
        return Ok(None);
    }
    let mut part = Session::opened_at_validating(doc, saved.as_ref(), Some(&shown), s.validation());
    as_linked(&mut part, link, &shown)?;
    Ok(Some(part))
}

/// A Break Link reply with nothing in it yet.
fn empty_reply() -> BreakLinkResult {
    BreakLinkResult {
        component: 0,
        path: String::new(),
        history: false,
        features: Vec::new(),
        components: 0,
        parameters: Vec::new(),
        renamed_parameters: Vec::new(),
        nested_links: Vec::new(),
        notices: Vec::new(),
        warnings: Vec::new(),
        missed: Vec::new(),
        param_warnings: Vec::new(),
    }
}

/// A placement of a body that the history brought into a component builds.
struct PlacedBody {
    /// The body's name in the model.
    name: String,
    /// The placements from the component down to the one that shows the body.
    path: Vec<u64>,
    /// The frame that puts the body's geometry in the component's coordinates.
    frame: Mat,
    /// Its component's first placement, which shows the body under its own name.
    first: bool,
}

/// Every placement inside `comp` (placed at `at`) of the bodies the features `ids` build.
fn placed_inside(s: &Session, comp: u64, at: &[u64], ids: &BTreeSet<u64>) -> std::result::Result<Vec<PlacedBody>, String> {
    let state = s.model.state();
    // The bodies of each component, with the way to its first placement.
    let mut bodies: BTreeMap<u64, (Vec<u64>, Vec<&ModelBody>)> = BTreeMap::new();
    for (b, owner) in state.bodies.iter().zip(s.doc.model_body_components(&state)) {
        if ids.contains(&b.feature) {
            bodies.entry(owner).or_insert_with(|| (s.doc.first_path(owner), Vec::new())).1.push(b);
        }
    }
    let placements = s.doc.all_placements_within(comp).ok_or("it places more parts than Break Link can compare")?;
    let mut out = Vec::new();
    for (component, path, m) in placements {
        let Some((first_path, bodies)) = bodies.get(&component) else { continue };
        let first = [at, &path].concat() == *first_path;
        out.extend(bodies.iter().map(|b| PlacedBody { name: b.name.clone(), path: path.clone(), frame: s.doc.placed_body_frame(b, &m), first }));
    }
    Ok(out)
}

/// Which of `placed`, the bodies the history builds in `next`, each of `old_bodies` is, the linked
/// bodies in `s`. The link has a body for each placement of a part, the history one body for the
/// part, so each linked body is one placement and no two are the same one: the body that has the
/// name it has here, if that is the same solid at the same place, else another one that is (names
/// can be exchanged here). One that none is (this design cut it, say) is told by its name alone:
/// the caller compares the whole design. Where that leaves one with none, the names alone tell all of
/// them, and it is an error if one has no body of its name.
fn placements_of_linked(s: &Session, old_bodies: &[&ModelBody], next: &Session, placed: &[PlacedBody]) -> std::result::Result<Vec<usize>, String> {
    // Each is measured once, however many there are to compare.
    let shape = |b: &ModelBody, frame: &Mat| {
        let there = solidcraft_kernel::transform_matrix(&b.body, *frame).map_err(|e| e.to_string())?;
        Shape::of(&there).map_err(|e| e.to_string())
    };
    let olds: Vec<(&ModelBody, Mat)> =
        old_bodies.iter().map(|b| (*b, s.doc.model_body_offset(b).copied().unwrap_or(solidcraft_doc::IDENTITY))).collect();
    let ours: Vec<Option<Shape>> = on_all_cores(&olds, |(b, offset)| shape(b, offset)).into_iter().map(Result::ok).collect();
    let state = next.model.state();
    let built = |p: &PlacedBody| state.body(&p.name).ok_or_else(|| format!("no body {}", p.name));
    let theirs: Vec<Option<Shape>> = on_all_cores(placed, |p| shape(built(p)?, &p.frame)).into_iter().map(Result::ok).collect();
    let same = |old: usize, new: usize| match (ours.get(old), theirs.get(new)) {
        (Some(Some(a)), Some(Some(b))) => a.matches(b),
        _ => false,
    };
    let own_names: std::collections::HashMap<&str, usize> =
        placed.iter().enumerate().filter(|(_, p)| p.first).map(|(i, p)| (p.name.as_str(), i)).collect();
    let named = |old: &ModelBody| own_names.get(old.name.as_str()).copied();
    let mut found: Vec<Option<usize>> = old_bodies.iter().enumerate().map(|(i, old)| named(old).filter(|at| same(i, *at))).collect();
    let taken: BTreeSet<usize> = found.iter().flatten().copied().collect();
    let mut free: Vec<usize> = (0..placed.len()).filter(|at| !taken.contains(at)).collect();
    for (i, slot) in found.iter_mut().enumerate().filter(|(_, slot)| slot.is_none()) {
        if let Some(at) = free.iter().position(|at| same(i, *at)) {
            *slot = Some(free.remove(at));
        }
    }
    let mut out = Vec::with_capacity(old_bodies.len());
    let mut missing = None;
    for (old, slot) in old_bodies.iter().zip(found) {
        match slot.or_else(|| named(old).filter(|at| free.contains(at))) {
            Some(at) => out.push(at),
            None => missing = missing.or(Some(old)),
        }
    }
    let Some(missing) = missing else { return Ok(out) };
    // Until the cuts and joins made here know the history's faces ([`rename_kept_pieces`]), a piece
    // can have the name of another, and the shapes of some then tell the wrong ones apart.
    let all_named: Option<Vec<usize>> = old_bodies.iter().map(|old| named(old)).collect();
    all_named.ok_or_else(|| format!("the history doesn't build body {} as this design has it", missing.name))
}

/// A design with a linked design's history built in place of the linked bodies.
struct BuiltIn {
    next: Session,
    /// The reply of the copy, and what it brought by its old names.
    copy: Value,
    copied: crate::cmd::component_clone::Copied,
    /// The features that came in, in timeline order.
    features: Vec<u64>,
    /// The bodies they build where they are placed, and which of those each linked body is.
    placed: Vec<PlacedBody>,
    found: Vec<usize>,
    /// The names the linked bodies have here, by the names the history gives them.
    renames: BTreeMap<String, String>,
}

/// `t` with the history of `part` in component `comp` (placed at `path`), at `at` in the timeline;
/// `t` is `s` without the linked bodies `old_bodies`. With `with_configs`, `part`'s configurations
/// are to follow.
fn build_in(
    s: &Session,
    t: &Session,
    part: &Session,
    comp: u64,
    path: &[u64],
    at: usize,
    old_bodies: &[&ModelBody],
    with_configs: bool,
) -> std::result::Result<BuiltIn, String> {
    let mut origin = crate::cmd::component_clone::Source::other_design(part);
    origin.with_configs = with_configs;
    let (mut next, copy, copied) = crate::cmd::component_clone::build_into(t, &origin, 0, comp, path.to_vec()).map_err(refusal)?;
    let features: Vec<u64> = copy["features"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    super::move_features_to(next.doc_mut(), &features, at);
    next.refresh();
    let placed = placed_inside(&next, comp, path, &features.iter().copied().collect())?;
    let found = placements_of_linked(s, old_bodies, &next, &placed)?;
    let renames = old_bodies
        .iter()
        .zip(&found)
        .filter_map(|(old, i)| placed.get(*i).filter(|p| p.first && p.name != old.name).map(|p| (p.name.clone(), old.name.clone())))
        .collect();
    Ok(BuiltIn { next, copy, copied, features, placed, found, renames })
}

/// What `e` says, without the command it is about.
fn refusal(e: EngineError) -> String {
    match e {
        EngineError::BadParams { msg, .. } => msg,
        other => other.to_string(),
    }
}

/// `s` with the history of the design `comp` is linked to (`link`) in place of the linked
/// bodies, as Paste from Another Design copies a design's components
/// (`component_clone::build_into`): at the Import feature's place in the timeline, the bodies
/// keeping the names they have here, joints on their faces kept on the same faces, and the
/// looks and materials given here kept. A part that design places more than once is one body with
/// as many placements (#39552), where the link had a body for each: the first placement's body
/// gives the name, looks and material. The design has to look as it did before, or nothing changes
/// and the error says why.
fn bring_history(
    s: &Session,
    comp: u64,
    link: &DesignLink,
    stack: &mut Vec<std::path::PathBuf>,
    out: &mut BreakLinkResult,
    table_in: &mut Option<String>,
) -> std::result::Result<Session, String> {
    let (told, nested) = (out.notices.len(), out.nested_links.len());
    let brought = history_brought_in(s, comp, link, stack, out, table_in);
    if brought.is_err() {
        // What the notices say came in did not, nor did the links inside.
        out.notices.truncate(told);
        out.nested_links.truncate(nested);
    }
    brought
}

/// [`bring_history`], whose notices tell of a history that may be refused in the end.
fn history_brought_in(
    s: &Session,
    comp: u64,
    link: &DesignLink,
    stack: &mut Vec<std::path::PathBuf>,
    out: &mut BreakLinkResult,
    table_in: &mut Option<String>,
) -> std::result::Result<Session, String> {
    let part = open_linked(s, link, stack, out, table_in)?;
    let cmd = "component.break_link";
    let text = refusal;
    let name = s.doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone()).unwrap_or_default();
    let old_state = s.model.state();
    let mesh = link_mesh_feature(s, comp, link).map(|(f, _)| f);
    let linked = |b: &ModelBody| b.feature == link.feature || Some(b.feature) == mesh;
    let old_bodies: Vec<&ModelBody> = old_state.bodies.iter().filter(|b| linked(b)).collect();
    if s.doc.feature(link.feature).is_some_and(|f| f.made_component.is_some()) {
        return Err("its Import feature holds a component tree of its own".into());
    }
    let before = Before::take(s).map_err(text)?;
    // A material the link itself gave a body goes with it: a frame's body has its frame's, which
    // its history brings.
    let slots = crate::cmd::component_link::linked_body_slots(s, link.feature);
    let from_link = |old: &ModelBody| {
        let slot = slots.iter().find(|(name, _)| *name == old.name);
        slot.and_then(|(_, slot)| link.inherited.get(*slot)).is_some_and(|given| {
            let now = s.doc.materials.get(&old.name).map_or(solidcraft_doc::DEFAULT_MATERIAL, String::as_str);
            now == given.material && crate::cmd::component_link::material_fingerprint(&s.doc, now).ok().as_ref() == Some(&given.material_fingerprint)
        })
    };
    let measured = measurements::standing(s);
    let mut t = s.scratch();
    for old in old_bodies.iter().filter(|b| from_link(b)) {
        t.doc_mut().materials.remove(&old.name);
    }
    t.doc_mut().links.remove(&comp);
    let at = t.doc.feature_index(link.feature).unwrap_or(t.doc.features.len());
    for id in [Some(link.feature), mesh].into_iter().flatten() {
        t.doc_mut().delete_feature(id).map_err(|e| e.to_string())?;
    }
    t.refresh();
    let path = t.doc.first_path(comp);
    // The linked design's configurations come too, unless this design has its own.
    let with_configs = s.doc.configs.is_empty() && !part.doc.configs.is_empty();
    // The bodies keep the names they have here: those the copy named otherwise (renamed here, or
    // numbered apart from another body) are found by their shape and renamed.
    let mut built = build_in(s, &t, &part, comp, &path, at, &old_bodies, with_configs)?;
    let linked_name = |name: &String| old_bodies.iter().any(|b| b.name == *name);
    let exchanged = built.renames.keys().any(linked_name);
    if exchanged {
        // The history gives one linked body the name another has here. What this design records
        // under that name is the other's, and the renames below would take it along: it first goes
        // to the name the history gives the body it is about.
        let renames = std::mem::take(&mut built.renames);
        let gone: BTreeSet<String> = renames.keys().filter(|name| linked_name(name) && !renames.values().any(|to| to == *name)).cloned().collect();
        let back: Vec<(String, String)> = renames.iter().map(|(from, to)| (to.clone(), from.clone())).collect();
        let d = t.doc_mut();
        let reserved = d.reserved_body_names.clone();
        d.forget_bodies(&gone);
        d.rename_body_keys_batch(&back);
        d.reserved_body_names = reserved;
        t.refresh();
        built = build_in(s, &t, &part, comp, &path, at, &old_bodies, with_configs)?;
        if built.renames != renames {
            return Err("the names of its bodies were exchanged here, and the history can't be told which is which".into());
        }
    }
    let BuiltIn { mut next, copy, mut copied, features: new_ids, mut placed, found, renames } = built;
    let ids: BTreeSet<u64> = new_ids.iter().copied().collect();
    let steps: Vec<(String, String)> = if exchanged {
        // Through names nothing has, as each new name can be another body's until that is renamed.
        let state = next.model.state();
        let free = (1..).map(|n| format!("Break Link {n}")).filter(|name| state.body(name).is_none() && !linked_name(name));
        let through: Vec<String> = free.take(renames.len()).collect();
        let (aside, back) = (renames.keys().cloned().zip(through.iter().cloned()), through.iter().cloned().zip(renames.values().cloned()));
        aside.chain(back).collect()
    } else {
        renames.iter().map(|(from, to)| (from.clone(), to.clone())).collect()
    };
    for (from, to) in &steps {
        next.execute("body.rename", &json!({"body": from, "name": to})).map_err(text)?;
    }
    if exchanged {
        // To this design no body was renamed: nothing it hides or draws by name is to follow.
        let d = next.doc_mut();
        d.body_name_log = s.doc.body_name_log.clone();
        d.drawings = s.doc.drawings.clone();
    }
    for p in &mut placed {
        if let Some(name) = renames.get(&p.name) {
            p.name.clone_from(name);
        }
    }
    for body in copied.config_maps.bodies.values_mut() {
        if let Some(name) = renames.get(body) {
            body.clone_from(name);
        }
    }
    let matched: Vec<(&ModelBody, &PlacedBody)> = old_bodies.iter().zip(&found).filter_map(|(old, i)| Some((*old, placed.get(*i)?))).collect();
    // What takes a linked body's geometry to the geometry of the body it is a placement of.
    let onto = |old: &ModelBody, p: &PlacedBody| {
        let offset = s.doc.model_body_offset(old).copied().unwrap_or(solidcraft_doc::IDENTITY);
        solidcraft_doc::mat_inverse(&p.frame).map(|m| solidcraft_doc::mat_mul(&m, &offset))
    };
    let firsts: BTreeMap<&str, (&ModelBody, &PlacedBody)> =
        matched.iter().filter(|(_, p)| p.first).map(|(old, p)| (p.name.as_str(), (*old, *p))).collect();
    let further: Vec<(&ModelBody, &PlacedBody)> = matched.iter().filter(|(_, p)| !p.first).copied().collect();
    let mut merged = Vec::new();
    for (old, p) in &further {
        let Some((first, at)) = firsts.get(p.name.as_str()) else { continue };
        // From the further placement's geometry to the body's, and out to the first one's.
        let moved = onto(old, p).zip(onto(first, at).and_then(|m| solidcraft_doc::mat_inverse(&m))).map(|(m, out)| solidcraft_doc::mat_mul(&out, &m));
        let unlike = match moved {
            Some(m) => s.doc.body_records_unlike(first, old, &m, at_point_tolerance(first)),
            None => vec!["what is set on it"],
        };
        if !unlike.is_empty() {
            merged.push(format!("{} (as {}: {})", old.name, first.name, unlike.join(", ")));
        }
    }
    // Said only once the history is in.
    let mut warnings = Vec::new();
    if !merged.is_empty() {
        warnings.push(format!(
            "these bodies are further placements of one body now, so what is set on that body counts for them, not what was set on them here: {}",
            merged.join("; ")
        ));
    }
    // This design's looks and materials of the linked bodies stay, over the design's own.
    {
        let follows: BTreeSet<&str> =
            old_bodies.iter().filter(|b| next.doc.body_origins.contains_key(&b.name) && from_link(b)).map(|b| b.name.as_str()).collect();
        let d = next.doc_mut();
        for old in matched.iter().filter(|(_, p)| p.first).map(|(old, _)| old) {
            match s.doc.appearances.bodies.get(&old.name) {
                Some(look) => d.appearances.bodies.insert(old.name.clone(), look.clone()),
                None => d.appearances.bodies.remove(&old.name),
            };
            match s.doc.identification_body(&old.name) {
                Some(tint) => d.identification.bodies.insert(old.name.clone(), tint),
                None => d.identification.bodies.remove(&old.name),
            };
            match s.doc.materials.get(&old.name) {
                _ if follows.contains(old.name.as_str()) => None,
                Some(m) => d.materials.insert(old.name.clone(), m.clone()),
                None => d.materials.remove(&old.name),
            };
        }
        // The face looks given here are found again where they are; the design's own copies of
        // them go.
        let ours = t.doc.appearances.faces.len();
        let names: BTreeSet<&str> = old_bodies.iter().map(|b| b.name.as_str()).collect();
        let mut index = 0;
        d.appearances.faces.retain(|f| {
            index += 1;
            index <= ours || !names.contains(f.body.as_str())
        });
        // Nothing stays recorded for the names of the further placements: no body has them.
        if !further.is_empty() {
            d.forget_bodies(&further.iter().map(|(old, _)| old.name.clone()).filter(|name| !firsts.contains_key(name.as_str())).collect());
        }
    }
    next.refresh();
    // Each linked body as the history builds it, under its name here and where it is here.
    let state = next.model.state();
    let now = on_all_cores(&matched, |(old, p)| {
        let body = state.body(&p.name).ok_or_else(|| format!("the history doesn't build body {}", old.name))?;
        let mut there = state.body_in_frame(body, &p.frame).map_err(|e| e.to_string())?;
        there.name.clone_from(&old.name);
        Ok(there)
    });
    let now: Vec<ModelBody> = now.into_iter().collect::<Result<_>>().map_err(text)?;
    let now: Vec<&ModelBody> = now.iter().collect();
    drop(state);
    let mut faces = next.doc.appearances.faces.clone();
    for f in &mut faces {
        let Some((old, p)) = firsts.get(f.body.as_str()) else { continue };
        if let Some(name) = f.name.as_mut()
            && let Some(new) = renamed(&old_state, &now, name, f.point)
        {
            *name = new;
            f.certificate = None;
        }
        if let Some(onto) = onto(old, p).filter(|m| !solidcraft_doc::is_identity(m)) {
            f.point = solidcraft_doc::apply_point(&onto, f.point);
        }
    }
    next.doc_mut().appearances.faces = faces;
    next.refresh();
    let own: BTreeSet<u64> = next.doc.occurrences.iter().filter(|o| o.component == comp).map(|o| o.id).collect();
    let mut held = Vec::new();
    rename_joint_faces_on(&mut next, &old_state, &now, &own, false, Some((&*s.doc, &mut held)));
    if !held.is_empty() {
        let (stay, follow) =
            if held.len() == 1 { ("stays where it is, as a frame", "follows") } else { ("stay where they are, as frames", "follow") };
        warnings.push(format!(
            "{name}: {} {stay} on its occurrence, and no longer {follow} the faces or edges picked: pick those again on the component that now has them",
            held.join(", ")
        ));
    }
    // What this design shows of the linked bodies by another name now: a further placement is
    // named by its way down from the root.
    let (before_names, now_names) = (s.placed_body_names(), next.placed_body_names());
    let mut shown: BTreeMap<String, String> = BTreeMap::new();
    for (_, at, _) in s.doc.placements().into_iter().filter(|(component, ..)| *component == comp) {
        for (old, p) in &matched {
            let was = before_names.get(&(old.name.clone(), at.clone()));
            let is = now_names.get(&(p.name.clone(), [at.as_slice(), &p.path].concat()));
            if let Some((was, is)) = was.zip(is).filter(|(was, is)| was != is) {
                shown.insert(was.clone(), is.clone());
            }
        }
    }
    {
        // A rename above takes a selection, annotation or contact saved under the new name for one of a body
        // that is gone. The saved ones are of the linked bodies, by the names they had.
        let d = next.doc_mut();
        d.named_selections = s.doc.named_selections.clone();
        for plane in &mut d.annotations.planes {
            if let Some(saved) = s.doc.annotations.plane(plane.id) {
                plane.clone_from(saved);
            }
        }
        d.assembly.intended_contacts = s.doc.assembly.intended_contacts.clone();
        for side in d.assembly.intended_contacts.iter_mut().flat_map(|c| [&mut c.a, &mut c.b]) {
            if let solidcraft_doc::motion::ContactSide::Body(name) = side
                && let Some(new) = shown.get(name.as_str())
            {
                name.clone_from(new);
            }
        }
    }
    rename_picks_of_linked_bodies(&mut next, &old_state, &old_bodies, &now, &ids);
    // A measurement kept on a further placement is on the one body there is now, in that placement.
    rename_measured_bodies(&mut next, &old_state, &measured, &linked, &|b| ids.contains(&b.feature), &own, &LinkBodies::default());
    // What is projected from a further placement stays as it is: a projection is of a body where that
    // body's first placement shows it, so on the one body there is now it would be drawn elsewhere.
    let of_further = |link: &&solidcraft_sketch::Link| link.source.bodies().iter().any(|b| further.iter().any(|(old, _)| old.name == *b));
    let projected = s.doc.annotations.planes.iter().flat_map(|plane| &plane.sketch.links).filter(of_further).count();
    if projected > 0 {
        let what = if projected == 1 { "projection" } else { "projections" };
        warnings.push(format!(
            "{name}: {projected} {what} on annotation planes, of bodies that are further placements of one body now, could not be carried over and read lost: project those again"
        ));
    }
    {
        let world = s.world_state().map_err(text)?;
        let at = matched.iter().map(|(old, p)| {
            let place = references::Place { name: p.name.clone(), below: p.path.clone(), first: p.first, onto: onto(old, p) };
            (old.name.clone(), place)
        });
        let placed = references::Placed { doc: &s.doc, at: at.collect(), shown: &shown };
        references::follow_faces(&mut next, &references::InPlace::new(old_bodies.iter().copied(), &world, now.clone()).placed(placed));
    }
    if exchanged {
        let (now, was) = (&mut next.visibility, &s.visibility);
        now.hidden_bodies.clone_from(&was.hidden_bodies);
        now.locked_bodies.clone_from(&was.locked_bodies);
        now.before_isolate.clone_from(&was.before_isolate);
        now.opacity = was.opacity.clone();
    }
    crate::cmd::browser::follow_moved_bodies(&mut next, &shown);
    for (drawing, n) in follow_drawings(&mut next, s, comp, &old_state, &matched, &now) {
        let what = if n == 1 { "reference" } else { "references" };
        warnings.push(format!(
            "{name}: {n} {what} of drawing `{drawing}` to its bodies could not be carried over and read lost: Check Drawing lists them"
        ));
    }

    // A converted weld whose bead was the linked body stays converted: the bead is the history's now
    if next.doc.weld_bodies.iter().any(|b| b.feature == link.feature) {
        let makers: BTreeSet<u64> = next.model.state().bodies.iter().map(|b| b.feature).filter(|f| ids.contains(f)).collect();
        let d = next.doc_mut();
        let (linked, mut others): (Vec<_>, Vec<_>) = std::mem::take(&mut d.weld_bodies).into_iter().partition(|b| b.feature == link.feature);
        for bead in linked {
            others.extend(makers.iter().map(|feature| solidcraft_doc::weld::WeldBody { feature: *feature, ..bead.clone() }));
        }
        d.weld_bodies = others;
    }
    next.refresh();
    rename_kept_pieces(&mut next, s, &ids);
    follow_faces_of_curves(&mut next, &faces_of_curves(s));
    // (after the curves: a circle or edge that gives a motion can be on a body made along one)
    let lost = lost_couplings(&s.doc, &old_state, &next);
    if !lost.is_empty() {
        let (find, its) = if lost.len() == 1 { ("no longer finds", "its") } else { ("no longer find", "their") };
        warnings.push(format!(
            "{name}: {} {find} the circle or edges that gave {its} motion: pick those again on the component that now has them",
            lost.join(", ")
        ));
    }
    number_the_only_part(&mut next, s, comp, &new_ids);
    if !part.doc.configs.is_empty() {
        // A design with no table of its own has the one of a design it links.
        let file = table_in.clone().unwrap_or_else(|| resolve(s.design_path(), &link.path).display().to_string());
        if let Some(why) = &copied.table_refused {
            out.notices.push(format!("{name}: the configuration table of {file} could not be brought in with its parameters: {why}"));
        } else if with_configs {
            let materials = next.doc.user_materials.clone();
            match bring_configurations(&mut next, &part, &copied) {
                Ok(left_out) => {
                    if !left_out.is_empty() {
                        out.notices.push(format!(
                            "{name}: the configuration table came in without {}, which could not be carried over: {file} keeps the whole table",
                            left_out.join(", ")
                        ));
                    }
                    // The link's own values are what was built, whatever the active row says.
                    let own: Vec<&str> = link
                        .parameters
                        .keys()
                        .filter_map(|key| copied.config_maps.parameters.get(key))
                        .filter(|here| next.doc.configs.columns.iter().any(|c| matches!(c, Column::Param(n) if n == *here)))
                        .map(String::as_str)
                        .collect();
                    if !own.is_empty() {
                        out.notices
                            .push(format!("{name} keeps the link's own value of {}: activating a configuration row replaces it", own.join(", ")));
                    }
                }
                Err(why) => {
                    next.doc_mut().user_materials = materials;
                    out.notices.push(format!("{name}: the configuration table of {file} could not be brought in: {why}"));
                }
            }
            next.refresh();
        } else {
            let mut rows: Vec<&str> = part.doc.configs.rows.iter().take(MAX_NAMED_ROWS).map(|r| r.name.as_str()).collect();
            if part.doc.configs.rows.len() > MAX_NAMED_ROWS {
                rows.push("and more");
            }
            let stay = if rows.is_empty() { String::new() } else { format!(". Its rows stay in that file: {}", rows.join(", ")) };
            out.notices.push(format!("{name}: the configuration table of {file} was not brought in, since there is a table here already{stay}"));
        }
    }
    crate::cmd::weld_along::onto_new_bodies(&mut next, &before.world, &linked, &|b| ids.contains(&b.feature), &shown);
    out.notices.extend(crate::cmd::weld_along::bring(&mut next, &part, comp, &copied));
    next.refresh();
    warnings.extend(before.check(&next, cmd, &name, HistoryChange::BroughtIn).map_err(text)?);
    out.warnings.extend(warnings);
    out.features = next.doc.features.iter().filter(|f| ids.contains(&f.id)).map(|f| f.name.clone()).collect();
    out.components = copy["components"].as_u64().unwrap_or(1).saturating_sub(1) as usize;
    out.parameters = copied.parameters.values().cloned().collect();
    out.renamed_parameters =
        copied.parameters.iter().filter(|(from, to)| from != to).map(|(from, to)| RenamedParameter { from: from.clone(), to: to.clone() }).collect();
    out.notices.extend(copy["notices"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
    Ok(next)
}

/// The most rows a notice names.
const MAX_NAMED_ROWS: usize = 20;

/// Give `next`, which has no configuration table, the table of the linked design `part` whose
/// history was copied into it as `copied` says. A material only a row names comes along, and a
/// number typed without a unit keeps the unit it had there. Returns what was left out.
fn bring_configurations(next: &mut Session, part: &Session, copied: &crate::cmd::component_clone::Copied) -> Result<Vec<String>> {
    // A stand-in body to bring a row's material by, taken off again.
    const ROW_MATERIAL: &str = "\u{0}configuration";
    let mut source = (*part.doc).clone();
    if source.units != next.doc.units {
        // A feature's input reads a number or a sum (`10 / 2`) in the design's units, so its cells
        // are written with the unit they had; a user parameter reads its cells in its own unit,
        // which came with it.
        let units = source.units.clone();
        source.preserve_configuration_units(&units, &[], &|cell, values| crate::cmd::clipboard_foreign::cell_with_unit(cell, &units, values));
    }
    for (index, column) in part.doc.configs.columns.iter().enumerate() {
        if !matches!(column, Column::Material(body) if copied.config_maps.bodies.contains_key(body)) {
            continue;
        }
        for row in &mut source.configs.rows {
            let Some(used) = row.cells.get(index).filter(|used| part.doc.user_material(used).is_some()).cloned() else { continue };
            crate::cmd::component_clone::bring_materials(next, &part.doc, &[(ROW_MATERIAL.to_string(), used)], &[])?;
            if let Some(here) = next.doc_mut().materials.remove(ROW_MATERIAL)
                && let Some(cell) = std::sync::Arc::make_mut(row).cells.get_mut(index)
            {
                *cell = here;
            }
        }
    }
    Ok(next.doc_mut().import_configuration_table(&source, &copied.config_maps, &copied.joints)?)
}

/// A linked design that is one component holding all its bodies showed here as one part, with the
/// design's part number. Break Link puts that component a level down, where the bill of materials
/// counts it, so it takes the part number, description and revision it lacks (#27980). Not one
/// placed more than once: the design's number is for all its placements together.
fn number_the_only_part(next: &mut Session, s: &Session, comp: u64, new_features: &[u64]) {
    let mut added = next.doc.components.iter().filter(|c| !s.doc.components.iter().any(|old| old.id == c.id));
    let (Some(only), None) = (added.next().map(|c| c.id), added.next()) else { return };
    if next.doc.occurrences.iter().filter(|o| o.component == only).count() > 1 {
        return;
    }
    let state = next.model.state();
    let mut brought = state.bodies.iter().filter(|b| new_features.contains(&b.feature)).peekable();
    if brought.peek().is_none() || !brought.all(|b| next.doc.model_body_component(b) == only) {
        return;
    }
    drop(state);
    let Some(ours) = s.doc.components.iter().find(|c| c.id == comp).map(|c| c.metadata.clone()) else { return };
    if let Some(part) = next.doc_mut().components.iter_mut().find(|c| c.id == only) {
        for key in solidcraft_doc::metadata::BOM_KEYS {
            if let Some(value) = ours.0.get(*key) {
                part.metadata.0.entry(key.to_string()).or_insert_with(|| value.clone());
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("solidcraft-extract-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // macOS's temporary folder is under /var, a link to /private/var, and a design opened from
        // it names its links by their real path; the folder's own real path keeps the two alike.
        // (Windows' real path is a `\\?\` path, so only macOS.)
        if cfg!(target_os = "macos") { dir.canonicalize().unwrap_or(dir) } else { dir }
    }

    fn volumes(s: &Session) -> BTreeMap<String, i64> {
        s.world_state()
            .unwrap()
            .bodies
            .iter()
            .map(|b| (b.name.clone(), (solidcraft_kernel::measure(&b.body).unwrap().volume * 1000.0).round() as i64))
            .collect()
    }

    fn centroids(s: &Session) -> BTreeMap<String, [i64; 3]> {
        s.world_state()
            .unwrap()
            .bodies
            .iter()
            .map(|b| {
                let c = solidcraft_kernel::measure(&b.body).unwrap().centroid;
                (b.name.clone(), [c.x, c.y, c.z].map(|v| (v * 1000.0).round() as i64))
            })
            .collect()
    }

    /// Where the bodies are, whatever they are called: volumes to the mm³ and centres to 0.01 mm,
    /// coarser than what a link's STEP round trip changes in a round face.
    fn shapes(s: &Session) -> Vec<[i64; 4]> {
        let mut out: Vec<[i64; 4]> = s
            .world_state()
            .unwrap()
            .bodies
            .iter()
            .map(|b| {
                let m = solidcraft_kernel::measure(&b.body).unwrap();
                let c = [m.centroid.x, m.centroid.y, m.centroid.z].map(|v| (v * 100.0).round() as i64);
                [m.volume.round() as i64, c[0], c[1], c[2]]
            })
            .collect();
        out.sort_unstable();
        out
    }

    /// A design with a moved Plate component (a box sized by a parameter, with a Pin subcomponent
    /// held to it by a joint) next to an Other component.
    fn assembly() -> (Session, u64, u64) {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "plate_h", "expression": "12 mm"}));
        run(&mut s, "parameters.add", json!({"name": "unused", "expression": "3 mm"}));
        let plate = run(&mut s, "component.create", json!({"name": "Plate", "grounded": false}));
        let (plate, plate_occ) = (plate["component"].as_u64().unwrap(), plate["occurrence"].as_u64().unwrap());
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "plate_h", "body_name": "PlateBody"}));
        let pin = run(&mut s, "component.create", json!({"name": "Pin", "parent": plate}));
        let pin_occ = pin["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 20, "body_name": "PinBody"}));
        run(&mut s, "occurrence.move", json!({"occurrence": pin_occ, "translate": [5, 5, 0]}));
        run(
            &mut s,
            "joint.create",
            json!({"name": "PinHold", "type": "rigid", "a": {"occurrence": plate_occ, "point": [0, 0, 0]}, "b": {"occurrence": pin_occ, "point": [5, 5, 0]}, "quiet": true}),
        );
        run(&mut s, "component.activate", json!({"component": 0}));
        let other = run(&mut s, "component.create", json!({"name": "Other"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "OtherBody"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.move", json!({"occurrence": plate_occ, "translate": [100, 0, 0]}));
        (s, plate, other)
    }

    #[test]
    fn the_new_design_keeps_the_parameters_its_parts_quantities_and_part_numbers_name() {
        let dir = std::env::temp_dir().join(format!("solidcraft-extract-parameters-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "span", "expression": "500 mm"}));
        run(&mut s, "parameters.add", json!({"name": "code", "expression": "7 mm"}));
        run(&mut s, "parameters.add", json!({"name": "unused", "expression": "3 mm"}));
        let unit = run(&mut s, "component.create", json!({"name": "Unit"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let cable = run(&mut s, "component.create", json!({"name": "Cable", "parent": unit, "virtual": true, "bom_quantity": "2 * span + 50 mm"}))
            ["component"]
            .clone();
        run(&mut s, "component.metadata.set", json!({"component": cable, "part_number_expression": "'CAB-' + number(code, 0)"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let path = dir.join("unit.solidcraft");
        run(&mut s, "component.extract", json!({"component": unit, "path": path}));

        let mut new = Session::default();
        run(&mut new, "doc.open", json!({"path": path}));
        let row = |new: &mut Session| run(new, "assembly.bom", json!({}))["rows"][0].clone();
        let cable = row(&mut new);
        assert_eq!((&cable["quantity"], &cable["part_number"]), (&json!(1050.0), &json!("CAB-7")), "{cable}");
        // They still follow the parameters there.
        run(&mut new, "parameters.change", json!({"name": "span", "expression": "700 mm"}));
        run(&mut new, "parameters.change", json!({"name": "code", "expression": "9 mm"}));
        let cable = row(&mut new);
        assert_eq!((&cable["quantity"], &cable["part_number"]), (&json!(1450.0), &json!("CAB-9")), "{cable}");
        assert!(!new.doc.params.iter().any(|p| p.name == "unused"), "a parameter nothing names still stays behind");
    }

    /// Motion study curves and parameter keys name parameters too.
    #[test]
    fn the_new_design_keeps_the_parameters_its_motion_study_curves_and_parameter_keys_name() {
        let dir = folder("study-parameters");
        let (mut s, plate, _) = assembly();
        for (name, value) in [("lift", "2 mm"), ("sweep", "3 mm"), ("scale", "2")] {
            run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
        }
        run(&mut s, "component.activate", json!({"component": plate}));
        let base = s.doc.occurrences.iter().find(|o| o.parent == plate).unwrap().id;
        let slider = run(&mut s, "component.create", json!({"name": "Slide", "parent": plate, "grounded": false}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "SlideBody"}));
        let rail = run(&mut s, "joint.as_built", json!({"type": "slider", "a": base, "b": slider, "name": "Rail"}))["joint"].as_u64().unwrap();
        run(
            &mut s,
            "motion.study",
            json!({"name": "Travel", "steps": 10,
                "keys": [{"joint": rail, "points": [[0, 0], [10, 4]], "curves": ["lift * t"]}],
                "params": [{"step": 0, "name": "sweep", "value": "scale * 2"}]}),
        );
        run(&mut s, "component.activate", json!({"component": 0}));
        let path = dir.join("plate.solidcraft");
        run(&mut s, "component.extract", json!({"component": plate, "path": path}));

        let mut new = Session::default();
        run(&mut new, "doc.open", json!({"path": path}));
        let held: Vec<&str> = new.doc.params.iter().filter(|p| !p.model).map(|p| p.name.as_str()).collect();
        assert_eq!(held, ["plate_h", "lift", "sweep", "scale"], "what nothing names still stays behind");
        run(&mut new, "motion.play", json!({"study": "Travel", "step": 5}));
        assert_eq!(new.doc.assembly.joints.iter().find(|j| j.name == "Rail").unwrap().values, vec![1.0]);
    }

    #[test]
    fn extract_keeps_only_the_parts_identification_colors() {
        let dir = folder("identification-colors");
        let file = dir.join("plate.sc");
        let mut s = Session::default();
        let plate = run(&mut s, "component.create", json!({"name":"Holder"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Plate"}));
        let pocket = run(&mut s, "solid.hole", json!({"position":[15,15,10],"diameter":16,"depth":3}))["feature"].as_u64().unwrap();
        let pin = run(&mut s, "component.create", json!({"name":"Pin","parent":plate}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":3,"width":3,"height":6,"corner":[50,0,0],"body_name":"PinBody"}));
        let other = run(&mut s, "component.create", json!({"name":"Other","parent":0}))["component"].as_u64().unwrap();
        let outside = run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[70,0,0],"body_name":"Secret"}));
        run(&mut s, "component.activate", json!({"component":0}));
        for mark in [
            json!({"feature":pocket,"color":"#ff0000"}),
            json!({"body":"Plate","color":"#808080"}),
            json!({"component":pin,"color":"#ffaa00","uniform":true}),
            json!({"body":"Secret","color":"#00ff00"}),
            json!({"feature":outside["feature"],"color":"#00ff00"}),
            json!({"component":other,"color":"#00ff00"}),
            json!({"component":0,"color":"#0000ff"}),
        ] {
            run(&mut s, "appearance.identification_color", mark);
        }
        run(&mut s, "component.extract", json!({"component":plate,"path":file}));
        assert_eq!(s.doc.identification_component(0).unwrap().color, [0, 0, 255]);
        assert_eq!(s.doc.identification_body("Secret").unwrap().color, [0, 255, 0]);
        assert_eq!(s.doc.identification.assemblies, BTreeMap::from([(other, false)]));

        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path":file}));
        let marks = &part.doc.identification;
        assert!(marks.root.is_none());
        assert_eq!(marks.assemblies, BTreeMap::from([(pin, true)]));
        assert_eq!(marks.features, BTreeMap::from([(pocket, [255, 0, 0])]));
        assert_eq!(marks.bodies.len(), 1);
        assert_eq!(marks.bodies["Plate"].color, [128; 3]);
        run(&mut part, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[70,0,0],"operation":"new","body_name":"Secret"}));
        assert!(part.model.state().body("Secret").is_some());
        assert!(part.doc.identification_body("Secret").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The extracted component's own placement keeps its display opacity; those of the placements
    /// that went into the new design go with them.
    #[test]
    fn extract_keeps_the_placements_display_opacity_and_drops_its_contents() {
        let dir = folder("display-opacity");
        let (mut s, plate, _) = assembly();
        let outer = s.doc.occurrence_of(plate).unwrap().id;
        let inner = s.doc.occurrences.iter().find(|o| o.parent == plate).unwrap().id;
        run(&mut s, "file.save", json!({"path": dir.join("asm.solidcraft")}));
        run(&mut s, "browser.opacity", json!({"percent": 40, "paths": [[outer], [outer, inner]]}));
        run(&mut s, "component.extract", json!({"component": "Plate", "path": dir.join("plate.solidcraft")}));
        let opacity = &s.visibility.opacity;
        assert_eq!((opacity.placement(&[outer]), opacity.placement(&[outer, inner]), opacity.len()), (40, 100, 1), "{opacity:?}");
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": dir.join("plate.solidcraft")}));
        let opacity = &part.visibility.opacity;
        assert_eq!((opacity.placement(&[inner]), opacity.len()), (40, 1), "in the new design: {opacity:?}");
    }

    /// A placement disabled inside the extracted component stays disabled in the new design.
    #[test]
    fn extract_keeps_disabled_placements_disabled() {
        let dir = folder("disabled");
        let (mut s, plate, _) = assembly();
        let outer = s.doc.occurrence_of(plate).unwrap().id;
        let inner = s.doc.occurrences.iter().find(|o| o.parent == plate).unwrap().id;
        run(&mut s, "file.save", json!({"path": dir.join("asm.solidcraft")}));
        run(&mut s, "occurrence.enable", json!({"paths": [[outer, inner]], "enabled": false}));
        run(&mut s, "component.extract", json!({"component": "Plate", "path": dir.join("plate.solidcraft")}));
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": dir.join("plate.solidcraft")}));
        assert_eq!(part.visibility.disabled_occurrences, vec![vec![inner]], "in the new design");
    }

    /// A configuration column that suppresses a placement inside the extracted component goes
    /// with that placement (#33176): a column left for it would refuse every row afterwards.
    #[test]
    fn extract_drops_the_suppression_column_of_a_placement_that_leaves() {
        use solidcraft_doc::config::Column;
        let dir = folder("occurrence-column");
        let (mut s, plate, _) = assembly();
        let outer = s.doc.occurrence_of(plate).unwrap().id;
        let inner = s.doc.occurrences.iter().find(|o| o.parent == plate).unwrap().id;
        run(&mut s, "file.save", json!({"path": dir.join("asm.solidcraft")}));
        run(&mut s, "config.configure", json!({"occurrences": [inner, outer]}));
        run(&mut s, "config.row", json!({"name": "Bare", "values": {format!("suppress_occurrence:{inner}"): true}}));
        run(&mut s, "component.extract", json!({"component": "Plate", "path": dir.join("plate.solidcraft")}));
        assert_eq!(s.doc.configs.columns, [Column::SuppressOccurrence(outer)]);
        assert!(s.doc.configs.rows.iter().all(|row| row.cells == ["false"]), "{:?}", s.doc.configs.rows);
        run(&mut s, "config.activate", json!({"row": "Bare"}));
        assert_eq!(s.doc.active_occurrences().filter(|o| o.id == outer).count(), 1);
    }

    #[test]
    fn extract_keeps_inserted_step_placements_and_joint() {
        use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_products};

        let dir = folder("inserted-step");
        let at = |x, y, z| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, z, 1.0]];
        let turned = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [60.0, 10.0, 5.0, 1.0]];
        let plate = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 5.0)).unwrap();
        let beam = box_solid(Vec3::ZERO, Vec3::new(20.0, 4.0, 4.0)).unwrap();
        let pin = box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 10.0)).unwrap();
        let part = |name: &str, body| ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: name.into(),
            bodies: vec![ExportBody { name: name.into(), body, color: None }],
            children: Vec::new(),
        };
        let products = [
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Rig".into(),
                bodies: Vec::new(),
                children: vec![
                    (1, at(0.0, 0.0, 0.0), "Base-1".into()),
                    (2, at(10.0, 10.0, 5.0), "Arm-1".into()),
                    (2, turned, "Arm-2".into()),
                    (4, at(90.0, 50.0, 5.0), "Pin-3".into()),
                ],
            },
            part("Base", &plate),
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Arm".into(),
                bodies: Vec::new(),
                children: vec![(3, at(0.0, 0.0, 0.0), "Beam-1".into()), (4, at(18.0, 1.0, 4.0), "Pin-1".into())],
            },
            part("Beam", &beam),
            part("Pin", &pin),
        ];
        let step = dir.join("rig.step");
        std::fs::write(&step, step_export_products(&products, 0, &StepHeader::default()).unwrap()).unwrap();

        let mut s = Session::default();
        let rig = run(&mut s, "file.insert_step", json!({"path": step, "link": false}))["component"].as_u64().unwrap();
        assert!(s.doc.rigid_group_of(rig).is_some());
        run(&mut s, "component.activate", json!({"component": 0}));
        for x in [200, 400] {
            run(&mut s, "occurrence.copy", json!({"component": rig, "translate": [x, 0, 0]}));
        }
        let stand = run(&mut s, "component.create", json!({"name": "Stand", "grounded": true}));
        let stand_occ = stand["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-10, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let rig_occ = s.doc.occurrence_of(rig).unwrap().id;
        run(
            &mut s,
            "joint.create",
            json!({"name": "Hold", "type": "rigid", "a": {"occurrence": stand_occ, "point": [0, 0, 0]}, "b": {"occurrence": rig_occ, "point": [0, 0, 0]}, "quiet": true}),
        );
        let placements = |s: &Session| s.doc.occurrences.iter().filter(|o| o.component == rig).cloned().collect::<Vec<_>>();
        let before_placements = placements(&s);
        assert_eq!(before_placements.len(), 3);
        let before_joints = s.doc.assembly.joints.clone();
        assert_eq!(before_joints.len(), 1);
        let before_shapes = shapes(&s);
        assert_eq!(before_shapes.len(), 3 * 6 + 1);

        let file = dir.join("extracted.sc");
        let out = run(&mut s, "component.extract", json!({"component": rig, "path": file}));
        assert_eq!(out["warnings"], json!([]), "{out}");
        assert!(s.doc.components.iter().any(|c| c.id == rig));
        assert!(s.doc.links.contains_key(&rig));
        assert_eq!(placements(&s), before_placements);
        assert_eq!(s.doc.assembly.joints, before_joints);
        assert_eq!(shapes(&s), before_shapes);
        assert!(s.doc.rigid_group_of(rig).is_none());

        let mut extracted = Session::default();
        run(&mut extracted, "doc.open", json!({"path": file}));
        assert!(extracted.model.results.iter().all(|r| r.error.is_none()));
        // Box volumes in mm³ and centres in hundredths of a millimetre, after the STEP placements.
        assert_eq!(
            shapes(&extracted),
            [
                [40, 2900, 1200, 1400],
                [40, 5800, 2900, 1400],
                [40, 9100, 5100, 1000],
                [320, 2000, 1200, 700],
                [320, 5800, 2000, 700],
                [30_000, 5000, 3000, 250],
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_refuses_a_joint_to_an_inner_part_of_a_repeated_step_assembly() {
        use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_products};

        let dir = tempfile::tempdir().unwrap();
        let step = dir.path().join("rig.step");
        let beam = box_solid(Vec3::ZERO, Vec3::new(20.0, 4.0, 4.0)).unwrap();
        let products = [
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Rig".into(),
                bodies: Vec::new(),
                children: vec![(1, solidcraft_doc::IDENTITY, "Beam-1".into())],
            },
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Beam".into(),
                bodies: vec![ExportBody { name: "Beam".into(), body: &beam, color: None }],
                children: Vec::new(),
            },
        ];
        std::fs::write(&step, step_export_products(&products, 0, &StepHeader::default()).unwrap()).unwrap();

        let mut s = Session::default();
        let rig = run(&mut s, "file.insert_step", json!({"path": step, "link": false}))["component"].as_u64().unwrap();
        let beam = s.doc.occurrence_of(s.doc.find_component("Beam").unwrap()).unwrap().id;
        run(&mut s, "component.activate", json!({"component": 0}));
        let second = run(&mut s, "occurrence.copy", json!({"component": rig, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
        run(
            &mut s,
            "joint.create",
            json!({"name": "Hold Beam", "type": "rigid", "a": {"occurrence": 0, "point": [0, 0, 0]},
                "b": {"path": [second, beam], "face": [110, 2, 4]}, "quiet": true}),
        );
        let joint = &s.doc.assembly.joints[0];
        assert_eq!(joint.b.occurrence, second);
        assert_eq!(joint.b.inside, [beam]);
        let inspected = run(&mut s, "joint.inspect", json!({"joint": "Hold Beam"}));
        assert_eq!(inspected["joints"][0]["b"]["resolves"], true, "{inspected}");
        assert_eq!(inspected["joints"][0]["errors"], json!([]), "{inspected}");

        let before = serde_json::to_value(&*s.doc).unwrap();
        let file = dir.path().join("extracted.sc");
        let result = s.execute("component.extract", &json!({"component": rig, "path": file}));
        assert!(
            matches!(&result, Err(EngineError::BadParams { msg, .. }) if msg.contains("joint Hold Beam connects a part of rig to the rest of the design")),
            "{result:?}"
        );
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
        assert!(!file.exists());
    }

    #[test]
    fn extract_step_subassembly_keeps_its_imported_parent() {
        use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_products};

        let dir = folder("inserted-step-subassembly");
        let at = |x| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
        let beam = box_solid(Vec3::ZERO, Vec3::new(20.0, 4.0, 4.0)).unwrap();
        let products = [
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Rig".into(),
                bodies: Vec::new(),
                children: vec![(1, at(10.0), "Arm-1".into())],
            },
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Arm".into(),
                bodies: Vec::new(),
                children: vec![(2, at(0.0), "Beam-1".into()), (2, at(25.0), "Beam-2".into())],
            },
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Beam".into(),
                bodies: vec![ExportBody { name: "Beam".into(), body: &beam, color: None }],
                children: Vec::new(),
            },
        ];
        let step = dir.join("rig.step");
        std::fs::write(&step, step_export_products(&products, 0, &StepHeader::default()).unwrap()).unwrap();

        let mut s = Session::default();
        let rig = run(&mut s, "file.insert_step", json!({"path": step, "link": false}))["component"].as_u64().unwrap();
        let arm = s.doc.find_component("Arm").unwrap();
        let rig_placement = s.doc.occurrence_of(rig).unwrap().clone();
        let arm_placement = s.doc.occurrence_of(arm).unwrap().clone();
        assert_eq!(arm_placement.parent, rig);
        assert_eq!(s.doc.rigid_group_of(rig).unwrap().members.len(), 3);
        let expected = [[320, 2000, 200, 200], [320, 4500, 200, 200]];
        assert_eq!(shapes(&s), expected);
        let beam_placement = s.doc.occurrences.iter().find(|o| o.parent == arm).unwrap().id;
        run(&mut s, "joint.origin", json!({"name": "Beam datum", "occurrence": beam_placement, "point": [10, 0, 0]}));
        run(&mut s, "joint.origin", json!({"name": "Rig datum", "occurrence": rig_placement.id, "point": [0, 0, 0]}));

        let file = dir.join("arm.sc");
        let out = run(&mut s, "component.extract", json!({"component": arm, "path": file}));
        assert_eq!(out["warnings"], json!([]), "{out}");
        assert!(s.doc.links.contains_key(&arm));
        assert_eq!(s.doc.occurrence_of(rig), Some(&rig_placement));
        assert_eq!(s.doc.occurrence_of(arm), Some(&arm_placement));
        assert_eq!(s.doc.rigid_group_of(rig).unwrap().members, [arm_placement.id]);
        assert_eq!(shapes(&s), expected);
        assert_eq!(s.doc.assembly.origins.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Rig datum"]);

        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": file}));
        let origins: Vec<_> = part.doc.assembly.origins.iter().map(|o| (o.name.as_str(), o.origin.occurrence)).collect();
        assert_eq!(origins, [("Beam datum", beam_placement)]);
        assert_eq!(shapes(&part), [[320, 1000, 200, 200], [320, 3500, 200, 200]]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_keeps_routes_only_in_the_host_and_undo_restores_their_anchors() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("plate.sc");
        let (mut s, plate, other) = assembly();
        let outer = s.doc.occurrence_of(plate).unwrap().id;
        let inner = s.doc.occurrences.iter().find(|o| o.parent == plate).unwrap().id;
        let outside = s.doc.occurrence_of(other).unwrap().id;
        run(
            &mut s,
            "route.create",
            json!({"name": "Cable", "anchors": [
                {"occurrence": "root", "point": [-10, 0, 0]},
                {"occurrence": [outside], "point": [0, 0, 0]},
                {"occurrence": [outer], "point": [100, 0, 0]},
                {"occurrence": [outer, inner], "point": [105, 5, 0]}
            ]}),
        );
        let saved = s.doc.cable_routes.clone();
        let before = run(&mut s, "route.list", json!({}));
        let before_anchors = before["routes"][0]["anchors"].as_array().unwrap();
        assert!(before_anchors.iter().all(|anchor| anchor["state"] == "at"), "{before}");

        run(&mut s, "component.extract", json!({"component": plate, "path": file}));
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": file}));
        assert_eq!(run(&mut part, "route.list", json!({}))["routes"], json!([]), "the new root must not inherit host routes");

        assert_eq!(s.doc.cable_routes, saved, "extraction must not rewrite host anchors");
        let after = run(&mut s, "route.list", json!({}));
        let anchors = after["routes"][0]["anchors"].as_array().unwrap();
        assert_eq!(anchors[..2], before_anchors[..2], "anchors outside the extraction stay where they were");
        // Plate keeps its placement but acquires a link; Pin's old placement is gone.
        assert_eq!(anchors[2], json!({"state": "broken", "anchor": 2, "reason": "source"}));
        assert_eq!(anchors[3], json!({"state": "broken", "anchor": 3, "reason": "path"}));

        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.cable_routes, saved);
        assert_eq!(run(&mut s, "route.list", json!({})), before, "undo restores the original identities and route");
    }

    #[test]
    fn extracting_a_body_pattern_rebases_active_and_dormant_skip_identities_with_their_sources() {
        let mut s = Session::default();
        let holder = run(&mut s, "component.create", json!({"name":"Holder"}));
        let (holder, own) = (holder["component"].as_u64().unwrap(), holder["occurrence"].as_u64().unwrap());
        let pin = run(&mut s, "component.create", json!({"name":"Pin","parent":holder}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":4,"width":4,"height":4,"body_name":"Seed"}));
        run(&mut s, "component.activate", json!({"component":holder}));
        let pattern = run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"bodies":["Seed"],"dir1":[1,0,0],"count1":4,"spacing1":20,"skip_members":[[2,0,0],[4,0,0]]}),
        )["feature"]
            .as_u64()
            .unwrap();
        run(&mut s, "timeline.edit", json!({"feature":pattern,"set":{"pattern":{"count1":"3"}}}));
        let before = serde_json::to_value(&s.doc.feature(pattern).unwrap().kind).unwrap();
        assert_eq!(before["placements"], json!([[own, pin]]));
        assert_eq!(before["pattern"]["skip_members"].as_array().unwrap().len(), 2);
        for member in before["pattern"]["skip_members"].as_array().unwrap() {
            assert_eq!(member[2]["path"], json!([own, pin]));
        }
        let expected = vec![[64, 200, 200, 200], [64, 4200, 200, 200]];
        assert_eq!(shapes(&s), expected, "the original and instance 3 remain");
        let scope = scope(&s, holder, CMD).unwrap();
        let (part, _, _) = part_design(&s, &scope, "holder", CMD).unwrap();
        assert_eq!(shapes(&part), expected, "extraction must not restore the skipped instance");
        let after = serde_json::to_value(&part.doc.feature(pattern).unwrap().kind).unwrap();
        assert_eq!(after["placements"], json!([[pin]]));
        for member in after["pattern"]["skip_members"].as_array().unwrap() {
            assert_eq!(member[2]["path"], json!([pin]), "active and dormant selections follow the source path");
        }
        let result = part.model.result(pattern).unwrap();
        assert!(result.error.is_none(), "{result:?}");
        assert!(result.warning.as_deref().is_some_and(|warning| warning.contains("1 saved exclusion")), "only instance 4 is dormant: {result:?}");
        let mut reopened = Session::new(Document::from_json(&part.doc.to_json()).unwrap());
        assert_eq!(shapes(&reopened), expected);
        run(&mut reopened, "timeline.edit", json!({"feature":pattern,"set":{"pattern":{"count1":"4"}}}));
        assert_eq!(shapes(&reopened), expected, "instance 4 remains skipped when its saved placement returns");
        assert!(reopened.model.result(pattern).unwrap().warning.is_none());
    }

    #[test]
    fn extracted_parameters_keep_their_namespace_paths_when_reopened() {
        let dir = folder("parameter-paths");
        let (mut s, _, _) = assembly();
        let root = run(&mut s, "parameters.group.create", json!({"name":"servo","namespace":true}))["group"]["id"].clone();
        let child = run(&mut s, "parameters.group.create", json!({"name":"mounting","parent":root}))["group"]["id"].as_u64().unwrap();
        run(&mut s, "parameters.group.create", json!({"name":"other","namespace":true}));
        run(&mut s, "parameters.rename", json!({"name":"plate_h","new_name":"servo.mounting.height"}));
        run(&mut s, "parameters.rename", json!({"name":"unused","new_name":"other.unused"}));
        run(&mut s, "parameters.add", json!({"name":"servo.code","expression":"42"}));
        run(&mut s, "parameters.add", json!({"name":"servo.label","unit":"text","expression":"'P-' + number(servo.code, 0)","favorite":true}));
        run(&mut s, "file.save", json!({"path":dir.join("assembly.solidcraft")}));
        let file = dir.join("plate.solidcraft");
        run(&mut s, "component.extract", json!({"component":"Plate","path":file}));
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path":file}));
        let groups = &part.doc.user_parameter_groups;
        assert_eq!(groups.membership("servo.mounting.height"), Some(child));
        assert_eq!(groups.membership("servo.label"), root.as_u64());
        assert_eq!(groups.groups().len(), 2);
        assert!(part.doc.param("other.unused").is_none());
        assert!(part.doc.param("servo.code").is_some());
        assert!(part.doc.favorites.contains("servo.label"));
        let before = volumes(&part);
        run(&mut part, "parameters.change", json!({"name":"servo.mounting.height","expression":"14 mm"}));
        assert_ne!(volumes(&part), before);
        assert!(part.model.results.iter().all(|r| r.error.is_none()));
    }

    #[test]
    fn extract_moves_the_history_to_its_own_design_and_links_it() {
        let dir = folder("basic");
        let (mut s, plate, other) = assembly();
        run(&mut s, "timeline.group", json!({"name":"Internal joints", "joints":["PinHold"]}));
        run(&mut s, "file.save", json!({"path": dir.join("asm.solidcraft")}));
        let (vol, cen) = (volumes(&s), centroids(&s));
        let other_features: Vec<u64> = s.doc.features.iter().filter(|f| f.component == other).map(|f| f.id).collect();
        let file = dir.join("parts").join("plate.solidcraft");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let out = run(&mut s, "component.extract", json!({"component": "Plate", "path": file}));
        assert_eq!(out["path"], "parts/plate.solidcraft", "{out}");
        assert_eq!(out["copies"], json!([]), "{out}");

        // This design: Plate holds one linked Import feature, its subcomponent and joint are gone
        let plate_features: Vec<&solidcraft_doc::Feature> = s.doc.features.iter().filter(|f| f.component == plate).collect();
        assert_eq!(plate_features.len(), 1);
        assert!(matches!(plate_features[0].kind, FeatureKind::Import { .. }));
        assert_eq!(s.doc.links.get(&plate).map(|l| l.feature), Some(plate_features[0].id));
        assert!(s.doc.components.iter().all(|c| c.name != "Pin"));
        assert!(s.doc.assembly.joints.is_empty());
        assert_eq!(s.doc.features.iter().filter(|f| f.component == other).map(|f| f.id).collect::<Vec<_>>(), other_features);
        assert_eq!(volumes(&s), vol);
        assert_eq!(centroids(&s), cen);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let links = run(&mut s, "component.links", json!({}));
        assert_eq!(links["links"][0]["found"], true, "{links}");

        // The new design: Plate's history at its root, with Pin, the joint and the parameter it uses
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": file}));
        assert_ne!(part.design_token().document_id, s.design_token().document_id, "the extracted part is a distinct design");
        assert_ne!(part.design_token().revision, s.design_token().revision);
        assert_eq!(part.doc.name, "plate");
        assert_eq!(part.doc.components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Pin"]);
        assert_eq!(part.doc.occurrences.len(), 1);
        assert_eq!(part.doc.assembly.joints.iter().map(|j| j.name.as_str()).collect::<Vec<_>>(), ["PinHold"]);
        assert_eq!(part.doc.timeline_groups[0].joints, [part.doc.assembly.joints[0].id], "joint folders follow the extracted ids");
        assert!(part.doc.param("plate_h").is_some() && part.doc.param("unused").is_none());
        assert!(part.model.results.iter().all(|r| r.error.is_none()));
        let part_vol = volumes(&part);
        assert_eq!(part_vol.get("PlateBody"), vol.get("PlateBody"));
        assert_eq!(part_vol.get("PinBody"), vol.get("PinBody"));
        assert!(!part_vol.contains_key("OtherBody"));
        // At the new design's own origin, not where Plate was placed
        let plate_x = |c: &BTreeMap<String, [i64; 3]>| c["PlateBody"][0];
        assert_eq!(plate_x(&cen) - plate_x(&centroids(&part)), 100_000);

        // Driving the new design and updating the link brings the change in
        run(&mut part, "parameters.change", json!({"name": "plate_h", "expression": "24 mm"}));
        run(&mut part, "file.save", json!({}));
        assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"], json!(["Plate"]));
        assert_eq!(volumes(&s)["PlateBody"], 2 * vol["PlateBody"]);

        // Undo restores the history; the file stays
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.links.is_empty());
        assert!(s.doc.components.iter().any(|c| c.name == "Pin"));
        assert_eq!(volumes(&s), vol);
        assert!(file.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #30404: Asm holds a Leaf and two placements of Mid, Mid two of Deep and Deep two of Leaf:
    /// nine 10 mm cubes. With `structure` the design it leaves keeps those components inside the
    /// linked one, every cube where it was, in one undo step; without, it is one component.
    #[test]
    fn extract_with_structure_keeps_the_subcomponents_in_this_design() {
        let dir = std::env::temp_dir().join(format!("solidcraft-extract-structure-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        let create = |s: &mut Session, name: &str, parent: u64| {
            let made = run(s, "component.create", json!({"name": name, "parent": parent, "grounded": false}));
            (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap())
        };
        let (asm, asm_occurrence) = create(&mut s, "Asm", 0);
        let (mid, mid_occurrence) = create(&mut s, "Mid", asm);
        let (deep, deep_occurrence) = create(&mut s, "Deep", mid);
        let (_, leaf_occurrence) = create(&mut s, "Leaf", deep);
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        for (occurrence, by) in [(leaf_occurrence, [20, 0, 0]), (deep_occurrence, [0, 20, 0]), (mid_occurrence, [0, 0, 20])] {
            run(&mut s, "occurrence.copy", json!({"occurrence": occurrence, "translate": by}));
        }
        run(&mut s, "occurrence.copy", json!({"occurrence": leaf_occurrence, "parent": asm, "translate": [100, 0, 0]}));
        run(&mut s, "occurrence.move", json!({"occurrence": asm_occurrence, "translate": [0, 0, 300]}));
        let before = shapes(&s);
        assert_eq!(before.len(), 9);
        let tree = |s: &Session| {
            let name = |id: u64| s.doc.components.iter().find(|c| c.id == id).map_or("", |c| c.name.as_str()).to_string();
            let mut rows: Vec<(String, String)> = s.doc.occurrences.iter().map(|o| (name(o.parent), name(o.component))).collect();
            rows.sort();
            rows
        };
        let was = tree(&s);
        assert_eq!(was.len(), 8, "{was:?}");

        let undo = s.undo.len();
        let out = run(&mut s, "component.extract", json!({"component": asm, "path": dir.join("asm.sc"), "structure": true}));
        assert_eq!((out["warnings"].clone(), out["copies"].clone()), (json!([]), json!([])), "{out}");
        assert_eq!(tree(&s), was);
        assert_eq!(shapes(&s), before);
        assert_eq!(s.doc.links[&asm].tree.as_ref().map(|tree| tree.components.len()), Some(3));
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(out["bodies"], json!(names));
        assert_eq!(names, ["Cube"], "one body, placed nine times");
        assert_eq!(s.undo.len(), undo + 1);
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.links.is_empty());
        assert_eq!((tree(&s), shapes(&s)), (was, before.clone()));

        // As before without it: every body in the one linked component.
        run(&mut s, "component.extract", json!({"component": asm, "path": dir.join("flat.sc")}));
        assert_eq!(tree(&s), [(String::new(), "Asm".to_string())]);
        assert_eq!(shapes(&s), before);
        assert!(s.doc.links[&asm].tree.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #30404: with `structure`, a component hidden, turned off or see-through inside the extracted one stays so,
    /// at the placement it was set at only, and one Undo gives the old state back.
    #[test]
    fn extract_with_structure_keeps_hidden_disabled_and_see_through_components() {
        let dir = folder("structure-looks");
        let mut s = Session::default();
        let asm = run(&mut s, "component.create", json!({"name": "Asm", "grounded": false}));
        let (asm, first) = (asm["component"].as_u64().unwrap(), asm["occurrence"].as_u64().unwrap());
        let mut inner = std::collections::BTreeMap::new();
        for (i, name) in ["Arm", "Base", "Cap", "Pin"].into_iter().enumerate() {
            let made = run(&mut s, "component.create", json!({"name": name, "parent": asm, "grounded": false}));
            inner.insert(name, made["occurrence"].as_u64().unwrap());
            run(&mut s, "solid.box", json!({"corner": [20 * i, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": format!("{name}Body")}));
        }
        run(&mut s, "component.activate", json!({"component": 0}));
        let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [0, 50, 0]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "browser.visibility", json!({"paths": [[first, inner["Arm"]]], "visible": false}));
        run(&mut s, "occurrence.enable", json!({"paths": [[second, inner["Cap"]]], "enabled": false}));
        run(&mut s, "browser.opacity", json!({"paths": [[first, inner["Pin"]]], "percent": 40}));
        // Every path by the names of what it goes through, so the new occurrences read as the old ones did.
        let looks = |s: &Session| {
            let named = |path: &[u64]| -> Vec<String> {
                let component = |o: &u64| s.doc.occurrences.iter().find(|x| x.id == *o).unwrap().component;
                let name = |o: &u64| s.doc.components.iter().find(|c| c.id == component(o)).unwrap().name.clone();
                path.iter().map(|o| if [first, second].contains(o) { o.to_string() } else { name(o) }).collect()
            };
            let v = &s.visibility;
            (
                v.hidden_occurrences.iter().map(|p| named(p)).collect::<Vec<_>>(),
                v.disabled_occurrences.iter().map(|p| named(p)).collect::<Vec<_>>(),
                v.opacity.placements().map(|e| (named(&e.path), e.percent)).collect::<Vec<_>>(),
            )
        };
        let at = |o: u64, name: &str| vec![o.to_string(), name.to_string()];
        let was = looks(&s);
        assert_eq!(was, (vec![at(first, "Arm")], vec![at(second, "Cap")], vec![(at(first, "Pin"), 40)]));
        run(&mut s, "component.extract", json!({"component": asm, "path": dir.join("asm.sc"), "structure": true}));
        assert!(s.doc.links[&asm].tree.is_some());
        assert_eq!(looks(&s), was);
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.links.is_empty());
        assert_eq!(looks(&s), was);
    }

    /// #30404: with `structure`, a joint from outside to a face of the extracted component still
    /// holds it, and a change of its design's part reaches the kept component.
    #[test]
    fn extract_with_structure_keeps_outside_joints_and_follows_its_design() {
        let dir = std::env::temp_dir().join(format!("solidcraft-extract-structure-joint-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut s, plate, other) = assembly();
        let at = |s: &Session, c: u64| s.doc.occurrences.iter().find(|o| o.component == c).unwrap().id;
        let (a, b) = (at(&s, plate), at(&s, other));
        run(
            &mut s,
            "joint.create",
            json!({"name": "Hold", "type": "rigid", "a": {"occurrence": a, "point": [140, 15, 6], "z": [1, 0, 0]}, "b": {"occurrence": b, "point": [0, 5, 5], "z": [-1, 0, 0]}}),
        );
        let before = shapes(&s);
        let file = dir.join("plate.sc");
        run(&mut s, "component.extract", json!({"component": plate, "path": file, "structure": true}));
        assert_eq!(shapes(&s), before);
        assert!(s.doc.assembly.joints.iter().any(|j| j.name == "Hold"));
        assert!(s.doc.assembly.joints.iter().all(|j| j.name != "PinHold"), "that one is in the new design");
        let pin = s.doc.components.iter().find(|c| c.name == "Pin").unwrap().id;
        assert!(s.doc.component_within(pin, plate));

        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": file}));
        run(&mut part, "parameters.change", json!({"name": "plate_h", "expression": "24 mm"}));
        run(&mut part, "file.save", json!({}));
        assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"], json!(["Plate"]));
        assert_eq!(volumes(&s)["PlateBody"], 2 * volumes(&assembly().0)["PlateBody"]);
        assert!(s.doc.components.iter().any(|c| c.id == pin), "the same component, not a new one");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_refuses_what_it_cannot_move_and_changes_nothing() {
        let dir = folder("refuse");
        let (mut s, plate, other) = assembly();
        let file = dir.join("plate.solidcraft");
        let refuse = |s: &mut Session, p: Value, why: &str| {
            let before = serde_json::to_value(&*s.doc).unwrap();
            let err = s.execute("component.extract", &p).unwrap_err().to_string();
            assert!(err.contains(why), "{p}: {err}");
            assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
            assert!(!file.exists());
        };
        refuse(&mut s, json!({"component": 0, "path": file}), "not the design");
        refuse(&mut s, json!({"component": "Plate"}), "`path` is required");
        refuse(&mut s, json!({"component": "Plate", "path": dir.join("plate.step")}), "a design file");

        // A joint from Plate's subcomponent to the rest of the design
        let pin_occ = s.doc.occurrences.iter().find(|o| o.name.starts_with("Pin")).map(|o| o.id).unwrap();
        let other_occ = s.doc.occurrence_of(other).map(|o| o.id).unwrap();
        run(
            &mut s,
            "joint.create",
            json!({"name": "PinToOther", "type": "rigid", "a": {"occurrence": pin_occ, "point": [0, 0, 0]}, "b": {"occurrence": other_occ, "point": [0, 0, 0]}, "quiet": true}),
        );
        refuse(&mut s, json!({"component": "Plate", "path": file}), "PinToOther");
        run(&mut s, "edit.undo", json!({}));

        // A feature outside that uses one of Plate's sketches
        run(&mut s, "component.activate", json!({"component": plate}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        let sketch = s.doc.features.last().map(|f| f.id).unwrap();
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "solid.extrude", json!({"sketch": sketch, "distance": 3, "operation": "new"}));
        refuse(&mut s, json!({"component": "Plate", "path": file}), "uses a sketch of Plate");

        // A component placed twice, with one placement moved into an empty component
        let mut t = Session::default();
        run(&mut t, "component.create", json!({"name": "Block"}));
        run(&mut t, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BlockBody"}));
        run(&mut t, "component.activate", json!({"component": 0}));
        let copy = run(&mut t, "occurrence.copy", json!({"component": "Block", "translate": [30, 0, 0]}));
        let copy = copy["occurrence"].as_u64().unwrap();
        let holder = run(&mut t, "component.create", json!({"name": "Holder"}))["component"].as_u64().unwrap();
        run(&mut t, "component.activate", json!({"component": 0}));
        run(&mut t, "occurrence.reparent", json!({"occurrence": copy, "parent": holder}));
        let before = serde_json::to_value(&*t.doc).unwrap();
        let err = t.execute("component.extract", &json!({"component": "Holder", "path": file})).unwrap_err().to_string();
        assert!(err.contains("Block is placed inside Holder and elsewhere"), "{err}");
        assert_eq!(serde_json::to_value(&*t.doc).unwrap(), before);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Joints on the edge where a tube's side meets its end, mitred at 45° (a clip on a weldment: it
    /// turned 45° and moved 304 mm when the weldment was linked). The edge's point lies on both
    /// faces and the end is within 60° of the side, so the side's name could go to the end,
    /// whichever of the two comes first: one joint is picked on each face, and each keeps its face;
    /// nothing moves.
    #[test]
    fn extract_keeps_a_joints_face_where_its_edge_meets_a_mitred_end() {
        let dir = folder("mitred-end");
        let mut s = Session::default();
        let frame_occ = run(&mut s, "component.create", json!({"name": "Frame"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Rail"}));
        // The top of the end at x 100 cut back at 45°: the edge at x 90, z 20 joins the top and the cut.
        run(&mut s, "solid.chamfer", json!({"edges": [[100, 10, 20]], "distance": 10}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let mut clips = Vec::new();
        for (name, y) in [("ClipTop", 300), ("ClipCut", 400)] {
            let occ = run(&mut s, "component.create", json!({"name": name, "grounded": false}))["occurrence"].as_u64().unwrap();
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 2, "corner": [0, y, 0], "body_name": format!("{name}Body")}));
            run(&mut s, "component.activate", json!({"component": 0}));
            clips.push((occ, y));
        }
        // A point on the top, and one on the cut.
        let (top_at, cut_at) = ([50.0, 10.0, 20.0], [95.0, 10.0, 15.0]);
        for ((occ, y), (joint, on)) in clips.iter().zip([("On top", top_at), ("On cut", cut_at)]) {
            run(
                &mut s,
                "joint.create",
                json!({"name": joint, "type": "rigid", "a": {"occurrence": frame_occ, "edge": [90, 10, 20], "on": on},
                       "b": {"occurrence": occ, "face": [5, y + 5, 0]}}),
            );
        }
        let placed: Vec<_> = clips.iter().map(|(occ, _)| (*occ, s.doc.occurrences.iter().find(|o| o.id == *occ).map(|o| o.transform))).collect();
        let out = run(&mut s, "component.extract", json!({"component": "Frame", "path": dir.join("frame.solidcraft")}));
        assert_eq!(out["warnings"], json!([]), "{out}");
        let st = s.model.state();
        let rail = st.bodies.iter().find(|b| b.name == "Rail").expect("the linked rail");
        let names = solidcraft_doc::naming::face_names(rail);
        let name_at = |p: [f64; 3]| {
            let i = solidcraft_doc::appearance::face_index_at(rail, Vec3::new(p[0], p[1], p[2])).expect("a face of the rail there");
            names[i].clone()
        };
        for (j, (joint, on)) in [("On top", top_at), ("On cut", cut_at)].into_iter().enumerate() {
            let inspected = run(&mut s, "joint.inspect", json!({"joint": joint}));
            assert_eq!(inspected["joints"][0]["errors"], json!([]), "{inspected}");
            let solidcraft_doc::joints::Snap::Edge { face: Some(face), .. } = &s.doc.assembly.joints[j].a.snap else {
                panic!("not an edge snap with its face: {:?}", s.doc.assembly.joints[j].a.snap);
            };
            assert_eq!(*face, name_at(on), "joint {joint} keeps the face it was picked on");
        }
        for (id, transform) in placed {
            let now = s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.transform);
            assert!(transform.is_some() && now == transform, "clip {id} stays where it was");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn joints_on_the_extracted_component_keep_their_faces() {
        let dir = folder("joints");
        let (mut s, plate, other) = assembly();
        let plate_occ = s.doc.occurrence_of(plate).map(|o| o.id).unwrap();
        let other_occ = s.doc.occurrence_of(other).map(|o| o.id).unwrap();
        let top = {
            let w = s.world_state().unwrap();
            let m = solidcraft_kernel::measure(&w.body("PlateBody").unwrap().body).unwrap();
            [(m.bbox.min.x + m.bbox.max.x) / 2.0, (m.bbox.min.y + m.bbox.max.y) / 2.0, m.bbox.max.z]
        };
        let bottom = {
            let w = s.world_state().unwrap();
            let m = solidcraft_kernel::measure(&w.body("OtherBody").unwrap().body).unwrap();
            [(m.bbox.min.x + m.bbox.max.x) / 2.0, (m.bbox.min.y + m.bbox.max.y) / 2.0, m.bbox.min.z]
        };
        run(
            &mut s,
            "joint.create",
            json!({"name": "Stack", "type": "rigid", "a": {"occurrence": plate_occ, "face": top}, "b": {"occurrence": other_occ, "face": bottom}}),
        );
        let cen = centroids(&s);
        let out = run(&mut s, "component.extract", json!({"component": "Plate", "path": dir.join("plate.solidcraft")}));
        assert_eq!(out["warnings"], json!([]), "{out}");
        assert_eq!(out["notices"], json!([]), "{out}");
        let joint = run(&mut s, "joint.inspect", json!({"joint": "Stack"}));
        assert_eq!(joint["joints"][0]["a"]["resolves"], true, "{joint}");
        assert_eq!(joint["joints"][0]["errors"], json!([]), "{joint}");
        run(&mut s, "joint.solve", json!({}));
        assert_eq!(centroids(&s), cen);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A joint on the end of a tube that butts against another (a clip on a weldment: 53 such joints
    /// broke when the weldment was linked). The edge the joint is on lies on the other tube's face,
    /// and that tube comes first among the linked bodies: the joint keeps its own tube's edge and
    /// face, and still resolves.
    #[test]
    fn extract_keeps_a_joint_on_the_body_it_was_picked_on_where_two_bodies_meet() {
        let dir = folder("touching-bodies");
        let mut s = Session::default();
        let frame_occ = run(&mut s, "component.create", json!({"name": "Frame"}))["occurrence"].as_u64().unwrap();
        // The rail first; then a post whose end butts against the rail's back face, below its top.
        run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Rail"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 60, "height": 16, "corner": [40, 20, 2], "body_name": "Post"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let clip_occ = run(&mut s, "component.create", json!({"name": "Clip", "grounded": false}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 2, "corner": [0, 300, 0], "body_name": "ClipBody"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        // On the post's top face, at its end against the rail: the edge at y 20, z 18.
        let at = Vec3::new(50.0, 20.0, 18.0);
        run(
            &mut s,
            "joint.create",
            json!({"name": "On post", "type": "rigid", "a": {"occurrence": frame_occ, "edge": [50, 20, 18], "on": [50, 40, 18]},
                   "b": {"occurrence": clip_occ, "face": [5, 305, 0]}}),
        );
        let out = run(&mut s, "component.extract", json!({"component": "Frame", "path": dir.join("frame.solidcraft")}));
        assert_eq!(out["warnings"], json!([]), "{out}");
        let joint = run(&mut s, "joint.inspect", json!({"joint": "On post"}));
        assert_eq!(joint["joints"][0]["errors"], json!([]), "{joint}");
        let solidcraft_doc::joints::Snap::Edge { edge: Some(edge), face: Some(face), .. } = &s.doc.assembly.joints[0].a.snap else {
            panic!("not an edge snap with its edge and face: {:?}", s.doc.assembly.joints[0].a.snap);
        };
        let st = s.model.state();
        let post = st.bodies.iter().find(|b| b.name == "Post").expect("the linked post");
        assert!(solidcraft_doc::naming::face_on_body(post, face, at).is_some(), "the face `{face}` is the post's");
        assert!(solidcraft_doc::naming::find_edge(post, edge, at).is_ok(), "the edge `{edge}` is the post's");
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Past 400 features the faces of a part with a coil in it are named by number. A joint picked on
    /// such a part holds when Extract to File takes another component's history out, though that
    /// brings the part back under the limit, where its faces have names (#26838).
    #[test]
    fn extract_keeps_a_joint_on_a_part_past_the_naming_limit() {
        let dir = folder("past-the-limit");
        let mut s = Session::default();
        let early = run(&mut s, "component.create", json!({"name": "Early"}))["component"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component": 0}));
        // Added together, so that the design is computed once: ten features in Early, the rest at the root.
        for i in 0..400 {
            let kind = json!({"type": "box", "corner": [15 * (i % 20), 100 + 15 * (i / 20), 0], "length": "10", "width": "10", "height": "10", "operation": "new_body"});
            let id = s.doc_mut().add_feature(serde_json::from_value(kind).unwrap(), Some(&format!("Spacer {i}"))).unwrap();
            s.doc_mut().feature_mut(id).unwrap().component = if i < 10 { early } else { 0 };
        }
        let cleat = run(&mut s, "component.create", json!({"name": "Cleat"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.coil", json!({"diameter": 10, "pitch": 3, "height": 10, "section_size": 1, "body_name": "CleatBody"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 4, "corner": [-10, -10, -3.8], "operation": "join"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let lid = run(&mut s, "component.create", json!({"name": "Lid", "grounded": false}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 2, "corner": [50, 0, 0], "body_name": "LidBody"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(
            &mut s,
            "joint.create",
            json!({"name": "Hold", "type": "rigid", "a": {"occurrence": cleat, "edge": [10, 0, -3.8], "corner": [10, 10, -3.8]}, "b": {"occurrence": lid, "face": [55, 5, 2]}}),
        );
        let saved = json!(s.doc.assembly.joints[0].a.snap);
        for key in ["edge", "corner"] {
            assert!(saved[key].as_str().is_some_and(|name| name.starts_with("CleatBody:face:")), "past the limit: {saved}");
        }
        let lid_at = |s: &Session| {
            let b = solidcraft_kernel::measure(&s.world_state().unwrap().body("LidBody").unwrap().body).unwrap().bbox;
            [b.min, b.max]
        };
        let held = lid_at(&s);

        let out = run(&mut s, "component.extract", json!({"component": "Early", "path": dir.join("early.solidcraft")}));
        assert_eq!(out["warnings"], json!([]), "{out}");
        let solved = run(&mut s, "joint.solve", json!({}));
        assert_eq!(solved["errors"], json!([]), "{solved}");
        for (now, then) in lid_at(&s).into_iter().zip(held) {
            assert!(now.dist(then) < 1e-6, "the lid stays where the joint held it: {now:?}, not {then:?}");
        }

        // The corner's other edge has a name now. By its old number alone nobody could tell which end
        // of the first edge was meant (the picked point is its middle), so that asks for a new pick.
        let snap = json!(s.doc.assembly.joints[0].a.snap);
        assert!(snap["corner"].as_str().is_some_and(|name| !name.starts_with("CleatBody:face:")), "{snap}");
        if let solidcraft_doc::joints::Snap::Edge { corner, .. } = &mut s.doc_mut().assembly.joints[0].a.snap {
            *corner = saved["corner"].as_str().map(str::to_string);
        }
        let solved = run(&mut s, "joint.solve", json!({}));
        assert!(solved["errors"].to_string().contains("no longer exists"), "{solved}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A part design: a box sized by a parameter `w`, saved at `path`.
    fn save_part(path: &Path, w: &str) {
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "w", "expression": w}));
        run(&mut part, "solid.box", json!({"length": 10, "width": "w", "height": 5, "body_name": "Plate"}));
        run(&mut part, "file.save", json!({"path": path}));
    }

    /// The kinds of what Check Drawing finds on the open drawing (`lost` and the like).
    fn check_kinds(s: &mut Session) -> Vec<String> {
        let out = run(s, "drawing.check", json!({}));
        out["findings"].as_array().into_iter().flatten().filter_map(|f| f["kind"].as_str()).map(str::to_string).collect()
    }

    /// #43002: Break Link brought the part's history in and the drawing's dimension and balloon on
    /// the part lost their edge, without a word.
    #[test]
    fn break_link_keeps_the_drawings_dimensions_and_balloons_on_their_edges() {
        let dir = folder("break-drawing");
        let file = dir.join("plate.sc");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 40, "width": 20, "height": 5, "body_name": "Plate"}));
        run(&mut part, "file.save", json!({"path": file}));
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        let occ = s.doc.occurrences.iter().find(|o| o.component == comp).unwrap().id;
        run(&mut s, "drawing.create", json!({"name": "Drawing"}));
        run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1"}));
        let edge = |at: [f64; 3]| json!({"point": at, "path": [occ]});
        run(&mut s, "drawing.dimension.add", json!({"view": "Top", "kind": {"length": {"edge": edge([20.0, 0.0, 5.0])}}}));
        run(&mut s, "drawing.balloon.add", json!({"view": "Top", "edge": edge([20.0, 20.0, 5.0]), "at": [30, 20]}));
        let lost = |s: &mut Session| check_kinds(s).into_iter().filter(|k| k == "lost").count();
        assert_eq!(lost(&mut s), 0);
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!((&out["history"], &out["warnings"]), (&json!(true), &json!([])), "{out}");
        assert_eq!(lost(&mut s), 0, "after Break Link");
        // The balloon names the feature that builds the box now.
        let made_by = s.model.state().body("Plate").unwrap().feature;
        assert_eq!(s.doc.drawings[0].balloons[0].edge.origin_feature, made_by);
        // Undo in the model takes the drawing back to the link's names, and Redo on to the
        // history's. The drawing keeps its own steps, so it is closed for them.
        run(&mut s, "drawing.close", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.links.contains_key(&comp));
        run(&mut s, "drawing.open", json!({"drawing": "Drawing"}));
        assert_eq!(lost(&mut s), 0, "after Undo");
        run(&mut s, "drawing.close", json!({}));
        run(&mut s, "edit.redo", json!({}));
        assert!(s.doc.links.is_empty());
        run(&mut s, "drawing.open", json!({"drawing": "Drawing"}));
        assert_eq!(lost(&mut s), 0, "after Redo");
        // Saved and opened again, they stay on their edges.
        run(&mut s, "file.save", json!({"path": dir.join("asm.sc")}));
        let mut again = Session::default();
        run(&mut again, "doc.open", json!({"path": dir.join("asm.sc")}));
        run(&mut again, "drawing.open", json!({"drawing": "Drawing"}));
        assert_eq!(lost(&mut again), 0, "opened again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The part's history moves the body to a component of its own, so Break Link gives it another
    /// placement and another feature at once (#41888 with #43002): the references follow it once, there, back
    /// with Undo and there again with Redo.
    #[test]
    fn break_link_keeps_the_drawings_references_on_a_body_its_history_moves() {
        let dir = folder("break-drawing-moved");
        let file = dir.join("plate.sc");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 40, "width": 20, "height": 5, "body_name": "Plate"}));
        let inner = run(&mut part, "component.create", json!({"name": "Inner", "activate": false}))["component"].as_u64().unwrap();
        run(&mut part, "component.move_bodies", json!({"component": inner, "bodies": ["Plate"]}));
        run(&mut part, "file.save", json!({"path": file}));
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        let occ = s.doc.occurrences.iter().find(|o| o.component == comp).unwrap().id;
        run(&mut s, "drawing.create", json!({"name": "Drawing"}));
        run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1"}));
        let edge = |at: [f64; 3]| json!({"point": at, "path": [occ]});
        run(&mut s, "drawing.dimension.add", json!({"view": "Top", "kind": {"length": {"edge": edge([20.0, 0.0, 5.0])}}}));
        run(&mut s, "drawing.balloon.add", json!({"view": "Top", "edge": edge([20.0, 20.0, 5.0]), "at": [30, 20]}));
        let kept = |s: &Session| s.doc.drawings[0].balloons[0].edge.clone();
        let lost = |s: &mut Session| check_kinds(s).into_iter().filter(|k| k == "lost").count();
        let linked = kept(&s);
        assert_eq!((lost(&mut s), &linked.path), (0, &vec![occ]));
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!((&out["history"], &out["warnings"]), (&json!(true), &json!([])), "{out}");
        let broken = kept(&s);
        assert!(broken.path.len() == 2 && broken.path[0] == occ, "{broken:?}");
        assert_eq!(lost(&mut s), 0, "after Break Link");
        for (command, expected) in [("edit.undo", &linked), ("edit.redo", &broken)] {
            run(&mut s, "drawing.close", json!({}));
            run(&mut s, command, json!({}));
            assert_eq!(kept(&s), *expected, "{command}");
            run(&mut s, "drawing.open", json!({"drawing": "Drawing"}));
            assert_eq!(lost(&mut s), 0, "{command}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #43002: the drawing's own Undo, after Break Link and then a rename of the body, takes back
    /// a step from before both and keeps the balloon on its edge: Break Link noted the body by the
    /// name it had then.
    #[test]
    fn drawing_undo_after_break_link_and_a_rename_keeps_the_balloon_on_its_edge() {
        let dir = folder("break-drawing-rename");
        let file = dir.join("plate.sc");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 40, "width": 20, "height": 5, "body_name": "Plate"}));
        run(&mut part, "file.save", json!({"path": file}));
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        let occ = s.doc.occurrences.iter().find(|o| o.component == comp).unwrap().id;
        run(&mut s, "drawing.create", json!({"name": "Drawing"}));
        run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1"}));
        let edge = |at: [f64; 3]| json!({"point": at, "path": [occ]});
        run(&mut s, "drawing.balloon.add", json!({"view": "Top", "edge": edge([20.0, 20.0, 5.0]), "at": [30, 20]}));
        run(&mut s, "drawing.dimension.add", json!({"view": "Top", "kind": {"length": {"edge": edge([20.0, 0.0, 5.0])}}}));
        run(&mut s, "drawing.close", json!({}));
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["warnings"], json!([]), "{out}");
        run(&mut s, "body.rename", json!({"body": "Plate", "name": "Panel"}));
        run(&mut s, "drawing.open", json!({"drawing": "Drawing"}));
        run(&mut s, "edit.undo", json!({}));
        let d = &s.doc.drawings[0];
        assert!(d.dimensions.is_empty(), "the drawing's Undo takes the dimension back");
        let made_by = s.model.state().body("Panel").unwrap().feature;
        assert_eq!(d.balloons[0].edge.origin_feature, made_by);
        let lost = check_kinds(&mut s).into_iter().filter(|k| k == "lost").count();
        assert_eq!(lost, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn total_volume(s: &Session) -> f64 {
        s.world_state().unwrap().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum()
    }

    /// Where each body starts and ends along Y, in order, to a millionth of a millimetre.
    fn y_spans(s: &Session) -> Vec<[f64; 2]> {
        let state = s.world_state().unwrap();
        let mut spans: Vec<[f64; 2]> = state
            .bodies
            .iter()
            .map(|b| {
                let bounds = b.body.exact_bounds().unwrap();
                [bounds.min.y, bounds.max.y].map(|y| (y * 1e6).round() / 1e6)
            })
            .collect();
        spans.sort_by(|a, b| a.partial_cmp(b).unwrap());
        spans
    }

    #[test]
    fn break_link_keeps_the_hosts_identification_color() {
        let dir = folder("break-color");
        let file = dir.join("plate.sc");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length":10,"width":20,"height":5,"body_name":"Plate"}));
        run(&mut part, "appearance.identification_color", json!({"body":"Plate","color":"#ff0000"}));
        run(&mut part, "file.save", json!({"path":file}));
        let mut s = Session::default();
        let link = run(&mut s, "component.insert_design", json!({"path":file}));
        run(&mut s, "appearance.identification_color", json!({"body":"Plate","color":"#0000ff"}));
        let result = run(&mut s, "component.break_link", json!({"component":link["component"]}));
        assert_eq!(result["history"], true);
        assert_eq!(s.doc.identification_body("Plate").unwrap().color, [0, 0, 255]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn break_link_brings_the_history_in_and_keeps_one_component_for_all_placements() {
        let dir = folder("break-history");
        let file = dir.join("plate.sc");
        save_part(&file, "20 mm");
        let mut s = Session::default();
        // This design has a `w` of its own: the part's comes in as `w_2`.
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "7 mm"}));
        let inserted = run(&mut s, "component.insert_design", json!({"path": file}));
        let comp = inserted["component"].as_u64().unwrap();
        run(&mut s, "component.insert_design", json!({"path": file, "reuse": true, "translate": [50, 0, 0]}));
        let placements = |s: &Session| s.doc.occurrences.iter().filter(|o| o.component == comp).count();
        assert_eq!(placements(&s), 2);
        let components = s.doc.components.len();
        assert!((total_volume(&s) - 2000.0).abs() < 1e-6);
        let undo = s.undo.len();
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["history"], true, "{out}");
        assert_eq!(out["warnings"], json!([]), "{out}");
        assert_eq!(out["renamed_parameters"], json!([{"from": "w", "to": "w_2"}]), "{out}");
        assert_eq!(out["parameters"], json!(["w_2"]), "{out}");
        assert!(!out["features"].as_array().unwrap().is_empty(), "{out}");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        assert!(s.doc.links.is_empty());
        // The same component, still placed twice, now builds its bodies from its own history.
        assert_eq!(s.doc.components.len(), components);
        assert_eq!(placements(&s), 2);
        assert_eq!(s.doc.components.iter().find(|c| c.id == comp).unwrap().name, "plate");
        assert!(s.doc.features.iter().filter(|f| f.component == comp).all(|f| !matches!(f.kind, FeatureKind::Import { .. })));
        assert!(s.model.state().body("Plate").is_some());
        assert!((total_volume(&s) - 2000.0).abs() < 1e-6, "{}", total_volume(&s));
        // The history is editable here, and both placements follow it.
        run(&mut s, "parameters.change", json!({"name": "w_2", "expression": "30 mm"}));
        assert!((total_volume(&s) - 3000.0).abs() < 1e-6, "{}", total_volume(&s));
        // Undo brings the link back as it was.
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.links.contains_key(&comp));
        assert!(s.doc.params.iter().all(|p| p.name != "w_2"));
        assert!((total_volume(&s) - 2000.0).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A part with a box and its mirror across the box's own side comes in with its history (#44259):
    /// it kept two bodies without one. The mirror then follows the box: 10 x 20 x 5 twice, and
    /// 10 x 30 x 5 twice once the box is wider.
    #[test]
    fn break_link_brings_a_mirror_across_a_face_in_with_its_history() {
        let dir = folder("break-mirror");
        let file = dir.join("plate.sc");
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "w", "expression": "20 mm"}));
        run(&mut part, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": "w", "height": 5, "body_name": "Plate"}));
        run(&mut part, "solid.mirror", json!({"bodies": ["Plate"], "plane": {"face": [5, 20, 2.5]}}));
        run(&mut part, "file.save", json!({"path": file}));

        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        assert!((total_volume(&s) - 2000.0).abs() < 1e-6);
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["history"], true, "{out}");
        assert_eq!(out["warnings"], json!([]), "{out}");
        assert!(s.doc.features.iter().any(|f| f.component == comp && matches!(f.kind, FeatureKind::Mirror { .. })));
        assert!((total_volume(&s) - 2000.0).abs() < 1e-6, "{}", total_volume(&s));
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "30 mm"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        assert!((total_volume(&s) - 3000.0).abs() < 1e-6, "{}", total_volume(&s));
        assert_eq!(y_spans(&s), [[0.0, 30.0], [30.0, 60.0]]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A design that mirrors the box of a component in it together with a box of its own, across the
    /// first box's side, comes in with its history (#44259): the mirror names both by where they stood
    /// in the linked design. 10 x 20 x 5 and 10 x 10 x 5, each twice, are 3,000 mm3; the first made 30
    /// wide, 4,000.
    #[test]
    fn break_link_brings_a_mirror_of_a_component_inside_in_with_its_history() {
        let dir = folder("break-mirror-inside");
        let file = dir.join("plate.sc");
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "w", "expression": "20 mm"}));
        run(&mut part, "solid.box", json!({"corner": [0, 0, -20], "length": 10, "width": 10, "height": 5, "body_name": "Base"}));
        run(&mut part, "component.create", json!({"name": "Inner"}));
        run(&mut part, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": "w", "height": 5, "body_name": "Plate"}));
        run(&mut part, "component.activate", json!({"component": 0}));
        run(&mut part, "solid.mirror", json!({"bodies": ["Plate", "Base"], "plane": {"face": [5, 20, 2.5]}}));
        run(&mut part, "file.save", json!({"path": file}));

        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        assert!((total_volume(&s) - 3000.0).abs() < 1e-6, "{}", total_volume(&s));
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["history"], true, "{out}");
        assert_eq!(out["warnings"], json!([]), "{out}");
        assert!((total_volume(&s) - 3000.0).abs() < 1e-6, "{}", total_volume(&s));
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "30 mm"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        assert!((total_volume(&s) - 4000.0).abs() < 1e-6, "{}", total_volume(&s));
        assert_eq!(y_spans(&s), [[0.0, 10.0], [0.0, 30.0], [30.0, 60.0], [50.0, 60.0]]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A part whose `w` drives the width of its 10 x w x 5 box, with rows Default 20, Small (its
    /// cell reads `narrow`, 10 mm, a parameter nothing but the table names) and Large 40 mm.
    fn save_configured_part(path: &Path) {
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "w", "expression": "20 mm"}));
        run(&mut part, "parameters.add", json!({"name": "narrow", "expression": "10 mm"}));
        run(&mut part, "solid.box", json!({"length": 10, "width": "w", "height": 5, "body_name": "Plate"}));
        run(&mut part, "config.configure", json!({"params": ["w"]}));
        run(&mut part, "config.row", json!({"name": "Small", "values": {"param:w": "narrow"}}));
        run(&mut part, "config.row", json!({"name": "Large", "values": {"param:w": "40 mm"}}));
        run(&mut part, "file.save", json!({"path": path}));
    }

    fn row_names(s: &Session) -> Vec<&str> {
        s.doc.configs.rows.iter().map(|r| r.name.as_str()).collect()
    }

    /// Insert the part's Large row into `s` and break the link, in one undo step.
    fn break_configured_link(s: &mut Session, file: &Path) -> Value {
        let comp = run(s, "component.insert_design", json!({"path": file, "configuration": "Large"}))["component"].as_u64().unwrap();
        let undo = s.undo.len();
        let out = run(s, "component.break_link", json!({"component": comp}));
        assert_eq!((&out["history"], &out["warnings"]), (&json!(true), &json!([])), "{out}");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        out
    }

    /// #36025: Break Link brought the linked design's history in and left its configurations
    /// behind without a word.
    #[test]
    fn break_link_brings_the_configuration_table_in() {
        let dir = folder("break-configurations");
        let file = dir.join("plate.sc");
        save_configured_part(&file);
        let mut s = Session::default();
        let out = break_configured_link(&mut s, &file);
        assert_eq!(out["notices"], json!([]), "{out}");
        assert_eq!(row_names(&s), ["Default", "Small", "Large"]);
        assert_eq!(s.doc.configs.active.as_deref(), Some("Large"));
        assert_eq!(s.doc.configs.columns, [solidcraft_doc::config::Column::Param("w".into())]);
        assert!((total_volume(&s) - 2000.0).abs() < 1e-6, "{}", total_volume(&s));
        run(&mut s, "config.activate", json!({"row": "Small"}));
        assert!((total_volume(&s) - 500.0).abs() < 1e-6, "{}", total_volume(&s));
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.configs.is_empty(), "undo takes the table back too");
        assert_eq!(s.doc.links.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #36025: the columns and cells follow the parameters that came in under new names.
    #[test]
    fn break_link_points_the_configuration_table_at_renamed_parameters() {
        let dir = folder("break-configurations-renamed");
        let file = dir.join("plate.sc");
        save_configured_part(&file);
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "7 mm"}));
        run(&mut s, "parameters.add", json!({"name": "narrow", "expression": "3 mm"}));
        break_configured_link(&mut s, &file);
        assert_eq!(s.doc.configs.columns, [solidcraft_doc::config::Column::Param("w_2".into())]);
        assert!((total_volume(&s) - 2000.0).abs() < 1e-6, "{}", total_volume(&s));
        run(&mut s, "config.activate", json!({"row": "Small"}));
        assert!((total_volume(&s) - 500.0).abs() < 1e-6, "{}", total_volume(&s));
        assert_eq!(s.doc.params.iter().find(|p| p.name == "w").map(|p| p.expr.as_str()), Some("7 mm"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #36025: a design with a configuration table keeps it, and is told which rows stayed behind.
    #[test]
    fn break_link_into_a_design_with_configurations_names_the_rows_left_behind() {
        let dir = folder("break-configurations-own");
        let file = dir.join("plate.sc");
        save_configured_part(&file);
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "d", "expression": "3 mm"}));
        run(&mut s, "config.configure", json!({"params": ["d"]}));
        let table = s.doc.configs.clone();
        let out = break_configured_link(&mut s, &file);
        assert_eq!(s.doc.configs, table);
        let notices = out["notices"].to_string();
        assert!(notices.contains("Default, Small, Large"), "{out}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.configs, table);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #36025: a column with no copy here (a timeline folder's) is left out and named, and the
    /// cells of the columns after it stay with them.
    #[test]
    fn break_link_names_a_configuration_column_it_cannot_bring() {
        let dir = folder("break-configurations-left-out");
        let file = dir.join("plate.sc");
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "w", "expression": "20 mm"}));
        run(&mut part, "solid.box", json!({"length": 10, "width": "w", "height": 5, "body_name": "Plate"}));
        run(&mut part, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [50, 0, 0], "name": "Extra", "body_name": "Peg"}));
        let extras = run(&mut part, "timeline.group", json!({"name": "Extras", "features": ["Extra"]}))["group"].clone();
        // The folder's column first, so `w` is not where it was once the folder's is gone.
        run(&mut part, "config.configure", json!({"folders": [extras]}));
        run(&mut part, "config.configure", json!({"params": ["w"]}));
        run(&mut part, "config.row", json!({"name": "Small", "values": {"param:w": "10 mm"}}));
        run(&mut part, "config.row", json!({"name": "Large", "values": {"param:w": "40 mm"}}));
        run(&mut part, "file.save", json!({"path": file}));
        let mut s = Session::default();
        let out = break_configured_link(&mut s, &file);
        assert!(out["notices"].to_string().contains("suppress_folder:Extras"), "{out}");
        assert_eq!(s.doc.configs.columns, [solidcraft_doc::config::Column::Param("w".into())]);
        let cells: Vec<&[String]> = s.doc.configs.rows.iter().map(|r| r.cells.as_slice()).collect();
        assert_eq!(cells, [["20 mm"], ["10 mm"], ["40 mm"]]);
        run(&mut s, "config.activate", json!({"row": "Small"}));
        assert!((total_volume(&s) - 501.0).abs() < 1e-6, "{}", total_volume(&s));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #36025: a package has one table, the first linked design's, and names the rows of the
    /// others. Links are broken in the order of their components' ids, the order they were
    /// inserted in, whatever their files are called.
    #[test]
    fn package_takes_the_first_linked_table_and_names_the_rows_of_the_next() {
        let dir = folder("package-configurations");
        let (first, second) = (dir.join("zeta.sc"), dir.join("alpha.sc"));
        save_configured_part(&first);
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "w", "expression": "8 mm"}));
        run(&mut part, "solid.box", json!({"length": 4, "width": "w", "height": 4, "body_name": "Cube"}));
        run(&mut part, "config.configure", json!({"params": ["w"]}));
        run(&mut part, "config.row", json!({"name": "Wide", "values": {"param:w": "12 mm"}}));
        run(&mut part, "file.save", json!({"path": second}));
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": first}));
        run(&mut s, "component.insert_design", json!({"path": second, "translate": [0, 80, 0]}));
        run(&mut s, "file.save", json!({"path": dir.join("assembly.sc")}));
        let before = shapes(&s);
        let package = dir.join("package.sc");
        let out = run(&mut s, "file.package", json!({"path": package}));
        assert_eq!(out["not_included"], json!([]), "{out}");
        let notices: Vec<&str> = out["notices"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(notices.iter().any(|n| n.contains("alpha.sc") && n.contains("Default, Wide")), "{out}");
        assert!(notices.iter().all(|n| !n.contains("zeta.sc")), "{out}");
        assert!(s.doc.configs.is_empty(), "the open design is as it was");
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": package}));
        assert_eq!(row_names(&opened), ["Default", "Small", "Large"]);
        assert_eq!(opened.doc.configs.columns, [solidcraft_doc::config::Column::Param("w".into())]);
        assert_eq!(shapes(&opened), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #36025: an inch part into a design in mm. A number typed without a unit keeps its inches: a
    /// user parameter's by the unit that came with it, a feature input's written into the cell.
    #[test]
    fn break_link_keeps_the_units_of_an_inch_parts_configurations() {
        let dir = folder("break-configurations-inch");
        let file = dir.join("plate.sc");
        let mut part = Session::default();
        run(&mut part, "document.units", json!({"units": "in"}));
        run(&mut part, "parameters.add", json!({"name": "w", "expression": "2"}));
        run(&mut part, "solid.box", json!({"length": "1 in", "width": "w", "height": "0.5 in", "body_name": "Plate"}));
        let inputs = part.doc.all_param_exprs();
        let height = inputs.iter().find(|(_, e, _)| e.starts_with("0.5")).map(|(name, _, _)| name.clone()).unwrap();
        run(&mut part, "config.configure", json!({"params": ["w", height]}));
        let (w_key, h_key) = ("param:w".to_string(), format!("param:{height}"));
        run(&mut part, "config.row", json!({"name": "Small", "values": {(w_key.clone()): "1", (h_key.clone()): "0.5 / 2"}}));
        run(&mut part, "config.row", json!({"name": "Large", "values": {(w_key.clone()): "4", (h_key.clone()): "1"}}));
        run(&mut part, "config.row", json!({"name": "Halved", "values": {(w_key): "1", (h_key): "(3) / 2"}}));
        run(&mut part, "file.save", json!({"path": file}));
        let mut s = Session::default();
        break_configured_link(&mut s, &file);
        // 1 in long, so the volume in cubic inches is width x height.
        let cubic_inches = |s: &Session| total_volume(s) / (25.4_f64 * 25.4 * 25.4);
        assert!((cubic_inches(&s) - 4.0).abs() < 1e-6, "{}", cubic_inches(&s));
        for (row, expected) in [("Small", 0.25), ("Default", 1.0), ("Halved", 1.5), ("Large", 4.0)] {
            run(&mut s, "config.activate", json!({"row": row}));
            assert!((cubic_inches(&s) - expected).abs() < 1e-6, "{row}: {}", cubic_inches(&s));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #36025: a table from a design linked inside the linked one comes through, and a design
    /// with its own table is told the file that keeps the rows.
    #[test]
    fn break_link_brings_a_nested_links_configurations_and_names_its_file() {
        let dir = folder("break-configurations-nested");
        let (inner, outer) = (dir.join("inner.sc"), dir.join("outer.sc"));
        save_configured_part(&inner);
        let mut middle = Session::default();
        run(&mut middle, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [40, 0, 0], "body_name": "Cube"}));
        run(&mut middle, "component.insert_design", json!({"path": inner}));
        run(&mut middle, "file.save", json!({"path": outer}));
        for own_table in [false, true] {
            let mut s = Session::default();
            if own_table {
                run(&mut s, "parameters.add", json!({"name": "d", "expression": "3 mm"}));
                run(&mut s, "config.configure", json!({"params": ["d"]}));
            }
            let comp = run(&mut s, "component.insert_design", json!({"path": outer}))["component"].as_u64().unwrap();
            let out = run(&mut s, "component.break_link", json!({"component": comp}));
            assert_eq!((&out["history"], &out["warnings"]), (&json!(true), &json!([])), "{out}");
            let notices: Vec<&str> = out["notices"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            if own_table {
                assert!(notices.iter().any(|n| n.contains("inner.sc") && n.contains("Default, Small, Large")), "{out}");
                assert!(notices.iter().all(|n| !n.contains("outer.sc")), "{out}");
                assert_eq!(row_names(&s), ["Default"]);
            } else {
                assert!(notices.is_empty(), "{out}");
                assert_eq!(row_names(&s), ["Default", "Small", "Large"]);
                assert_eq!(s.doc.configs.columns, [solidcraft_doc::config::Column::Param("w".into())]);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #36025: a design with room for the parameters of the history, but not for the one only the
    /// table names too, gets the history and is told why the table stays behind.
    #[test]
    fn break_link_keeps_the_history_when_only_the_tables_parameters_do_not_fit() {
        let dir = folder("break-configurations-full");
        let file = dir.join("plate.sc");
        save_configured_part(&file);
        let mut room = Session::default();
        break_configured_link(&mut room, &file);
        let whole = room.doc.params.len();
        let mut s = Session::default();
        s.doc_mut().params = (0..=solidcraft_doc::MAX_PARAMS - whole)
            .map(|i| solidcraft_doc::Param { name: format!("own_{i}"), expr: "1 mm".into(), unit: "mm".into(), comment: String::new(), model: false })
            .collect();
        let out = break_configured_link(&mut s, &file);
        assert!(s.doc.configs.is_empty());
        let notices = out["notices"].to_string();
        assert!(notices.contains("plate.sc") && notices.contains("too many copied parameters"), "{out}");
        assert_eq!(out["parameters"], json!(["w"]), "{out}");
        assert_eq!(s.doc.params.len(), solidcraft_doc::MAX_PARAMS);
        assert!((total_volume(&s) - 2000.0).abs() < 1e-6, "{}", total_volume(&s));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #36025: a history that is refused in the end, here for a sketch on a linked face, says
    /// nothing of a configuration table, or of a link inside, that came in.
    #[test]
    fn a_refused_history_says_nothing_of_the_configuration_table() {
        let dir = folder("break-configurations-refused");
        let (file, inner) = (dir.join("plate.sc"), dir.join("peg.sc"));
        save_part(&inner, "20 mm");
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "len", "expression": "40 mm"}));
        run(&mut part, "solid.box", json!({"length": "len", "width": 30, "height": 20, "name": "Base", "body_name": "Block"}));
        let bases = run(&mut part, "timeline.group", json!({"name": "Bases", "features": ["Base"]}))["group"].clone();
        run(&mut part, "config.configure", json!({"folders": [bases]}));
        run(&mut part, "config.configure", json!({"params": ["len"]}));
        run(&mut part, "component.insert_design", json!({"path": inner, "translate": [100, 0, 0]}));
        run(&mut part, "file.save", json!({"path": file}));
        for sketched in [false, true] {
            let mut s = Session::default();
            let comp = run(&mut s, "component.insert_design", json!({"path": file, "name": "A"}))["component"].as_u64().unwrap();
            if sketched {
                run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}, "name": "OnTop"}));
            }
            let out = run(&mut s, "component.break_link", json!({"component": comp}));
            assert_eq!(out["history"], json!(!sketched), "{out}");
            assert_eq!(out["notices"].to_string().contains("configuration table"), !sketched, "{out}");
            assert_eq!(out["nested_links"].as_array().map(Vec::len), Some(usize::from(!sketched)), "{out}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn break_link_of_a_design_without_configurations_makes_no_table() {
        let dir = folder("break-no-configurations");
        let file = dir.join("plate.sc");
        save_part(&file, "20 mm");
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        let undo = s.undo.len();
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!((&out["history"], &out["notices"]), (&json!(true), &json!([])), "{out}");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        assert!(s.doc.configs.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #33452: a user parameter of the linked design that only places a sketch point (no feature
    /// input and no dimension reads it) was not brought in, so the copied sketch could not place
    /// its point and the component kept bare bodies. It comes in with the history, under a new
    /// name where this design has one of its name, and the point follows it.
    #[test]
    fn break_link_brings_a_parameter_that_only_places_a_sketch_point() {
        let dir = folder("break-point-parameter");
        let file = dir.join("part.sc");
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "gap_x", "expression": "5 mm"}));
        run(&mut part, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut part, "sketch.line", json!({"points": [["gap_x", 0], [20, 0], [20, 10], ["gap_x", 10]], "closed": true}));
        run(&mut part, "sketch.finish", json!({}));
        run(&mut part, "solid.extrude", json!({"sketch": "S", "distance": 10}));
        run(&mut part, "file.save", json!({"path": file}));
        let mut s = Session::default();
        // This design has a `gap_x` of its own: the part's comes in as `gap_x_2`.
        run(&mut s, "parameters.add", json!({"name": "gap_x", "expression": "1 mm"}));
        let comp = run(&mut s, "component.insert_design", json!({"path": file, "name": "Linked"}))["component"].as_u64().unwrap();
        assert!((total_volume(&s) - 1500.0).abs() < 1e-6, "{}", total_volume(&s));
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!((&out["history"], &out["warnings"]), (&json!(true), &json!([])), "{out}");
        assert_eq!(out["parameters"], json!(["gap_x_2"]), "{out}");
        assert_eq!(out["features"].as_array().map(Vec::len), Some(2), "{out}");
        assert!((total_volume(&s) - 1500.0).abs() < 1e-6, "{}", total_volume(&s));
        // The point follows the parameter that came in, not this design's own.
        run(&mut s, "parameters.change", json!({"name": "gap_x", "expression": "3 mm"}));
        assert!((total_volume(&s) - 1500.0).abs() < 1e-6, "{}", total_volume(&s));
        run(&mut s, "parameters.change", json!({"name": "gap_x_2", "expression": "10 mm"}));
        assert!((total_volume(&s) - 1000.0).abs() < 1e-6, "{}", total_volume(&s));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The joints and motion studies a linked design brings follow its parameters, not this
    /// design's parameters of the same names.
    #[test]
    fn break_link_brings_the_parameters_its_joints_and_motion_studies_follow() {
        use solidcraft_doc::joints::Size;
        let dir = folder("break-joint-parameters");
        let part = dir.join("part.sc");
        let mut p = Session::default();
        run(&mut p, "parameters.add", json!({"name": "Gap", "expression": "10 mm"}));
        run(&mut p, "parameters.add", json!({"name": "Reach", "expression": "4 mm"}));
        // A name the renamed `Gap` takes, and one only a study that does not come along reads.
        run(&mut p, "parameters.add", json!({"name": "Gap_2", "expression": "2 mm"}));
        run(&mut p, "parameters.add", json!({"name": "Spare", "expression": "1 mm"}));
        let fixed = run(&mut p, "component.create", json!({"name": "Support"}))["occurrence"].as_u64().unwrap();
        run(&mut p, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "SupportBox"}));
        run(&mut p, "occurrence.ground", json!({"occurrence": fixed, "grounded": true}));
        run(&mut p, "component.activate", json!({"component": 0}));
        let moving = run(&mut p, "component.create", json!({"name": "Slide"}))["occurrence"].as_u64().unwrap();
        run(&mut p, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [0, 0, 5], "body_name": "SlideBox"}));
        run(&mut p, "component.activate", json!({"component": 0}));
        let rail = run(&mut p, "joint.as_built", json!({"type": "slider", "a": fixed, "b": moving, "name": "Rail"}))["joint"].as_u64().unwrap();
        run(&mut p, "joint.edit", json!({"joint": rail, "offset": "Gap"}));
        let mut wheel = |name: &str, x: i32| {
            let made = run(&mut p, "component.create", json!({"name": name}))["occurrence"].as_u64().unwrap();
            run(&mut p, "solid.box", json!({"length": 2, "width": 2, "height": "Gap_2", "corner": [x, 0, 0], "body_name": name}));
            run(&mut p, "component.activate", json!({"component": 0}));
            run(&mut p, "joint.as_built", json!({"type": "revolute", "a": fixed, "b": made}))["joint"].as_u64().unwrap()
        };
        let (driver, driven) = (wheel("Driver", 20), wheel("Driven", 40));
        run(&mut p, "joint.gear", json!({"a": driver, "b": driven, "ra": "Gap", "rb": "Reach"}));
        run(
            &mut p,
            "motion.study",
            json!({"name": "Travel", "steps": 10, "keys": [{"joint": rail, "points": [[0, 0], [10, "Reach"]], "curves": ["Reach * t"]}],
                "params": [{"step": 0, "name": "Gap", "value": "Reach + 6 mm"}]}),
        );
        run(&mut p, "motion.study", json!({"name": "Only", "steps": 2, "params": [{"step": 0, "name": "Spare", "value": "2 mm"}]}));
        run(&mut p, "component.capture_position", json!({"joints": [{"joint": rail, "values": [10], "exprs": ["Gap"]}]}));
        run(&mut p, "file.save", json!({"path": part}));
        let read = |s: &Session| {
            let a = &s.doc.assembly;
            let study = &a.studies[0];
            let mut out = vec![a.joints[0].exprs.offset.clone().unwrap(), study.keys[0].exprs[1].clone().unwrap()];
            out.extend(study.keys[0].curves.iter().flatten().cloned());
            out.extend(study.params.iter().flat_map(|k| [k.name.clone(), k.value.clone()]));
            for size in a.links[0].coupling.as_ref().unwrap().sizes() {
                if let Size::Expr(e) = size {
                    out.push(e.clone());
                }
            }
            out
        };
        // This design has a `Gap` of its own, or none.
        for (own, gap) in [(Some("100 mm"), "Gap_2"), (None, "Gap")] {
            let mut s = Session::default();
            if let Some(own) = own {
                run(&mut s, "parameters.add", json!({"name": "Gap", "expression": own}));
                run(&mut s, "parameters.add", json!({"name": "Reach", "expression": own}));
            }
            run(&mut s, "file.save", json!({"path": dir.join("host.sc")}));
            let inserted = run(&mut s, "component.insert_design", json!({"path": part}));
            let shown = centroids(&s);
            let r = run(&mut s, "component.break_link", json!({"component": inserted["component"]}));
            assert_eq!((&r["history"], &r["warnings"]), (&json!(true), &json!([])), "{own:?}: {r}");
            assert_eq!(centroids(&s), shown, "{own:?}");
            let reach = gap.replace("Gap", "Reach");
            let expected = [gap, &reach, &format!("{reach} * t"), gap, &format!("{reach} + 6 mm"), gap, &reach].map(str::to_string);
            assert_eq!(read(&s), expected, "{own:?}");
            let captured = s.doc.features.iter().find_map(|f| match &f.kind {
                FeatureKind::CapturePosition { joints, .. } => joints.first().and_then(|j| j.exprs.first().cloned().flatten()),
                _ => None,
            });
            assert_eq!(captured.as_deref(), Some(gap), "{own:?}");
            assert!(s.doc.params.iter().all(|p| p.name != "Spare"), "{own:?}: {r}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn break_link_keeps_the_part_number_of_a_part_in_a_subcomponent() {
        let dir = folder("break-number");
        let file = dir.join("part.sc");
        let mut part = Session::default();
        run(&mut part, "component.create", json!({"name": "Sub", "parent": 0}));
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut part, "document.metadata.set", json!({"values": {"part_number": "PN-123", "description": "test part"}}));
        run(&mut part, "file.save", json!({"path": file}));
        let mut s = Session::default();
        for name in ["A1", "A2"] {
            run(&mut s, "component.insert_design", json!({"path": file, "name": name, "parent": 0}));
        }
        for name in ["A1", "A2"] {
            run(&mut s, "component.break_link", json!({"component": name}));
        }
        let bom = run(&mut s, "assembly.bom", json!({"group_by": ["part_number"]}));
        let rows = bom["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{bom}");
        assert_eq!(
            (&rows[0]["part_number"], &rows[0]["description"], &rows[0]["count"]),
            (&json!("PN-123"), &json!("test part"), &json!(2)),
            "{bom}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn break_link_after_extract_brings_the_subcomponents_and_keeps_the_joints() {
        let dir = folder("break-joints");
        let (mut s, plate, other) = assembly();
        let plate_occ = s.doc.occurrence_of(plate).map(|o| o.id).unwrap();
        let other_occ = s.doc.occurrence_of(other).map(|o| o.id).unwrap();
        let face = |s: &Session, body: &str, top: bool| {
            let w = s.world_state().unwrap();
            let m = solidcraft_kernel::measure(&w.body(body).unwrap().body).unwrap();
            [(m.bbox.min.x + m.bbox.max.x) / 2.0, (m.bbox.min.y + m.bbox.max.y) / 2.0, if top { m.bbox.max.z } else { m.bbox.min.z }]
        };
        let (top, bottom) = (face(&s, "PlateBody", true), face(&s, "OtherBody", false));
        run(
            &mut s,
            "joint.create",
            json!({"name": "Stack", "type": "rigid", "a": {"occurrence": plate_occ, "face": top}, "b": {"occurrence": other_occ, "face": bottom}}),
        );
        let cen = centroids(&s);
        run(&mut s, "component.extract", json!({"component": "Plate", "path": dir.join("plate.solidcraft")}));
        assert!(s.doc.links.contains_key(&plate));
        let out = run(&mut s, "component.break_link", json!({"component": "Plate"}));
        assert_eq!((&out["history"], &out["warnings"]), (&json!(true), &json!([])), "{out}");
        assert_eq!(out["components"], 1, "the Pin comes back: {out}");
        assert!(s.doc.links.is_empty());
        // The Pin is Plate's subcomponent again, held by the joint that went to the file.
        let pin = s.doc.components.iter().find(|c| c.name == "Pin").unwrap();
        assert_eq!(pin.parent, plate);
        assert!(s.doc.assembly.joints.iter().any(|j| j.name == "PinHold"), "{:?}", s.doc.assembly.joints);
        // The plate's height comes back as a parameter (renamed when this design kept a `plate_h`).
        let height = out["parameters"][0].as_str().unwrap().to_string();
        assert!(height.starts_with("plate_h"), "{out}");
        // The joint on the linked face stays on the same face.
        let joint = run(&mut s, "joint.inspect", json!({"joint": "Stack"}));
        assert_eq!(joint["joints"][0]["a"]["resolves"], true, "{joint}");
        assert_eq!(joint["joints"][0]["errors"], json!([]), "{joint}");
        run(&mut s, "joint.solve", json!({}));
        assert_eq!(centroids(&s), cen);
        run(&mut s, "parameters.change", json!({"name": height, "expression": "20 mm"}));
        assert_eq!(volumes(&s)["PlateBody"], 40 * 30 * 20 * 1000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A copy of a design ([`Session::scratch`]) has no file of its own: Break Link there finds the
    /// linked files beside the design's own file, two inside the linked design too, and answers and
    /// leaves the same as on the design.
    #[test]
    fn break_link_on_a_copy_reads_from_the_designs_folder() {
        let dir = folder("break-copy");
        let parts = dir.join("parts");
        std::fs::create_dir_all(&parts).unwrap();
        for name in ["one", "two"] {
            save_part(&parts.join(format!("{name}.sc")), "20 mm");
        }
        let (middle, asm) = (dir.join("middle.sc"), dir.join("asm.sc"));
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "Cube"}));
        for (name, x) in [("one", 20), ("two", 100)] {
            run(&mut s, "component.insert_design", json!({"path": parts.join(format!("{name}.sc")), "translate": [x, 0, 0]}));
        }
        run(&mut s, "file.save", json!({"path": middle}));
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": middle}));
        run(&mut s, "file.save", json!({"path": asm}));
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": asm}));
        let mut copy = s.scratch();
        let break_link = |s: &mut Session| {
            let mut out = run(s, "component.break_link", json!({"component": "middle"}));
            out.as_object_mut().unwrap().remove("ms");
            out
        };
        let (on_copy, out) = (break_link(&mut copy), break_link(&mut s));
        assert_eq!((&out["history"], &out["path"]), (&json!(true), &json!("middle.sc")), "{out}");
        assert_eq!(out["nested_links"].as_array().map(Vec::len), Some(2), "{out}");
        assert_eq!(on_copy, out);
        assert_eq!(shapes(&copy), shapes(&s));
        assert!(copy.doc.links.is_empty() && copy.doc.features == s.doc.features);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn break_link_breaks_the_links_inside_the_linked_design_too() {
        let dir = folder("break-nested");
        let (inner, outer) = (dir.join("inner.sc"), dir.join("outer.sc"));
        save_part(&inner, "20 mm");
        let mut middle = Session::default();
        run(&mut middle, "solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "Cube"}));
        run(&mut middle, "component.insert_design", json!({"path": inner, "translate": [20, 0, 0]}));
        run(&mut middle, "file.save", json!({"path": outer}));
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": outer}));
        let before = shapes(&s);
        let out = run(&mut s, "component.break_link", json!({"component": "outer"}));
        assert_eq!((&out["history"], &out["warnings"]), (&json!(true), &json!([])), "{out}");
        assert_eq!(out["nested_links"], json!([inner.display().to_string()]), "{out}");
        assert!(s.doc.links.is_empty(), "nothing stays linked");
        assert_eq!(shapes(&s), before);
        // The inner part's history came along: its parameter drives its plate here.
        assert_eq!(out["parameters"], json!(["w"]), "{out}");
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "30 mm"}));
        assert!((total_volume(&s) - (64.0 + 1500.0)).abs() < 1e-6, "{}", total_volume(&s));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Break Link computed on a copy of the design, as the window computes it beside itself, finds
    /// the linked file from the design's folder, though a copy has no file of its own, and both of
    /// the links inside that file.
    #[test]
    fn break_link_computed_on_a_copy_finds_the_files_beside_the_design() {
        let dir = folder("break-beside");
        std::fs::create_dir_all(dir.join("parts")).unwrap();
        let mut middle = Session::default();
        for (name, x) in [("one", 0), ("two", 100)] {
            let part = dir.join("parts").join(format!("{name}.sc"));
            save_part(&part, "20 mm");
            run(&mut middle, "component.insert_design", json!({"path": part, "translate": [x, 0, 0]}));
        }
        run(&mut middle, "file.save", json!({"path": dir.join("middle.sc")}));
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": dir.join("middle.sc")}));
        run(&mut s, "file.save", json!({"path": dir.join("whole.sc")}));
        let before = shapes(&s);
        let prepared = s.scratch().compute_commands(&[("component.break_link".into(), json!({"component": "middle"}))], None).unwrap();
        let replies = s.accept_commands(prepared).unwrap();
        let out = &replies[0].1;
        assert_eq!((&out["history"], &out["warnings"], &out["path"]), (&json!(true), &json!([]), &json!("middle.sc")), "{out}");
        assert_eq!(out["nested_links"].as_array().map(Vec::len), Some(2), "{out}");
        assert!(s.doc.links.is_empty() && s.path.is_some());
        assert_eq!(shapes(&s), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn break_link_keeps_history_with_the_links_own_parameters() {
        let dir = folder("break-parameters");
        let wheel = dir.join("wheel.sc");
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "diameter", "expression": "40 mm"}));
        run(&mut part, "solid.cylinder", json!({"diameter": "diameter", "height": 10, "name": "Rim", "body_name": "Wheel"}));
        run(&mut part, "file.save", json!({"path": wheel.to_str().unwrap()}));
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": wheel.to_str().unwrap()}))["component"].as_u64().unwrap();
        run(&mut s, "component.set_link_parameters", json!({"component": comp, "parameters": {"diameter": "50 mm"}}));
        let linked = shapes(&s);
        let r = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(r["history"], json!(true), "{r}");
        assert_eq!(shapes(&s), linked);
        let d = s.doc.params.iter().find(|p| p.name == "diameter").unwrap();
        assert_eq!(d.expr, "50 mm");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The part the link is broken into keeps its own quantity and built part number, even where
    /// they name a parameter the linked design also has; only the linked design's copy is renamed.
    #[test]
    fn break_link_leaves_the_hosts_own_quantity_and_part_number_expressions() {
        let dir = folder("break-own-expressions");
        let wheel = dir.join("wheel.sc");
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "diameter", "expression": "40 mm"}));
        run(&mut part, "parameters.add", json!({"name": "code", "expression": "3 mm"}));
        run(&mut part, "document.metadata.set", json!({"values": {"part_number_expression": "'R-' + number(code, 0)"}}));
        run(&mut part, "solid.cylinder", json!({"diameter": "diameter", "height": 10, "name": "Rim", "body_name": "Wheel"}));
        run(&mut part, "file.save", json!({"path": wheel.to_str().unwrap()}));
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "diameter", "expression": "7 mm"}));
        let comp = run(&mut s, "component.insert_design", json!({"path": wheel.to_str().unwrap()}))["component"].as_u64().unwrap();
        run(
            &mut s,
            "component.metadata.set",
            json!({"component": comp, "part_number_expression": "'W-' + number(diameter, 0)", "bom_quantity": "diameter * 2"}),
        );
        let row = |s: &mut Session| run(s, "assembly.bom", json!({}))["rows"][0].clone();
        let before = row(&mut s);
        assert_eq!(before["part_number"], json!("W-7"), "{before}");
        run(&mut s, "component.break_link", json!({"component": comp}));
        let after = row(&mut s);
        assert_eq!((&after["part_number"], &after["quantity"]), (&before["part_number"], &before["quantity"]), "{after}");
        let own = &s.doc.components.iter().find(|c| c.id == comp).unwrap().metadata;
        assert_eq!(own.text(solidcraft_doc::metadata::PART_NUMBER_EXPRESSION), Some("'W-' + number(diameter, 0)"));
        assert_eq!(own.bom_quantity(), Some("diameter * 2"));
        // Nothing comes along for the linked design's root, whose expressions are not copied.
        assert!(s.doc.params.iter().all(|p| p.name != "code"), "{:?}", s.doc.params);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A suppressed link shows no bodies; its history still comes in, suppressed as the link was.
    #[test]
    fn break_link_of_a_suppressed_link_brings_the_history_in_suppressed() {
        let dir = folder("break-suppressed");
        let part = dir.join("part.sc");
        let mut p = Session::default();
        run(&mut p, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
        run(&mut p, "file.save", json!({"path": part}));
        let mut s = Session::default();
        run(&mut s, "file.save", json!({"path": dir.join("host.sc")}));
        let inserted = run(&mut s, "component.insert_design", json!({"path": part}));
        run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Steel"}));
        let shown = shapes(&s);
        run(&mut s, "timeline.suppress", json!({"feature": inserted["feature"], "suppressed": true}));

        let r = run(&mut s, "component.break_link", json!({"component": inserted["component"]}));
        assert_eq!((&r["history"], &r["warnings"]), (&json!(true), &json!([])), "{r}");
        assert!(shapes(&s).is_empty(), "still suppressed: {:?}", shapes(&s));
        let features: Vec<(u64, bool)> = s.doc.features.iter().map(|f| (f.id, f.suppressed)).collect();
        assert!(!features.is_empty() && features.iter().all(|f| f.1), "{features:?}");

        for (id, _) in features {
            run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
        }
        assert_eq!(shapes(&s), shown);
        assert_eq!(s.doc.materials.get("Block").map(String::as_str), Some("Steel"));
    }

    /// A suppressed link to a design with configurations brings its table in as a shown one does
    /// (#36025), and stays suppressed whichever row is active. Unsuppressed, it is the active row's:
    /// 10 x 40 x 5 in Large and 10 x 10 x 5 in Small.
    #[test]
    fn break_link_of_a_suppressed_link_brings_the_configuration_table_in() {
        let dir = folder("break-suppressed-configurations");
        let file = dir.join("plate.sc");
        save_configured_part(&file);
        let mut s = Session::default();
        let inserted = run(&mut s, "component.insert_design", json!({"path": file, "configuration": "Large"}));
        run(&mut s, "timeline.suppress", json!({"feature": inserted["feature"], "suppressed": true}));
        let r = run(&mut s, "component.break_link", json!({"component": inserted["component"]}));
        assert_eq!((&r["history"], &r["warnings"], &r["notices"]), (&json!(true), &json!([]), &json!([])), "{r}");
        assert_eq!((row_names(&s), s.doc.configs.active.as_deref()), (vec!["Default", "Small", "Large"], Some("Large")));
        let ids: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
        let suppress = |s: &mut Session, on: bool| {
            for id in &ids {
                run(s, "timeline.suppress", json!({"feature": id, "suppressed": on}));
            }
        };
        for (row, volume) in [("Large", 2000.0), ("Small", 500.0)] {
            run(&mut s, "config.activate", json!({"row": row}));
            assert!(shapes(&s).is_empty() && s.doc.features.iter().all(|f| f.suppressed), "{row}: {:?}", shapes(&s));
            suppress(&mut s, false);
            assert!((total_volume(&s) - volume).abs() < 1e-6, "{row}: {}", total_volume(&s));
            suppress(&mut s, true);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A row of the linked design's table can switch one feature of a suppressed component back on
    /// without the rest: the reply names it. A column that no row switches on is not named.
    #[test]
    fn break_link_of_a_suppressed_link_names_what_a_configuration_row_brings_back() {
        for without_alone in [false, true] {
            let dir = folder("break-suppressed-switched");
            let file = dir.join("plate.sc");
            let mut p = Session::default();
            run(&mut p, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"}));
            let peg = json!({"length": 1, "width": 1, "height": 1, "corner": [50, 0, 0], "name": "Extra", "body_name": "Peg"});
            let peg = run(&mut p, "solid.box", peg)["feature"].clone();
            let column = format!("suppress:{peg}");
            run(&mut p, "config.column", json!({"feature": peg}));
            for (row, off) in [("With", without_alone), ("Without", true)] {
                run(&mut p, "config.row", json!({"name": row, "values": {column.clone(): off}}));
            }
            run(&mut p, "file.save", json!({"path": file}));
            let mut s = Session::default();
            let inserted = run(&mut s, "component.insert_design", json!({"path": file, "configuration": "With"}));
            run(&mut s, "timeline.suppress", json!({"feature": inserted["feature"], "suppressed": true}));
            let r = run(&mut s, "component.break_link", json!({"component": inserted["component"]}));
            assert_eq!((&r["history"], &r["features"], &r["warnings"]), (&json!(true), &json!(["Box1", "Extra"]), &json!([])), "{r}");
            assert_eq!(row_names(&s), ["With", "Without"]);
            assert!(shapes(&s).is_empty() && s.doc.features.iter().all(|f| f.suppressed), "{:?}", shapes(&s));
            let notices = r["notices"].to_string();
            let named = notices.contains("plate is suppressed: activating a configuration row can bring back `Extra`\"");
            assert_eq!((named, notices.contains("bring back")), (!without_alone, !without_alone), "{r}");
            run(&mut s, "config.activate", json!({"row": "With"}));
            let shown: Vec<&str> = s.doc.features.iter().filter(|f| !f.suppressed).map(|f| f.name.as_str()).collect();
            assert_eq!(shown, if without_alone { vec![] } else { vec!["Extra"] });
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Suppressing a link leaves its meshes shown; Break Link does not hide them.
    #[test]
    fn break_link_of_a_suppressed_link_keeps_its_meshes_shown() {
        let dir = folder("break-suppressed-mesh");
        let (stl, part) = (dir.join("chip.stl"), dir.join("part.sc"));
        let mut chip = Session::default();
        run(&mut chip, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
        run(&mut chip, "file.export", json!({"path": stl}));
        let mut p = Session::default();
        run(&mut p, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Block"}));
        run(&mut p, "file.insert_mesh", json!({"path": stl}));
        run(&mut p, "file.save", json!({"path": part}));
        let mut s = Session::default();
        run(&mut s, "file.save", json!({"path": dir.join("host.sc")}));
        let inserted = run(&mut s, "component.insert_design", json!({"path": part}));
        let names = |s: &Session| s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect::<BTreeSet<_>>();
        run(&mut s, "timeline.suppress", json!({"feature": inserted["feature"], "suppressed": true}));
        let shown = names(&s);
        assert_eq!(shown.len(), 1, "the mesh alone stays shown: {shown:?}");

        let r = run(&mut s, "component.break_link", json!({"component": inserted["component"]}));
        assert_eq!((&r["history"], &r["warnings"]), (&json!(true), &json!([])), "{r}");
        assert_eq!(names(&s), shown);
    }

    /// The configuration table's column for a link is its feature's: a suppressed link that a
    /// configuration switches keeps its bodies and the column, so the other one still shows it.
    #[test]
    fn break_link_of_a_link_a_configuration_leaves_out_keeps_the_configurations() {
        let dir = folder("break-configured");
        let part = dir.join("part.sc");
        let mut p = Session::default();
        run(&mut p, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
        run(&mut p, "file.save", json!({"path": part}));
        let mut s = Session::default();
        run(&mut s, "file.save", json!({"path": dir.join("host.sc")}));
        let inserted = run(&mut s, "component.insert_design", json!({"path": part}));
        let shown = shapes(&s);
        let column = format!("suppress:{}", inserted["feature"]);
        run(&mut s, "config.column", json!({"feature": inserted["feature"]}));
        run(&mut s, "config.row", json!({"name": "Default", "values": {column.clone(): false}}));
        run(&mut s, "config.row", json!({"name": "Without", "values": {column: true}}));
        run(&mut s, "config.activate", json!({"row": "Without"}));
        assert!(shapes(&s).is_empty(), "{:?}", shapes(&s));

        let r = run(&mut s, "component.break_link", json!({"component": inserted["component"]}));
        assert_eq!(r["history"], json!(false), "{r}");
        assert!(r["warnings"].to_string().contains("a configuration switches it on and off"), "{r}");
        assert!(shapes(&s).is_empty(), "{:?}", shapes(&s));
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert_eq!(shapes(&s), shown);
    }

    /// Unsuppressing everything brought in would also unsuppress what the linked design had
    /// suppressed itself, so the reply names those.
    #[test]
    fn break_link_of_a_suppressed_link_names_what_the_design_had_suppressed() {
        let dir = folder("break-suppressed-notice");
        let part = dir.join("part.sc");
        let mut p = Session::default();
        run(&mut p, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
        run(&mut p, "solid.fillet", json!({"edges": [[5, 0, 10]], "radius": 2, "name": "Round"}));
        run(&mut p, "timeline.suppress", json!({"feature": "Round", "suppressed": true}));
        run(&mut p, "file.save", json!({"path": part}));
        let mut s = Session::default();
        run(&mut s, "file.save", json!({"path": dir.join("host.sc")}));
        let inserted = run(&mut s, "component.insert_design", json!({"path": part}));
        run(&mut s, "timeline.suppress", json!({"feature": inserted["feature"], "suppressed": true}));

        let r = run(&mut s, "component.break_link", json!({"component": inserted["component"]}));
        assert_eq!(r["history"], json!(true), "{r}");
        assert!(r["notices"].to_string().contains("already suppressed in the linked design: `Round`"), "{r}");
    }

    #[test]
    fn break_link_of_a_missing_design_keeps_the_bodies_and_says_so() {
        let dir = folder("break-missing");
        let file = dir.join("plate.sc");
        save_part(&file, "20 mm");
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        std::fs::remove_file(&file).unwrap();
        let before = shapes(&s);
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["history"], false, "{out}");
        let warning = out["warnings"][0].as_str().unwrap();
        assert!(warning.contains("plate.sc") && warning.contains("history"), "{warning}");
        assert!(s.doc.links.is_empty());
        assert_eq!(shapes(&s), before);
        assert!(s.doc.features.iter().any(|f| f.component == comp && matches!(f.kind, FeatureKind::Import { .. })));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #25555: Break Link keeps full history when renumbering pushes one face of a numbered edge
    /// (`~2`) from one digit to two while the other stays single-digit, flipping text sort order.
    #[test]
    fn break_link_keeps_history_when_renumbering_flips_edge_face_sort_order() {
        let dir = folder("break-digit-flip");
        let make_slotted_tube = |path: &Path, spacers: usize| {
            let mut part = Session::default();
            run(&mut part, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
            run(&mut part, "sketch.line", json!({"points": [[18, 0], [25, 0]]}));
            run(&mut part, "sketch.line", json!({"points": [[25, 0], [25, 40]]}));
            run(&mut part, "sketch.line", json!({"points": [[25, 40], [18, 40]]}));
            run(&mut part, "sketch.line", json!({"points": [[18, 40], [18, 0]]}));
            run(&mut part, "sketch.finish", json!({}));
            run(&mut part, "solid.revolve", json!({"sketch": "Profile", "axis": "Y", "angle": "360 deg", "body_name": "Tube", "name": "Tube"}));
            for i in 0..spacers {
                run(&mut part, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60 + i * 8, 0, 0]}));
            }
            run(
                &mut part,
                "solid.box",
                json!({"length": 10, "width": 20, "height": 5, "corner": [17, 10, -2.5], "operation": "cut", "targets": ["Tube"], "name": "Slot"}),
            );
            run(&mut part, "solid.chamfer", json!({"edges": [[18, 30, 0]], "distance": 1, "tangent_chain": false, "name": "Lead-in"}));
            assert!(part.model.results.iter().all(|r| r.error.is_none()), "source part errors: {:?}", part.model.results);
            run(&mut part, "file.save", json!({"path": path}));
        };

        // Case 1: 4 spacer boxes into an empty design (Tube F2->F5, Slot F7->F10).
        let part4 = dir.join("part4.sc");
        make_slotted_tube(&part4, 4);
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": part4}))["component"].as_u64().unwrap();
        let before = shapes(&s);
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!((&out["history"], &out["warnings"]), (&json!(true), &json!([])), "{out}");
        assert_eq!(out["features"].as_array().map(Vec::len), Some(8), "{out}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "assembly errors: {:?}", s.model.results);
        assert_eq!(shapes(&s), before);

        // Case 2: 9 spacer boxes into a design that already has 5 features (Tube F2->F10, Slot F12->F20).
        let part9 = dir.join("part9.sc");
        make_slotted_tube(&part9, 9);
        let mut s2 = Session::default();
        for i in 0..5 {
            run(&mut s2, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [-40 - i * 8, 0, 0]}));
        }
        let comp2 = run(&mut s2, "component.insert_design", json!({"path": part9}))["component"].as_u64().unwrap();
        let before2 = shapes(&s2);
        let out2 = run(&mut s2, "component.break_link", json!({"component": comp2}));
        assert_eq!((&out2["history"], &out2["warnings"]), (&json!(true), &json!([])), "{out2}");
        assert_eq!(out2["features"].as_array().map(Vec::len), Some(13), "{out2}");
        assert!(s2.model.results.iter().all(|r| r.error.is_none()), "assembly2 errors: {:?}", s2.model.results);
        assert_eq!(shapes(&s2), before2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Whether the design file at `path` holds a rebuild cache.
    fn has_cache(path: &Path) -> bool {
        let bytes = std::fs::read(path).unwrap();
        solidcraft_io::DesignContainerReader::from_written_bytes(&bytes).unwrap().has_model_cache()
    }

    /// `assembly.sc`, saved in `dir`: a 2 x 3 x 4 Base of its own, a linked plate (10 x 20 x 5,
    /// its width a parameter) and a linked `outer.sc` (a 4 mm cube) that itself links a second
    /// plate placed at x = 20; 24 + 1000 + 64 + 1000 mm3 in all.
    fn linked_assembly(dir: &Path) -> Session {
        let (plate, inner, outer) = (dir.join("plate.sc"), dir.join("inner.sc"), dir.join("outer.sc"));
        save_part(&plate, "20 mm");
        save_part(&inner, "20 mm");
        let mut middle = Session::default();
        run(&mut middle, "solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "Cube"}));
        run(&mut middle, "component.insert_design", json!({"path": inner, "translate": [20, 0, 0]}));
        run(&mut middle, "file.save", json!({"path": outer}));
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 2, "width": 3, "height": 4, "body_name": "Base"}));
        run(&mut s, "component.insert_design", json!({"path": plate, "translate": [0, 40, 0]}));
        run(&mut s, "component.insert_design", json!({"path": outer, "translate": [0, -40, 0]}));
        run(&mut s, "file.save", json!({"path": dir.join("assembly.sc")}));
        s
    }

    #[test]
    fn package_saves_the_design_and_everything_it_links_as_one_file_without_links_or_cache() {
        let dir = folder("package");
        let mut s = linked_assembly(&dir);
        let own = dir.join("assembly.sc");
        let original = std::fs::read(&own).unwrap();
        let before = shapes(&s);
        assert!((total_volume(&s) - 2088.0).abs() < 1e-6, "{}", total_volume(&s));
        let package = dir.join("sent").join("package.sc");
        std::fs::create_dir_all(package.parent().unwrap()).unwrap();
        let out = run(&mut s, "file.package", json!({"path": package}));
        assert_eq!(out["not_included"], json!([]), "{out}");
        let brought: Vec<&str> = out["brought_in"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        for file in ["plate.sc", "outer.sc", "inner.sc"] {
            assert!(brought.iter().any(|b| b.ends_with(file)), "{file} not in {brought:?}");
        }
        // The open design, its file and its links are as they were.
        assert_eq!(s.doc.links.len(), 2);
        assert_eq!(s.path.as_deref(), Some(own.to_str().unwrap()));
        assert_eq!(std::fs::read(&own).unwrap(), original);
        // The package opens on its own, with no links, and rebuilds the same bodies: the linked
        // designs came in with their history (the plates' `w`, the second one renamed).
        assert!(!has_cache(&package), "the rebuild cache is left out");
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": package}));
        assert!(opened.doc.links.is_empty());
        assert!(opened.model.results.iter().all(|r| r.error.is_none()));
        assert_eq!(shapes(&opened), before);
        assert!(!opened.doc.features.iter().any(|f| matches!(f.kind, FeatureKind::Import { .. })), "every body has its history");
        let widths: Vec<&str> = opened.doc.params.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(widths, ["w", "w_2"]);
        // The same design with its cache is bigger.
        let cached = dir.join("sent").join("cached.sc");
        let saved = run(&mut opened, "file.save_as", json!({"path": cached, "compression": "compact"}));
        assert!(has_cache(&cached));
        let (without, with) = (out["bytes"].as_u64().unwrap(), saved["bytes"].as_u64().unwrap());
        assert!(without < with, "package {without} bytes, with the cache {with}");
        // Not over the design's own file, nor a file it links.
        for path in [own.clone(), dir.join("plate.sc")] {
            let e = s.execute("file.package", &json!({"path": path})).unwrap_err().to_string();
            assert!(e.contains("new file"), "{e}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn package_without_history_keeps_the_bodies_only_each_as_brep_or_mesh() {
        let dir = folder("package-flat");
        let mut s = linked_assembly(&dir);
        let bodies = s.world_state().unwrap().bodies.len();
        let package = dir.join("flat.sc");
        // Meshes are for a package without history only.
        let e = s.execute("file.package", &json!({"path": package, "as_mesh": ["Base"]})).unwrap_err().to_string();
        assert!(e.contains("keep_history"), "{e}");
        let out = run(&mut s, "file.package", json!({"path": package, "keep_history": false, "as_mesh": ["Base"]}));
        assert_eq!(out["meshes"], json!(["Base"]), "{out}");
        assert_eq!(out["breps"].as_array().unwrap().len(), bodies - 1, "{out}");
        assert_eq!(out["not_included"], json!([]), "{out}");
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": package}));
        assert!(opened.doc.links.is_empty() && opened.doc.params.is_empty(), "no links and no history to drive");
        assert!(opened.model.results.iter().all(|r| r.error.is_none()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A package without history holds the identification colours of the bodies and components in
    /// it only. The colour of a body that a cut used up stays out, so a new body of that name
    /// starts without one, and the features' colours are named as left out.
    #[test]
    fn package_without_history_keeps_only_its_bodies_identification_colors() {
        let dir = folder("package-identification-colors");
        let mut s = Session::default();
        let holder = run(&mut s, "component.create", json!({"name":"Holder"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Plate"}));
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[10,10,5],"operation":"new","body_name":"Tool"}));
        run(&mut s, "appearance.identification_color", json!({"body":"Tool","color":"#00ff00"}));
        let cut = run(&mut s, "solid.combine", json!({"target":"Plate","tools":["Tool"],"operation":"cut"}))["feature"].as_u64().unwrap();
        for mark in [
            json!({"feature":cut,"color":"#ff0000"}),
            json!({"body":"Plate","color":"#808080"}),
            json!({"component":holder,"color":"#ffaa00","uniform":true}),
            json!({"component":0,"color":"#0000ff"}),
        ] {
            run(&mut s, "appearance.identification_color", mark);
        }
        let marked = s.doc.identification.clone();
        let package = dir.join("flat.sc");
        let out = run(&mut s, "file.package", json!({"path": package, "keep_history": false}));
        assert!(out["left_out"].as_array().unwrap().contains(&json!("the identification colours of 1 feature")), "{out}");
        assert_eq!(s.doc.identification, marked, "the open design keeps its own");

        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": package}));
        let marks = &opened.doc.identification;
        assert_eq!(marks.bodies.iter().map(|(body, tint)| (body.as_str(), tint.color)).collect::<Vec<_>>(), [("Plate", [128; 3])]);
        assert!(marks.features.is_empty());
        assert_eq!(marks.assemblies, BTreeMap::from([(holder, true)]));
        assert_eq!(marks.root.unwrap().color, [0, 0, 255]);
        run(&mut opened, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[70,0,0],"operation":"new","body_name":"Tool"}));
        assert!(opened.model.state().body("Tool").is_some());
        assert!(opened.doc.identification_body("Tool").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn package_keeps_a_missing_linked_design_as_its_bodies_and_names_it() {
        let dir = folder("package-missing");
        let mut s = linked_assembly(&dir);
        std::fs::remove_file(dir.join("inner.sc")).unwrap();
        let before = shapes(&s);
        let package = dir.join("package.sc");
        let out = run(&mut s, "file.package", json!({"path": package}));
        let missing = out["not_included"].as_array().unwrap();
        assert_eq!(missing.len(), 1, "{out}");
        assert!(missing[0].as_str().unwrap().contains("inner.sc"), "{out}");
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": package}));
        assert!(opened.doc.links.is_empty());
        assert_eq!(shapes(&opened), before, "the missing design's bodies are kept as the link last read them");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An import whose check healed a part after it had shown is here as its check healed it:
    /// the new design takes the heal, so it builds the bodies this design has, and the link
    /// brings in the part healed rather than as the file reads.
    #[test]
    fn extract_takes_the_parts_its_imports_checks_healed() {
        let dir = folder("healed");
        let step = dir.join("block.step");
        let mut made = Session::default();
        run(&mut made, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut made, "file.export", json!({"path": step}));
        let mut s = Session::default();
        let out = run(&mut s, "file.insert_step", json!({"path": step, "link": false}));
        let (block, import) = (out["component"].as_u64().unwrap(), out["feature"].as_u64().unwrap());
        assert_eq!(volumes(&s).into_values().collect::<Vec<_>>(), [1_000_000], "the part as read");
        // The import's check ends healing the part: here into a smaller block, to tell them apart
        let healed = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(3.0, 3.0, 3.0)).unwrap();
        let faces = healed.face_count();
        let issue = solidcraft_kernel::ImportIssue {
            kind: solidcraft_kernel::IssueKind::Repaired,
            item: Some(1),
            part: String::new(),
            paths: Vec::new(),
            faces: 0,
            times: 1,
            detail: "healed SMLib's check failures".into(),
        };
        let checks = solidcraft_kernel::ImportChecks::ended_for_tests(
            vec![issue],
            vec![solidcraft_kernel::HealedBody { index: 0, body: healed, face_origin: vec![0; faces], face_source: (0..faces).collect() }],
        );
        let r = s.model.results.iter_mut().find(|r| r.id == import).unwrap();
        r.import_report = Some(std::sync::Arc::new(solidcraft_kernel::ImportReport {
            parts: 1,
            solids: 1,
            issues: Vec::new(),
            single_root: true,
            split_edges: 0,
            checks,
        }));
        assert!(s.settle_import_checks(), "the heal is taken");
        assert_eq!(volumes(&s).into_values().collect::<Vec<_>>(), [27_000], "the part healed");

        let file = dir.join("block.sc");
        let out = run(&mut s, "component.extract", json!({"component": block, "path": file}));
        assert_eq!(out["warnings"], json!([]), "{out}");
        assert!(s.doc.links.contains_key(&block));
        assert_eq!(volumes(&s).into_values().collect::<Vec<_>>(), [27_000], "the link brings in the part healed");
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn numbered_body_names_and_sketches_on_their_faces_survive_extraction() {
        let dir = folder("numbered");
        let mut s = Session::default();
        // The box's body is Body1, so the cylinder's is numbered Body2 here
        run(&mut s, "component.create", json!({"name": "box"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let cylinder = run(&mut s, "component.create", json!({"name": "cylinder"}));
        let occurrence = cylinder["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [50, 0, 0]}));
        assert!(s.model.state().body("Body2").is_some());
        run(&mut s, "sketch.create", json!({"plane": {"face": [50, 0, 10], "path": [occurrence]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2}));
        run(&mut s, "sketch.finish", json!({}));
        // The circle is off the face, so Body2 is the cylinder and a separate boss
        run(&mut s, "solid.extrude", json!({"distance": 3, "operation": "join"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let vol = volumes(&s);
        let out = run(&mut s, "component.extract", json!({"component": "cylinder", "path": dir.join("cylinder.solidcraft")}));
        assert_eq!(out["bodies"], json!(["Body2"]), "{out}");
        let linked = volumes(&s);
        assert_eq!(linked.keys().collect::<Vec<_>>(), ["Body1", "Body2", "Body2 (2)"]);
        assert!((linked["Body2"] + linked["Body2 (2)"] - vol["Body2"]).abs() < 100, "{linked:?} {vol:?}");
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": dir.join("cylinder.solidcraft")}));
        assert!(part.model.results.iter().all(|r| r.error.is_none()));
        assert_eq!(volumes(&part).get("Body2"), vol.get("Body2"));
        // A new body in the extracted design is numbered on from there
        run(&mut part, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
        assert!(part.model.state().bodies.iter().all(|b| b.name != "Body2" || b.feature != part.doc.features.last().unwrap().id));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A planar face of `body` with outward normal `n`, as a command picks it.
    fn end_pick(s: &Session, body: &str, at: [f64; 3], n: [f64; 3]) -> Value {
        let state = s.model.state();
        let b = state.body(body).unwrap();
        let n = cad_values::Vec3::new(n[0], n[1], n[2]);
        let at_v = cad_values::Vec3::new(at[0], at[1], at[2]);
        let index = (0..b.body.face_count())
            .find(|i| b.body.planar_face(*i).is_some_and(|p| p.normal().dot(n) > 0.999 && (p.origin - at_v).dot(n).abs() < 1e-6))
            .unwrap();
        json!({"body": body, "index": index, "face": at})
    }

    /// A component `Part` with a 500 mm tube `Tube` along x, active.
    fn tube_part() -> Session {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part"}));
        tube_on(&mut s, "Tube", [[0, 0], [500, 0]]);
        s
    }

    fn tube_on(s: &mut Session, name: &str, line: [[i32; 2]; 2]) {
        run(s, "sketch.create", json!({"plane": "XY", "name": format!("{name} path")}));
        run(s, "sketch.line", json!({"points": line}));
        run(s, "sketch.finish", json!({}));
        let sketch = format!("{name} path");
        run(s, "frame.member", json!({"sketch": sketch, "profile": {"size": "SHS 100x100x5"}, "body_name": name}));
    }

    /// Extract `Part` of `s`: its bodies are the same in the design it was in, which is returned, and
    /// in its own.
    fn extracts_unchanged(mut s: Session, what: &str, bodies: usize) -> Session {
        let dir = folder(&format!("frame-part-{}", what.replace(' ', "-")));
        run(&mut s, "component.activate", json!({"component": 0}));
        let before = (volumes(&s), shapes(&s));
        assert_eq!(before.0.len(), bodies, "{what}: {before:?}");
        let file = dir.join("part.solidcraft");
        run(&mut s, "component.extract", json!({"component": "Part", "path": file}));
        assert_eq!((volumes(&s), shapes(&s)), before, "{what}: linked");
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": file}));
        assert!(part.model.results.iter().all(|r| r.error.is_none()), "{what}");
        assert_eq!((volumes(&part), shapes(&part)), before, "{what}: extracted");
        let _ = std::fs::remove_dir_all(&dir);
        s
    }

    /// An end plate or cap on a tube of the extracted component goes with it (#43330).
    #[test]
    fn end_plates_and_caps_go_with_their_component() {
        for (command, extra) in [
            ("frame.end_plate", json!({"direction": "outward"})),
            ("frame.end_plate", json!({"direction": "inward"})),
            ("frame.end_cap", json!({"thickness": 6})),
        ] {
            let mut s = tube_part();
            let mut p = extra;
            p["faces"] = json!([end_pick(&s, "Tube", [0.0, 47.5, 0.0], [-1.0, 0.0, 0.0])]);
            run(&mut s, command, p);
            extracts_unchanged(s, command, 2);
        }
    }

    /// So do a mirror across a face of the component and a revolve that ends in one.
    #[test]
    fn a_mirror_and_a_revolve_to_a_face_go_with_their_component() {
        let block = |s: &mut Session| {
            run(s, "component.create", json!({"name": "Part"}));
            run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        };
        let mut s = Session::default();
        block(&mut s);
        let side = end_pick(&s, "Block", [40.0, 15.0, 5.0], [1.0, 0.0, 0.0]);
        run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": side}));
        extracts_unchanged(s, "mirror", 2);

        // A ring's quarter, turned about z from the xz plane to the fence's far side.
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, -2], "length": 2, "width": 12, "height": 4, "body_name": "Fence"}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Ring"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [8, 4]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Ring", "axis": "Z", "operation": "new", "to": {"face": [0, 11, 0]}, "body_name": "Bend"}));
        extracts_unchanged(s, "revolve to a face", 2);
    }

    /// A body built in one component and moved into another takes the features on its own faces
    /// along when that one is extracted (#45154).
    #[test]
    fn a_body_moved_in_goes_with_the_features_on_its_own_faces() {
        let circle = |s: &mut Session, plane: Value| {
            run(s, "sketch.create", json!({"plane": plane, "name": "Circle"}));
            run(s, "sketch.circle.center", json!({"center": [10, 10], "radius": 5}));
            run(s, "sketch.finish", json!({}));
        };
        let boss = |s: &mut Session| {
            circle(s, json!({"face": [20, 15, 10]}));
            run(s, "solid.extrude", json!({"sketch": "Circle", "distance": 4, "operation": "join"}));
        };
        let mirror = |s: &mut Session| drop(run(s, "solid.mirror", json!({"bodies": ["Plate"], "plane": {"face": [40, 15, 5]}})));
        let emboss = |s: &mut Session| {
            circle(s, json!("XY"));
            run(s, "solid.emboss", json!({"sketch": "Circle", "face": [20, 15, 10], "depth": 1}));
        };
        // A ring's quarter, turned about z from the xz plane to the plate's near end.
        let turn = |s: &mut Session| {
            run(s, "sketch.create", json!({"plane": "XZ", "name": "Ring"}));
            run(s, "sketch.rectangle.two_point", json!({"p0": [50, 0], "p1": [55, 4]}));
            run(s, "sketch.finish", json!({}));
            let to = json!({"face": [0, 15, 5]});
            run(s, "solid.revolve", json!({"sketch": "Ring", "axis": "Z", "operation": "new", "to": to, "body_name": "Bend"}));
        };
        // Drawn below the plate, from the outline of its top.
        let outline = |s: &mut Session| {
            run(s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
            run(s, "sketch.project", json!({"refs": [{"face": [20, 15, 10]}]}));
            run(s, "sketch.finish", json!({}));
            run(s, "solid.extrude", json!({"sketch": "Outline", "distance": -3, "operation": "join"}));
        };
        let mirror_from_the_top = |s: &mut Session| {
            run(s, "component.activate", json!({"component": 0}));
            mirror(s);
        };
        // Each with its bodies, and the sketches that stay: the ones that read no body.
        type Kind<'a> = (&'a str, &'a dyn Fn(&mut Session), usize, &'a [&'a str]);
        let kinds: [Kind; 6] = [
            ("boss", &boss, 1, &[]),
            ("mirror", &mirror, 2, &[]),
            ("mirror from the top", &mirror_from_the_top, 2, &[]),
            ("emboss", &emboss, 1, &["Circle"]),
            ("turn", &turn, 2, &["Ring"]),
            ("outline", &outline, 1, &[]),
        ];
        for (kind, build, bodies, stays) in kinds {
            for nested in [false, true] {
                let mut s = Session::default();
                if nested {
                    run(&mut s, "component.create", json!({"name": "Bench"}));
                }
                run(&mut s, "component.create", json!({"name": "Maker"}));
                run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
                build(&mut s);
                run(&mut s, "component.activate", json!({"component": 0}));
                run(&mut s, "component.create", json!({"name": "Part", "activate": false}));
                let names: Vec<String> = volumes(&s).into_keys().collect();
                run(&mut s, "component.move_bodies", json!({"bodies": names, "component": "Part"}));
                let s = extracts_unchanged(s, &format!("moved in {kind} {nested}"), bodies);
                let sketches = s.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. }));
                assert_eq!(sketches.map(|f| f.name.as_str()).collect::<Vec<_>>(), stays, "{kind} {nested}");
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{kind} {nested}");
            }
        }
    }

    /// A sketch on the moved body's face that also shapes a body staying behind can't leave, so the
    /// extraction is refused by its name and the design stays as it was.
    #[test]
    fn a_moved_bodys_sketch_that_a_staying_body_uses_is_refused_by_name() {
        let dir = folder("shared-face-sketch");
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Maker"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 10]}, "name": "Circle"}));
        run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Circle", "distance": 4, "operation": "join"}));
        run(&mut s, "solid.extrude", json!({"sketch": "Circle", "distance": 20, "operation": "new", "body_name": "Peg"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": "Part", "activate": false}));
        run(&mut s, "component.move_bodies", json!({"bodies": ["Plate"], "component": "Part"}));
        let before = s.doc.clone();
        let file = dir.join("part.sc");
        let err = s.execute("component.extract", &json!({"component": "Part", "path": file})).unwrap_err().to_string();
        assert!(err.contains("Circle") && err.contains("on the history of Part"), "{err}");
        assert!(s.doc == before && !file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A picture that stays and follows a sketch of the moved body keeps that sketch here. One that
    /// projects the body's outline keeps its last shape, so the picture stays in its place. One on a
    /// face can't stand without the body, so the extraction is refused by the sketch's name.
    #[test]
    fn a_picture_that_follows_a_moved_bodys_sketch_keeps_its_place_or_is_refused() {
        for on_face in [false, true] {
            let dir = folder(&format!("picture-follows-sketch-{on_face}"));
            let picture = dir.join("dot.png");
            image::RgbImage::from_pixel(4, 4, image::Rgb([200, 0, 0])).save(&picture).unwrap();
            let mut s = Session::default();
            run(&mut s, "component.create", json!({"name": "Maker"}));
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
            let plane = if on_face { json!({"face": [20, 15, 10]}) } else { json!("XY") };
            let sketch = run(&mut s, "sketch.create", json!({"plane": plane, "name": "Pad"}))["sketch"].clone();
            let (left, right) = if on_face {
                let corners = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}))["corners"].clone();
                (corners["bottom_left"].clone(), corners["bottom_right"].clone())
            } else {
                let points = run(&mut s, "sketch.project", json!({"refs": [{"body": "Plate"}]}))["links"][0]["points"].clone();
                (points[0].clone(), points[1].clone())
            };
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Pad", "distance": if on_face { 4 } else { -3 }, "operation": "join"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "canvas.insert", json!({"path": picture, "plane": "XZ", "width": 3, "name": "Label"}));
            let anchor = json!({"sketch": sketch, "bottom_left": left, "bottom_right": right});
            run(&mut s, "canvas.edit", json!({"canvas": "Label", "anchor": anchor}));
            run(&mut s, "component.create", json!({"name": "Part", "activate": false}));
            run(&mut s, "component.move_bodies", json!({"bodies": ["Plate"], "component": "Part"}));
            // By the sketch itself: its own place would answer for a sketch that is gone.
            let place = |s: &Session| {
                let label = &s.doc.canvases[0];
                s.doc.canvas_anchor_corners(label, label.anchor.as_ref().unwrap(), &s.model.state()).unwrap()
            };
            let (doc, before) = (s.doc.clone(), place(&s));
            let file = dir.join("part.sc");
            let extract = json!({"component": "Part", "path": file});
            if on_face {
                let err = s.execute("component.extract", &extract).unwrap_err().to_string();
                assert!(err.contains("Pad depends on the history of Part"), "{err}");
                assert!(s.doc == doc && !file.exists());
                // Placed by itself, it is no hindrance.
                run(&mut s, "canvas.edit", json!({"canvas": "Label", "anchor": null}));
                run(&mut s, "component.extract", extract);
            } else {
                run(&mut s, "component.extract", extract);
                let after = place(&s);
                assert!(before.iter().zip(&after).all(|(a, b)| (*a - *b).length() < 1e-9), "{before:?} {after:?}");
            }
            assert!(file.exists());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A picture on a face of the component is on that face in the new design.
    #[test]
    fn a_canvas_on_a_face_goes_with_its_component() {
        let dir = folder("canvas-on-a-face");
        let picture = dir.join("dot.png");
        image::RgbImage::from_pixel(4, 4, image::Rgb([200, 0, 0])).save(&picture).unwrap();
        let mut s = tube_part();
        let face = end_pick(&s, "Tube", [250.0, 0.0, 50.0], [0.0, 0.0, 1.0]);
        run(&mut s, "canvas.insert", json!({"path": picture, "plane": face, "width": 8}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let file = dir.join("part.solidcraft");
        run(&mut s, "component.extract", json!({"component": "Part", "path": file}));
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": file}));
        let canvas = &part.doc.canvases[0];
        let anchor = crate::cmd::sketch::face::anchor(&canvas.plane).unwrap();
        assert_eq!((anchor.component, anchor.path.len(), anchor.author_path.len()), (0, 0, 0), "{anchor:?}");
        let plane = part.doc.canvas_plane_local(&BTreeMap::new(), canvas, &part.model.state()).unwrap();
        assert!((plane.origin.z - 50.0).abs() < 1e-6 && plane.normal().z > 0.999, "{plane:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A picture on a face that does not go with its component, one of another component or of
    /// another placement of its own, keeps its place on a fixed plane.
    #[test]
    fn a_canvas_on_an_outside_face_keeps_its_place() {
        let keeps = |mut s: Session, what: &str, occurrence: u64, top: f64| {
            let dir = folder(&format!("canvas-on-{what}"));
            let picture = dir.join("dot.png");
            image::RgbImage::from_pixel(4, 4, image::Rgb([200, 0, 0])).save(&picture).unwrap();
            let owner = s.active_component;
            let face = json!({"face": [250.0, 0.0, top], "path": [occurrence]});
            run(&mut s, "canvas.insert", json!({"path": picture, "plane": face, "width": 8}));
            assert_eq!(s.doc.canvases[0].component, owner, "{what}");
            let corners = |s: &Session| {
                let canvas = &s.doc.canvases[0];
                canvas.world_corners(&s.doc.canvas_plane_local(&s.doc.param_values().0, canvas, &s.model.state()).unwrap())
            };
            let before = corners(&s);
            run(&mut s, "component.activate", json!({"component": 0}));
            let file = dir.join("part.solidcraft");
            run(&mut s, "component.extract", json!({"component": owner, "path": file}));
            let mut part = Session::default();
            run(&mut part, "doc.open", json!({"path": file}));
            assert_eq!(part.doc.canvases[0].component, 0, "{what}");
            let after = corners(&part);
            assert!(before.iter().zip(&after).all(|(a, b)| (*a - *b).length() < 1e-9), "{what}: {before:?} {after:?}");
            let _ = std::fs::remove_dir_all(&dir);
        };
        let mut s = tube_part();
        let tube = s.doc.occurrences[0].id;
        run(&mut s, "component.activate", json!({"component": 0}));
        let label = run(&mut s, "component.create", json!({"name": "Label"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"corner": [0, 200, 0], "length": 10, "width": 10, "height": 10, "body_name": "Tag"}));
        let placed = s.doc.occurrences.iter().find(|o| o.component == label).unwrap().id;
        run(&mut s, "occurrence.move", json!({"occurrence": placed, "translate": [0, 0, 100]}));
        keeps(s, "another component", tube, 50.0);

        let mut s = tube_part();
        let second = run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 0, 300]}))["occurrence"].as_u64().unwrap();
        keeps(s, "another placement", second, 350.0);
    }

    /// The corners of each picture of the design in the world, by its name; one with no place to
    /// be drawn at has none.
    fn picture_corners(s: &Session) -> BTreeMap<String, Option<[Vec3; 4]>> {
        let (values, state) = (s.doc.param_values().0, s.model.state());
        s.doc.canvases.iter().map(|c| (c.name.clone(), s.doc.canvas_corners(&values, c, &state).ok())).collect()
    }

    /// The pictures of the design are the ones in `was`, each where it was.
    fn pictures_in_place(s: &Session, was: &BTreeMap<String, Option<[Vec3; 4]>>, when: &str) {
        same_corners(&picture_corners(s), was, when);
    }

    fn same_corners(now: &BTreeMap<String, Option<[Vec3; 4]>>, was: &BTreeMap<String, Option<[Vec3; 4]>>, when: &str) {
        assert_eq!(now.keys().collect::<Vec<_>>(), was.keys().collect::<Vec<_>>(), "{when}");
        for (name, was) in was {
            let (was, now) = (was.unwrap(), now[name].unwrap_or_else(|| panic!("{when}: {name} has no place")));
            assert!(was.iter().zip(&now).all(|(a, b)| (*a - *b).length() < 1e-6), "{when}: {name}: {was:?} {now:?}");
        }
    }

    /// The canvases and decals of an extracted component stay in the assembly, where and as they
    /// were, and Update Links follows them from then on.
    #[test]
    fn an_extracted_components_pictures_stay_in_the_assembly() {
        for (command, extra) in
            [("component.extract", json!({})), ("component.extract", json!({"structure": true})), ("component.save_part", json!({}))]
        {
            let what = format!("{command} {extra}");
            let dir = folder("pictures-stay");
            let picture = dir.join("dot.png");
            image::RgbImage::from_pixel(4, 4, image::Rgb([200, 0, 0])).save(&picture).unwrap();
            let mut s = Session::default();
            let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
            run(&mut s, "canvas.insert", json!({"path": picture, "plane": "XZ", "width": 40, "name": "Free"}));
            run(&mut s, "canvas.insert", json!({"path": picture, "plane": {"face": [20, 15, 10]}, "width": 20, "name": "Top"}));
            run(&mut s, "canvas.decal", json!({"path": picture, "face": [20, 0, 5], "width": 8, "name": "Side"}));
            run(&mut s, "canvas.edit", json!({"canvas": "Free", "visible": false, "locked": true}));
            run(&mut s, "component.create", json!({"name": "Knob"}));
            run(&mut s, "solid.box", json!({"corner": [0, 0, 20], "length": 10, "width": 10, "height": 5, "body_name": "Knob"}));
            run(&mut s, "canvas.decal", json!({"path": picture, "face": [5, 5, 25], "width": 6, "name": "On the knob"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": [100, 0, 0]}));
            let was = picture_corners(&s);
            assert_eq!(was.len(), 4, "{what}");

            let file = dir.join("part.sc");
            let mut p = extra.clone();
            p["component"] = json!("Part");
            p["path"] = json!(file);
            let reply = run(&mut s, command, p);
            assert!(!reply["warnings"].to_string().contains("image"), "{what}: {reply}");
            pictures_in_place(&s, &was, &what);
            let find = |s: &Session, name: &str| s.doc.canvases.iter().find(|c| c.name == name).cloned().unwrap();
            assert!(!find(&s, "Free").visible && find(&s, "Free").locked && find(&s, "Top").visible, "{what}");
            assert!(find(&s, "Top").on_face() && find(&s, "Side").on_face() && find(&s, "On the knob").on_face(), "{what}");
            run(&mut s, "component.update_links", json!({}));
            pictures_in_place(&s, &was, &format!("{what}: links updated"));

            // The part file loses one picture and gains another: so does the assembly.
            let mut own = Session::default();
            run(&mut own, "doc.open", json!({"path": file}));
            run(&mut own, "canvas.delete", json!({"canvas": "Side"}));
            run(&mut own, "canvas.insert", json!({"path": picture, "plane": "XY", "width": 12, "name": "New"}));
            run(&mut own, "file.save", json!({"path": file}));
            run(&mut s, "component.update_links", json!({}));
            let mut now = picture_corners(&s);
            assert!(now.remove("New").is_some_and(|corners| corners.is_some()), "{what}");
            let mut kept = was.clone();
            kept.remove("Side");
            same_corners(&now, &kept, &format!("{what}: the part file changed"));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A picture that is not the extracted component's but lies on one of its faces keeps its
    /// place, and follows the placement it is on where it can: never another one, though that has
    /// the same face in the same plane.
    #[test]
    fn a_picture_on_a_face_of_the_extracted_component_stays() {
        for structure in [false, true] {
            let dir = folder("picture-on-extracted-face");
            let picture = dir.join("dot.png");
            image::RgbImage::from_pixel(4, 4, image::Rgb([200, 0, 0])).save(&picture).unwrap();
            let mut s = Session::default();
            let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            let copy = json!({"component": "Part", "translate": [100, 0, 0]});
            let second = run(&mut s, "occurrence.copy", copy)["occurrence"].as_u64().unwrap();
            let on = |at: [f64; 3], occurrence: u64| json!({"face": at, "path": [occurrence]});
            run(&mut s, "canvas.insert", json!({"path": picture, "plane": on([20.0, 15.0, 10.0], part), "width": 8, "name": "First's"}));
            run(&mut s, "canvas.insert", json!({"path": picture, "plane": on([120.0, 15.0, 10.0], second), "width": 8, "name": "Second's"}));
            let cover = run(&mut s, "component.create", json!({"name": "Cover"}))["occurrence"].as_u64().unwrap();
            run(&mut s, "occurrence.move", json!({"occurrence": cover, "translate": [0, 0, 50]}));
            run(&mut s, "canvas.insert", json!({"path": picture, "plane": on([20.0, 15.0, 10.0], part), "width": 8, "name": "Cover's"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            let was = picture_corners(&s);
            assert_eq!(was.len(), 3);

            let file = dir.join("part.sc");
            run(&mut s, "component.extract", json!({"component": "Part", "path": file, "structure": structure}));
            pictures_in_place(&s, &was, "extracted");
            assert!(s.doc.canvases.iter().any(|c| c.name == "First's" && c.on_face()));
            run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": [0, 0, 30]}));
            let mut moved = was.clone();
            for corner in moved.get_mut("First's").unwrap().iter_mut().flatten() {
                corner.z += 30.0;
            }
            pictures_in_place(&s, &moved, "the first placement moved");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// So does one on a component that Replace with Link makes a placement of a linked file.
    #[test]
    fn a_picture_on_a_face_of_a_replaced_component_stays() {
        let dir = folder("picture-on-replaced-face");
        let picture = dir.join("dot.png");
        image::RgbImage::from_pixel(4, 4, image::Rgb([200, 0, 0])).save(&picture).unwrap();
        let file = dir.join("plate.sc");
        let block = json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"});
        let mut own = Session::default();
        run(&mut own, "solid.box", block.clone());
        run(&mut own, "file.save", json!({"path": file}));
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Plate"}));
        run(&mut s, "solid.box", block);
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "canvas.insert", json!({"path": picture, "plane": {"face": [20, 15, 10]}, "width": 8, "name": "Label"}));
        let was = picture_corners(&s);
        run(&mut s, "component.replace_with_link", json!({"component": "Plate", "path": file}));
        pictures_in_place(&s, &was, "replaced");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An end plate on a tube that stays outside the extracted component is refused by name.
    #[test]
    fn an_end_plate_on_an_outside_tube_is_refused_by_name() {
        let dir = folder("outside-end-plate");
        let mut s = tube_part();
        run(&mut s, "component.activate", json!({"component": 0}));
        let outer = run(&mut s, "component.create", json!({"name": "Plates"}))["component"].as_u64().unwrap();
        let mut end = end_pick(&s, "Tube", [0.0, 47.5, 0.0], [-1.0, 0.0, 0.0]);
        end["path"] = json!([s.doc.occurrences.iter().find(|o| o.component != outer).unwrap().id]);
        run(&mut s, "frame.end_plate", json!({"faces": [end], "direction": "outward"}));
        let err = s.execute("component.extract", &json!({"component": "Plates", "path": dir.join("plates.solidcraft")})).unwrap_err().to_string();
        assert!(err.contains("sits on Tube") && err.contains("stays outside Plates"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// So do the other frame parts attached to a face: a gusset, a joint plate, and a trim to one.
    #[test]
    fn gussets_joint_plates_and_trims_go_with_their_component() {
        let post = json!({"corner": [200, -50, 50], "length": 40, "width": 100, "height": 200, "body_name": "Post"});
        let mut s = tube_part();
        run(&mut s, "solid.box", post);
        let supports =
            json!([end_pick(&s, "Post", [200.0, 0.0, 150.0], [-1.0, 0.0, 0.0]), end_pick(&s, "Tube", [150.0, 0.0, 50.0], [0.0, 0.0, 1.0])]);
        run(&mut s, "frame.gusset", json!({"supports": supports, "leg1": 80, "leg2": 100, "thickness": 6}));
        extracts_unchanged(s, "gusset", 3);

        let mut s = tube_part();
        tube_on(&mut s, "Web", [[250, 0], [250, 300]]);
        let face = end_pick(&s, "Tube", [250.0, 0.0, 50.0], [0.0, 0.0, 1.0]);
        let joints = json!([{"face": face, "members": [{"body": "Tube"}, {"body": "Web"}]}]);
        run(&mut s, "frame.joint_plate", json!({"joints": joints, "reach": 150, "thickness": 10}));
        extracts_unchanged(s, "joint plate", 3);

        let mut s = tube_part();
        run(&mut s, "solid.box", json!({"corner": [600, -50, -50], "length": 40, "width": 100, "height": 100, "body_name": "Wall"}));
        let wall = end_pick(&s, "Wall", [600.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
        run(&mut s, "frame.trim", json!({"members": ["Tube"], "to": {"plane": wall}, "end": "end"}));
        extracts_unchanged(s, "trim", 2);
    }

    #[test]
    fn an_extracted_component_with_a_body_changed_from_outside_is_refused() {
        let dir = folder("outside");
        let (mut s, _, _) = assembly();
        let file = dir.join("plate.solidcraft");
        // A cut owned by the design root that takes a piece out of Plate's body
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 50, "base": [110, 10, -5], "operation": "cut", "targets": ["PlateBody"]}));
        let before = serde_json::to_value(&*s.doc).unwrap();
        let err = s.execute("component.extract", &json!({"component": "Plate", "path": file})).unwrap_err().to_string();
        assert!(err.contains("PlateBody") || err.contains("depend"), "{err}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_body_built_outside_and_moved_in_goes_with_its_history() {
        // #12142: a part modelled in context, then moved into its component
        let dir = folder("moved-in");
        let mut s = Session::default();
        let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Own"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 8, "height": 4, "corner": [30, 0, 0], "body_name": "Block"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-30, 0, 0], "body_name": "Stays"}));
        run(&mut s, "component.move_bodies", json!({"bodies": ["Block"], "component": plate}));
        let vol = volumes(&s);
        let file = dir.join("plate.solidcraft");
        let out = run(&mut s, "component.extract", json!({"component": "Plate", "path": file}));
        assert_eq!(out["bodies"], json!(["Block", "Own"]), "{out}");
        assert_eq!(volumes(&s), vol);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": file}));
        assert!(part.model.results.iter().all(|r| r.error.is_none()));
        assert_eq!(volumes(&part).keys().collect::<Vec<_>>(), ["Block", "Own"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Holder, with bodies Kept and Spare, and RemoveSpare at the design's root removing Spare.
    fn holder_with_a_spare() -> Session {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Holder"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Kept"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "operation": "new", "body_name": "Spare"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "solid.remove", json!({"bodies": ["Spare"], "name": "RemoveSpare"}));
        s
    }

    /// A body a feature outside the component uses up (a reference body removed later) is one its
    /// design builds on its own and this design has not: the new design keeps it, and the feature
    /// here takes it from the link.
    #[test]
    fn extract_keeps_a_body_a_feature_outside_uses_up() {
        let dir = folder("used-up");
        let file = dir.join("holder.sc");
        let mut s = holder_with_a_spare();
        let world = shapes(&s);
        let out = run(&mut s, "component.extract", json!({"component": "Holder", "path": file}));
        assert_eq!(out["warnings"], json!([]), "{out}");
        assert_eq!(out["bodies"], json!(["Kept"]), "{out}");
        assert_eq!(shapes(&s), world, "the design looks as it did");
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let holder = s.doc.components.iter().find(|c| c.name == "Holder").map(|c| c.id).unwrap();
        let link = s.doc.links[&holder].feature;
        let at = |id: u64| s.doc.features.iter().position(|f| f.id == id).unwrap();
        let remove = s.doc.features.iter().find(|f| f.name == "RemoveSpare").map(|f| f.id).unwrap();
        assert!(at(link) < at(remove), "the link comes before what uses its Spare up");
        let mut linked: Vec<String> =
            s.model.result(link).unwrap().state.bodies.iter().filter(|b| b.feature == link).map(|b| b.name.clone()).collect();
        linked.sort_unstable();
        assert_eq!(linked, ["Kept", "Spare"]);
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": file}));
        assert!(part.model.results.iter().all(|r| r.error.is_none()));
        assert_eq!(volumes(&part).keys().collect::<Vec<_>>(), ["Kept", "Spare"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_keeps_the_material_of_a_removed_body_whose_name_was_reused() {
        let dir = folder("used-up-name");
        let file = dir.join("holder.sc");
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Spare"}));
        run(&mut s, "solid.remove", json!({"bodies":["Spare"]}));
        run(&mut s, "component.create", json!({"name":"Holder"}));
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Kept"}));
        run(&mut s, "solid.box", json!({"corner":[20,0,0],"length":5,"width":5,"height":5,"operation":"new","body_name":"Spare"}));
        run(&mut s, "material.assign", json!({"bodies":["Spare"],"material":"Aluminum"}));
        run(&mut s, "component.activate", json!({"component":0}));
        run(&mut s, "solid.remove", json!({"bodies":["Spare"]}));
        let before = shapes(&s);
        let out = run(&mut s, "component.extract", json!({"component":"Holder","path":file}));
        assert_eq!(out["warnings"], json!([]));
        assert_eq!(shapes(&s), before);
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path":file}));
        assert_eq!(volumes(&part).get("Spare"), Some(&125_000), "the second box is 5 mm on each side");
        assert_eq!(part.doc.materials.get("Spare").map(String::as_str), Some("Aluminum"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn extract_leaves_a_later_body_with_the_same_name_in_the_assembly() {
        let dir = folder("used-up-replaced");
        let file = dir.join("holder.sc");
        let mut s = holder_with_a_spare();
        run(&mut s, "solid.box", json!({"corner":[40,0,0],"length":2,"width":2,"height":2,"operation":"new","body_name":"Spare"}));
        run(&mut s, "material.assign", json!({"bodies":["Spare"],"material":"Steel"}));
        run(&mut s, "appearance.assign", json!({"components":["Holder"],"color":"#123456"}));
        run(&mut s, "appearance.assign", json!({"bodies":["Spare"],"color":"#fedcba"}));
        let before = shapes(&s);
        let out = run(&mut s, "component.extract", json!({"component":"Holder","path":file}));
        assert_eq!(out["warnings"], json!([]));
        assert_eq!(shapes(&s), before);
        assert_eq!(volumes(&s).get("Spare"), Some(&8_000));
        assert_eq!(s.doc.body_material("Spare"), "Steel");
        assert_eq!(s.doc.appearances.bodies["Spare"].color, [254, 220, 186]);
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path":file}));
        assert_eq!(volumes(&part).get("Spare"), Some(&125_000));
        assert_eq!(part.doc.body_material("Spare"), solidcraft_doc::DEFAULT_MATERIAL);
        assert_eq!(part.doc.appearances.bodies["Spare"].color, [18, 52, 86]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn extract_places_the_link_before_a_cut_that_keeps_the_tool_for_a_later_remove() {
        let dir = folder("read-before-remove");
        let file = dir.join("holder.sc");
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name":"Holder"}));
        run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"body_name":"Spare"}));
        run(&mut s, "component.activate", json!({"component":0}));
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"operation":"new","body_name":"Block"}));
        run(&mut s, "solid.combine", json!({"target":"Block","tools":["Spare"],"operation":"cut","keep_tools":true}));
        run(&mut s, "solid.remove", json!({"bodies":["Spare"]}));
        run(&mut s, "component.activate", json!({"component":"Holder"}));
        run(&mut s, "solid.box", json!({"corner":[30,0,0],"length":2,"width":2,"height":2,"operation":"new","body_name":"Kept"}));
        run(&mut s, "component.activate", json!({"component":0}));
        let before = shapes(&s);
        let out = run(&mut s, "component.extract", json!({"component":"Holder","path":file}));
        assert_eq!(out["warnings"], json!([]));
        assert_eq!(shapes(&s), before);
        assert_eq!(volumes(&s).get("Block"), Some(&875_000));
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path":file}));
        assert_eq!(volumes(&part).get("Spare"), Some(&125_000));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A feature outside that uses up a body of the component before the component's last
    /// feature takes it from the link all the same: the link comes just before that feature.
    #[test]
    fn extract_puts_the_link_before_a_feature_outside_that_uses_up_a_body_of_it() {
        let dir = folder("used-up-early");
        let file = dir.join("holder.sc");
        let mut s = holder_with_a_spare();
        let holder = s.doc.components.iter().find(|c| c.name == "Holder").map(|c| c.id).unwrap();
        run(&mut s, "component.activate", json!({"component": holder}));
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [0, 20, 0], "operation": "new", "body_name": "Late"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let world = shapes(&s);
        let out = run(&mut s, "component.extract", json!({"component": "Holder", "path": file}));
        assert_eq!(out["warnings"], json!([]), "{out}");
        assert_eq!(shapes(&s), world, "the design looks as it did");
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let link = s.doc.links[&holder].feature;
        let at = |id: u64| s.doc.features.iter().position(|f| f.id == id).unwrap();
        let remove = s.doc.features.iter().find(|f| f.name == "RemoveSpare").map(|f| f.id).unwrap();
        assert!(at(link) < at(remove), "the link comes before what uses its Spare up");
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": file}));
        assert_eq!(volumes(&part).keys().collect::<Vec<_>>(), ["Kept", "Late", "Spare"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Coming before such a feature, the link would also come before a feature outside that read
    /// a body of the component as it was then, before the component changed it: refused.
    #[test]
    fn extract_refuses_to_come_before_a_feature_that_read_a_body_as_it_was() {
        let dir = folder("used-up-read");
        let file = dir.join("holder.sc");
        let mut s = holder_with_a_spare();
        run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 5, "corner": [-10, -10, 8], "operation": "new", "body_name": "Lid"}));
        run(&mut s, "solid.combine", json!({"target": "Lid", "tools": ["Kept"], "operation": "cut", "keep_tools": true}));
        let holder = s.doc.components.iter().find(|c| c.name == "Holder").map(|c| c.id).unwrap();
        run(&mut s, "component.activate", json!({"component": holder}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [0, 0, 10], "operation": "new", "body_name": "Grow"}));
        run(&mut s, "solid.combine", json!({"target": "Kept", "tools": ["Grow"], "operation": "join"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let before = serde_json::to_value(&*s.doc).unwrap();
        let err = s.execute("component.extract", &json!({"component": "Holder", "path": file})).unwrap_err().to_string();
        assert!(err.contains("would look different without the history of Holder"), "{err}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_body_built_with_one_that_stays_outside_names_the_feature() {
        let dir = folder("built-with");
        let mut s = Session::default();
        let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["component"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 20], "body_name": "B"}));
        // One cut changes both bodies, and only B goes into Plate
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 2, "height": 50, "base": [5, 5, -5], "operation": "cut", "targets": ["A", "B"], "name": "BothCut"}),
        );
        run(&mut s, "component.move_bodies", json!({"bodies": ["B"], "component": plate}));
        let before = serde_json::to_value(&*s.doc).unwrap();
        let file = dir.join("plate.solidcraft");
        let err = s.execute("component.extract", &json!({"component": "Plate", "path": file})).unwrap_err().to_string();
        assert!(err.contains("BothCut"), "{err}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #25099: a sketch in one component on a face of another component's body reads something
    /// that does not go with the component, so Extract is refused up front and by name. Before,
    /// the command failed late, after the file dialog, with "does not build on its own".
    #[test]
    fn a_sketch_on_another_components_body_is_refused_by_name() {
        let dir = folder("foreign-face");
        let mut s = Session::default();
        let base = run(&mut s, "component.create", json!({"name": "Base"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Body1"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let bracket = run(&mut s, "component.create", json!({"name": "Bracket"}))["component"].as_u64().unwrap();
        run(&mut s, "sketch.create", json!({"plane": {"face": [10, 10, 20], "path": [base]}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10, "operation": "new"}));
        let file = dir.join("bracket.solidcraft");
        let before = serde_json::to_value(&*s.doc).unwrap();
        let err = s.execute("component.extract", &json!({"component": "Bracket", "path": file})).unwrap_err().to_string();
        assert!(err.contains("Sketch1") && err.contains("Body1") && err.contains("Base"), "{err}");
        // The component menu's disabled entry asks the same question (#18623): this is its text.
        assert_eq!(s.extract_refusal(bracket).as_deref(), Some("Sketch1 sits on Body1 of Base, which stays outside Bracket"));
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #30330: a sketch on a construction plane of the design reads something that stays behind,
    /// so Extract is refused up front and by name.
    #[test]
    fn a_sketch_on_an_outside_construction_plane_is_refused_by_name() {
        let dir = folder("outside-plane");
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Ref plane"}));
        let part = run(&mut s, "component.create", json!({"name": "Part A"}))["component"].as_u64().unwrap();
        run(&mut s, "sketch.create", json!({"plane": "Ref plane"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5}));
        assert_eq!(s.extract_refusal(part).as_deref(), Some("Sketch1 is drawn on Ref plane, which stays outside Part A"));
        let file = dir.join("part.solidcraft");
        assert!(s.execute("component.extract", &json!({"component": "Part A", "path": file})).is_err());
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #30330: the same when the sketch's plane is the component's own but built on an outside one.
    #[test]
    fn a_sketch_on_a_plane_built_on_an_outside_plane_is_refused_by_name() {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Ref plane"}));
        let part = run(&mut s, "component.create", json!({"name": "Part A"}))["component"].as_u64().unwrap();
        run(&mut s, "construct.plane.offset", json!({"base": "Ref plane", "offset": 5, "name": "Local"}));
        run(&mut s, "sketch.create", json!({"plane": "Local"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5}));
        assert_eq!(s.extract_refusal(part).as_deref(), Some("Sketch1 is drawn on Ref plane, which stays outside Part A"));
    }

    /// #25099: a sketch on a fixed plane that projects another component's body reads it too, so
    /// Extract is refused by name as well.
    #[test]
    fn a_sketch_that_projects_another_components_body_is_refused_by_name() {
        let dir = folder("foreign-projection");
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Base"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Body1"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": "Bracket"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.project", json!({"refs": [{"edge": [10, 0, 20], "body": "Body1"}]}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10, "operation": "new"}));
        let file = dir.join("bracket.solidcraft");
        let before = serde_json::to_value(&*s.doc).unwrap();
        let err = s.execute("component.extract", &json!({"component": "Bracket", "path": file})).unwrap_err().to_string();
        assert!(err.contains("Sketch1") && err.contains("Body1") && err.contains("Base"), "{err}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn identical_copies_are_found_and_become_placements_of_the_link() {
        let dir = folder("copies");
        let (mut s, plate, other) = assembly();
        let plate_occ = s.doc.occurrence_of(plate).map(|o| o.id).unwrap();
        // A round hole: its volume moves a little through the link's STEP round trip
        run(&mut s, "component.activate", json!({"component": plate}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 5, "height": 40, "base": [120, -5, 6], "axis": "Y", "operation": "cut", "targets": ["PlateBody"]}),
        );
        run(&mut s, "component.activate", json!({"component": 0}));
        let copy = run(&mut s, "component.paste_new", json!({"component": plate, "occurrence": plate_occ, "translate": [0, 80, 0]}));
        let (copy, copy_occ) = (copy["component"].as_u64().unwrap(), copy["occurrence"].as_u64().unwrap());
        // A face joint on the copy, which has to follow it onto the link
        let other_occ = s.doc.occurrence_of(other).map(|o| o.id).unwrap();
        let top = {
            let st = s.model.state();
            let body = st.bodies.iter().find(|b| s.doc.model_body_component(b) == copy && b.name.starts_with("PlateBody")).unwrap();
            let m = solidcraft_kernel::measure(&body.body).unwrap();
            let w = solidcraft_doc::joints::occurrence_world(&s.doc, copy_occ);
            solidcraft_doc::apply_point(&w, Vec3::new((m.bbox.min.x + m.bbox.max.x) / 2.0, (m.bbox.min.y + m.bbox.max.y) / 2.0, m.bbox.max.z))
        };
        run(
            &mut s,
            "joint.create",
            json!({"name": "OnCopy", "type": "rigid", "a": {"occurrence": copy_occ, "face": [top.x, top.y, top.z]}, "b": {"occurrence": other_occ, "point": [0, 0, 0]}, "quiet": true}),
        );
        // A component that only looks alike is no copy
        run(&mut s, "component.create", json!({"name": "Taller"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 13}));
        run(&mut s, "component.activate", json!({"component": 0}));
        // Nothing is grounded, and the solver places the copy's joint chain either way (holding
        // one of its own where the design has it): OnCopy places Other before PinHold goes with
        // Plate's history as it does after, so the swap moves nothing and warns of nothing (#26373).
        let out = run(&mut s, "component.extract", json!({"component": "Plate", "path": dir.join("plate.solidcraft")}));
        assert_eq!(out["copies"], json!([{"component": copy, "name": s.doc.components.iter().find(|c| c.id == copy).unwrap().name}]), "{out}");
        assert_eq!(out["warnings"], json!([]), "{out}");
        assert_eq!(run(&mut s, "component.copies", json!({"component": plate}))["copies"], out["copies"]);
        let shapes_before = shapes(&s);

        #[cfg(unix)]
        {
            // Reopening resolves the existing link's folder; an alias must still reuse it.
            let alias = dir.join("source");
            std::os::unix::fs::symlink(dir.canonicalize().unwrap(), &alias).unwrap();
            let mut reopened = s.scratch();
            let design = dir.join("assembly.sc");
            run(&mut reopened, "file.save", json!({"path": design}));
            run(&mut reopened, "doc.open", json!({"path": design}));
            let replaced = run(&mut reopened, "component.replace_with_link", json!({"component": copy, "path": alias.join("plate.solidcraft")}));
            assert_eq!(replaced["component"], plate);
            assert_eq!(reopened.doc.links.len(), 1);
        }

        let replaced = run(&mut s, "component.replace_with_link", json!({"components": [copy], "with": plate}));
        assert_eq!(replaced["warnings"], json!([]), "{replaced}");
        assert!(s.doc.components.iter().all(|c| c.id != copy));
        assert_eq!(s.doc.occurrences.iter().filter(|o| o.component == plate).count(), 2);
        let placed = s.doc.occurrences.iter().find(|o| o.id == copy_occ).unwrap();
        assert_eq!((placed.component, placed.name.as_str()), (plate, "Plate:2"));
        assert_eq!(shapes(&s), shapes_before);
        let joint = run(&mut s, "joint.inspect", json!({"joint": "OnCopy"}));
        assert_eq!(joint["joints"][0]["a"]["resolves"], true, "{joint}");
        assert_eq!(run(&mut s, "component.copies", json!({"component": plate}))["copies"], json!([]));

        // Not the same: refused, nothing changes
        let before = serde_json::to_value(&*s.doc).unwrap();
        let err = s.execute("component.replace_with_link", &json!({"component": "Taller", "with": plate})).unwrap_err().to_string();
        assert!(err.contains("not the same"), "{err}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `components` list longer than one call reads says how many entries were ignored, and
    /// leaves what they name alone.
    #[test]
    fn components_past_the_limit_are_named_as_ignored() {
        let dir = folder("replace-limit");
        let (mut s, plate, _) = assembly();
        let plate_occ = s.doc.occurrence_of(plate).map(|o| o.id).unwrap();
        let copy = run(&mut s, "component.paste_new", json!({"component": plate, "occurrence": plate_occ, "translate": [0, 80, 0]}));
        let copy = copy["component"].as_u64().unwrap();
        run(&mut s, "component.extract", json!({"component": "Plate", "path": dir.join("plate.solidcraft")}));
        let mut list = vec![json!(copy); 1000];
        list.push(json!("Other"));
        let out = run(&mut s, "component.replace_with_link", json!({"components": list, "with": plate}));
        assert!(s.doc.components.iter().all(|c| c.id != copy) && s.doc.components.iter().any(|c| c.name == "Other"));
        let warning = "only the first 1000 of 1001 `components` were read (ignored: 1)";
        assert!(out["warnings"].as_array().unwrap().contains(&json!(warning)), "{out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #20050: a linked design's mesh bodies are part of what its link brings in, so a component
    /// with only the same solids is no copy of it and can't be replaced by it.
    #[test]
    fn a_component_with_only_the_solids_of_a_link_with_mesh_bodies_is_no_copy() {
        let dir = folder("mesh-copies");
        let (board, stl) = (dir.join("board.solidcraft"), dir.join("Chip.stl"));
        std::fs::write(&stl, super::super::tests::tetra_stl()).unwrap();
        {
            let mut b = Session::default();
            run(&mut b, "solid.box", json!({"length": 10, "width": 20, "height": 2, "body_name": "Board"}));
            run(&mut b, "file.insert_mesh", json!({"path": stl}));
            run(&mut b, "file.save", json!({"path": board}));
        }
        let mut s = Session::default();
        let linked = run(&mut s, "component.insert_design", json!({"path": board}))["component"].as_u64().unwrap();
        run(&mut s, "component.create", json!({"name": "Bare"}));
        // Its own name: a second Board would be renamed here and come out as Board on its own
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 2, "body_name": "Plank"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        assert_eq!(run(&mut s, "component.copies", json!({"component": linked}))["copies"], json!([]));
        let before = serde_json::to_value(&*s.doc).unwrap();
        let err = s.execute("component.replace_with_link", &json!({"component": "Bare", "with": linked})).unwrap_err().to_string();
        assert!(err.contains("not the same"), "{err}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The links of `s` by component name: the file each resolves to, and whether it is there.
    fn link_files(s: &mut Session) -> BTreeMap<String, (String, bool)> {
        let listed = run(s, "component.links", json!({}));
        listed["links"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| (l["name"].as_str().unwrap_or_default().to_string(), (l["file"].as_str().unwrap_or_default().to_string(), l["found"] == true)))
            .collect()
    }

    /// A part file that other assemblies use too: Block, extracted to block.sc, is placed at the
    /// root and inside Holder. Holder goes to a file of its own with Block placed in it as a link
    /// of its own to the same block.sc, and this design keeps Block for its placement at the root.
    /// With history of its own, Block can't be in two designs at once, and Holder is refused.
    #[test]
    fn a_linked_part_placed_inside_and_elsewhere_goes_along_as_a_link_of_its_own() {
        let dir = folder("shared-link");
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Block"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BlockBody"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let holder = run(&mut s, "component.create", json!({"name": "Holder"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 60, "width": 5, "height": 2, "body_name": "Base"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let copy = run(&mut s, "occurrence.copy", json!({"component": "Block", "translate": [30, 0, 0]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "occurrence.reparent", json!({"occurrence": copy, "parent": holder}));
        run(&mut s, "file.save", json!({"path": dir.join("asm.sc")}));
        let block = s.doc.components.iter().find(|c| c.name == "Block").map(|c| c.id).unwrap();

        // Linked to a file of its own, Block goes along
        run(&mut s, "component.extract", json!({"component": "Block", "path": dir.join("block.sc")}));
        {
            let mut edited = s.scratch();
            run(&mut edited, "component.activate", json!({"component":block}));
            run(&mut edited, "solid.box", json!({"name":"LocalBox","length":2,"width":2,"height":2,"corner":[0,30,0],"operation":"new"}));
            run(&mut edited, "component.activate", json!({"component":0}));
            let before = serde_json::to_value(&*edited.doc).unwrap();
            let target = dir.join("edited-holder.sc");
            let err = edited.execute("component.extract", &json!({"component":holder,"path":target})).unwrap_err().to_string();
            assert!(err.contains("Block has local feature LocalBox"), "{err}");
            assert_eq!(serde_json::to_value(&*edited.doc).unwrap(), before);
            assert!(!target.exists());
        }
        let world = shapes(&s);
        let out = run(&mut s, "component.extract", json!({"component": "Holder", "path": dir.join("holder.sc")}));
        assert!(out["notices"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("stay here: Block")), "{out}");
        assert_eq!(out["warnings"], json!([]), "{out}");
        assert_eq!(shapes(&s), world, "the design looks as it did");
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        assert_eq!(s.doc.occurrences.iter().filter(|o| o.component == block).count(), 1, "Block keeps its placement at the root");
        assert!(s.doc.links.contains_key(&block) && s.doc.links.contains_key(&holder));
        let state = s.model.state();
        let holder_link = s.doc.links[&holder].feature;
        let mut names: Vec<&str> = state.bodies.iter().filter(|b| b.feature == holder_link).map(|b| b.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["Base", "BlockBody (2)"], "the link's copy of Block takes the next free name");
        assert!(state.body("BlockBody").is_some_and(|b| s.doc.model_body_component(b) == block));
        let here = link_files(&mut s);
        assert!(here["Block"].1 && here["Holder"].1, "{here:?}");

        // holder.sc places its own link to the same block.sc
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": dir.join("holder.sc")}));
        assert!(part.model.results.iter().all(|r| r.error.is_none()));
        let inner = part.doc.components.iter().find(|c| c.name == "Block").map(|c| c.id).unwrap();
        assert!(part.doc.links.contains_key(&inner));
        assert_eq!(part.doc.occurrences.iter().filter(|o| o.component == inner).count(), 1);
        assert_eq!(part.world_state().unwrap().bodies.len(), 2);
        let there = link_files(&mut part);
        assert_eq!(there["Block"], here["Block"], "both designs link the one block.sc");

        // Block with history of its own can't be in two designs at once
        let mut asm = Session::default();
        run(&mut asm, "doc.open", json!({"path": dir.join("asm.sc")}));
        let before = serde_json::to_value(&*asm.doc).unwrap();
        let err = asm.execute("component.extract", &json!({"component": "Holder", "path": dir.join("holder2.sc")})).unwrap_err().to_string();
        assert!(err.contains("Block is placed inside Holder and elsewhere") && err.contains("extract Block to a file of its own first"), "{err}");
        assert_eq!(serde_json::to_value(&*asm.doc).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_inserted_leaf_keeps_its_link_and_does_not_take_a_siblings_body_name() {
        let dir = folder("inserted-shared-leaf");
        let block = dir.join("Block.sc");
        let child_dir = dir.join("parts");
        std::fs::create_dir(&child_dir).unwrap();
        let holder_file = child_dir.join("Holder.sc");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Bolt"}));
        run(&mut part, "file.save", json!({"path":block}));

        let mut s = Session::default();
        let linked = run(&mut s, "component.insert_design", json!({"path":block,"structure":true}))["component"].as_u64().unwrap();
        let holder = run(&mut s, "component.create", json!({"name":"Holder"}))["component"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component":0}));
        let copy = run(&mut s, "occurrence.copy", json!({"component":linked,"translate":[30,0,0]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "occurrence.reparent", json!({"occurrence":copy,"parent":holder}));
        run(&mut s, "component.create", json!({"name":"Plate","parent":holder}));
        run(&mut s, "solid.box", json!({"length":60,"width":5,"height":2,"body_name":"Bolt (2)"}));
        run(&mut s, "component.activate", json!({"component":0}));
        run(&mut s, "file.save", json!({"path":dir.join("asm.sc")}));
        let before = shapes(&s);
        let out = run(&mut s, "component.extract", json!({"component":holder,"path":holder_file}));
        assert_eq!(shapes(&s), before);
        assert_eq!(volumes(&s)["Bolt (2)"], 600_000, "the existing name still belongs to the plate");
        assert_eq!(volumes(&s)["Bolt (3)"], 1_000_000, "the extra bolt takes the free name");
        assert_eq!(out["bodies"], json!(["Bolt (2)", "Bolt (3)"]));
        let mut reopened = Session::default();
        run(&mut reopened, "doc.open", json!({"path":holder_file}));
        assert_eq!(link_files(&mut reopened)["Block"], link_files(&mut s)["Block"]);
        assert!(reopened.doc.links[&linked].tree.is_some(), "the link still follows its source's structure");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A linked part defined inside the component and placed outside it too stays in this design,
    /// moved up out of it, and goes along as a link of its own for its placement inside. With
    /// history of its own, it can't, and Holder is refused.
    #[test]
    fn a_linked_part_defined_inside_and_placed_outside_too_stays_and_goes_along() {
        let dir = folder("shared-link-inside");
        let mut s = Session::default();
        let holder = run(&mut s, "component.create", json!({"name": "Holder"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 60, "width": 5, "height": 2, "body_name": "Base"}));
        run(&mut s, "component.create", json!({"name": "Block", "parent": holder}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BlockBody"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let copy = run(&mut s, "occurrence.copy", json!({"component": "Block", "translate": [0, 40, 0]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "occurrence.reparent", json!({"occurrence": copy, "parent": 0}));
        run(&mut s, "file.save", json!({"path": dir.join("asm.sc")}));
        let block = s.doc.components.iter().find(|c| c.name == "Block").map(|c| c.id).unwrap();

        run(&mut s, "component.extract", json!({"component": "Block", "path": dir.join("block.sc")}));
        let world = shapes(&s);
        let out = run(&mut s, "component.extract", json!({"component": "Holder", "path": dir.join("holder.sc")}));
        assert!(out["notices"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("moved up out of it: Block")), "{out}");
        assert_eq!(shapes(&s), world);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let parent = s.doc.components.iter().find(|c| c.id == block).map(|c| c.parent);
        assert_eq!(parent, Some(0), "Block stays here, at the root");
        assert!(s.doc.links.contains_key(&block));
        assert_eq!(s.doc.occurrences.iter().filter(|o| o.component == block).map(|o| o.id).collect::<Vec<_>>(), [copy]);

        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": dir.join("holder.sc")}));
        assert!(part.model.results.iter().all(|r| r.error.is_none()));
        let inner = part.doc.components.iter().find(|c| c.name == "Block").unwrap();
        assert_eq!(inner.parent, 0);
        assert!(part.doc.links.contains_key(&inner.id));
        assert_eq!(link_files(&mut part)["Block"], link_files(&mut s)["Block"]);

        let mut asm = Session::default();
        run(&mut asm, "doc.open", json!({"path": dir.join("asm.sc")}));
        let err = asm.execute("component.extract", &json!({"component": "Holder", "path": dir.join("holder2.sc")})).unwrap_err().to_string();
        assert!(err.contains("is placed outside Holder too: extract Block to a file of its own first"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_with_link_from_a_file_inserts_the_link_once() {
        let dir = folder("from-file");
        let (mut s, plate, _) = assembly();
        let plate_occ = s.doc.occurrence_of(plate).map(|o| o.id).unwrap();
        let file = dir.join("plate.solidcraft");
        // The design file made elsewhere: the same plate, Pin and all
        {
            let mut other = s.scratch();
            run(&mut other, "component.extract", json!({"component": "Plate", "path": file}));
        }
        let shapes_before = shapes(&s);
        let components = s.doc.components.len();
        let out = run(&mut s, "component.replace_with_link", json!({"component": plate, "path": file}));
        let linked = out["component"].as_u64().unwrap();
        assert_ne!(linked, plate);
        assert!(s.doc.links.contains_key(&linked));
        // Plate and Pin went, the linked component came: placed only where Plate was
        assert_eq!(s.doc.components.len(), components - 1);
        assert_eq!(s.doc.occurrences.iter().filter(|o| o.component == linked).map(|o| o.id).collect::<Vec<_>>(), [plate_occ]);
        assert_eq!(shapes(&s), shapes_before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A component of another material and part number than the link it is replaced with says so
    /// in the reply's warnings (#42758); one that is the same in both says nothing.
    #[test]
    fn replace_with_link_warns_of_another_material_and_part_number() {
        let dir = folder("replace-differs");
        let file = dir.join("plate.solidcraft");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"}));
        run(&mut part, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
        run(&mut part, "file.save", json!({"path": file}));
        let mut s = Session::default();
        let linked = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        let copy = run(&mut s, "component.create", json!({"name": "Shim", "grounded": false}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "ShimBody"}));
        run(&mut s, "material.assign", json!({"bodies": ["ShimBody"], "material": "Brass"}));
        run(&mut s, "component.metadata.set", json!({"component": copy, "part_number": "SH-200"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let out = run(&mut s, "component.replace_with_link", json!({"component": "Shim", "with": linked}));
        let warning = out["warnings"].to_string();
        assert!(warning.contains("material and part number"), "{out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Replace with Link takes the replaced bodies' edge-line and print-face settings with them:
    /// a body made later under one of their names is drawn and printed as any new body is.
    #[test]
    fn replace_with_link_leaves_no_setting_of_the_replaced_bodies_behind() {
        let dir = folder("replace-settings");
        let file = dir.join("plate.solidcraft");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"}));
        run(&mut part, "file.save", json!({"path": file}));
        let mut s = Session::default();
        let linked = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        let copy = run(&mut s, "component.create", json!({"name": "Copy", "grounded": false}))["component"].as_u64().unwrap();
        run(&mut s, "appearance.identification_color", json!({"component": copy, "color": "#ff0000"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "Nub"}));
        run(&mut s, "body.edge_lines", json!({"body": "Nub", "show": false}));
        run(&mut s, "body.print_face", json!({"body": "Nub", "point": [5, 10, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.replace_with_link", json!({"component": "Copy", "with": linked}));
        run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [50, 0, 0], "body_name": "Nub"}));
        assert!(!s.doc.identification.assemblies.contains_key(&copy));
        assert!(!s.doc.edgeless_bodies.contains("Nub"), "{:?}", s.doc.edgeless_bodies);
        assert!(!s.doc.print_faces.contains_key("Nub"), "{:?}", s.doc.print_faces.keys().collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Replace with Link takes the replaced bodies' configuration columns and file material with
    /// them: a body made later under one of their names is not set by a column of the old body.
    #[test]
    fn replace_with_link_leaves_no_column_or_file_material_of_the_replaced_bodies_behind() {
        let dir = folder("replace-columns");
        let file = dir.join("plate.solidcraft");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"}));
        run(&mut part, "file.save", json!({"path": file}));
        let mut s = Session::default();
        let linked = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        run(&mut s, "component.create", json!({"name": "Copy", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "Nub"}));
        run(&mut s, "config.column", json!({"material": "Nub"}));
        run(&mut s, "config.column", json!({"appearance": "Nub"}));
        s.doc_mut().file_materials.insert("Nub".into(), "Brass".into());
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.replace_with_link", json!({"component": "Copy", "with": linked}));
        assert!(s.doc.configs.columns.is_empty(), "{:?}", s.doc.configs.columns);
        assert!(!s.doc.file_materials.contains_key("Nub"), "{:?}", s.doc.file_materials);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A placement Replace with Link moves onto the linked component takes a name no other
    /// placement has, as a new placement does: after the link's first placement was deleted,
    /// `plate:2` is still taken.
    #[test]
    fn replace_with_link_names_each_placement_apart_from_the_others() {
        let dir = folder("replace-names");
        let file = dir.join("plate.solidcraft");
        save_part(&file, "20 mm");
        let mut s = Session::default();
        let first = run(&mut s, "component.insert_design", json!({"path": file}));
        let linked = first["component"].as_u64().unwrap();
        run(&mut s, "component.insert_design", json!({"path": file, "reuse": true, "translate": [50, 0, 0]}));
        run(&mut s, "selection.delete", json!({"occurrences": [first["occurrence"]]}));
        run(&mut s, "component.create", json!({"name": "Copy", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.replace_with_link", json!({"component": "Copy", "with": linked}));
        let mut names: Vec<&str> = s.doc.occurrences.iter().filter(|o| o.component == linked).map(|o| o.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["plate:1", "plate:2"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two designs that build the same boxes, each on its own: equal bodies that are not the
    /// very same, as a change early in the timeline leaves every body after it.
    fn boxes(names: &[&str]) -> Session {
        let mut s = Session::default();
        for (i, name) in names.iter().enumerate() {
            run(&mut s, "solid.box", json!({"length": 10 + i, "width": 10, "height": 10, "corner": [20 * i, 0, 0], "body_name": name}));
        }
        s
    }

    #[test]
    fn rebuilt_bodies_are_matched_by_name_then_by_shape() {
        let names = ["A", "B", "C"];
        let (one, two) = (boxes(&names), boxes(&names));
        let (was, now) = (one.model.state(), two.model.state());
        let (was, mut now): (Vec<ModelBody>, Vec<ModelBody>) = (was.bodies.to_vec(), now.bodies.to_vec());
        assert!(!was[0].body.same(&now[0].body) && same_record(&was[0].body, &now[0].body));
        fn refs(v: &[ModelBody]) -> Vec<&ModelBody> {
            v.iter().collect()
        }
        assert_eq!(unmatched(&refs(&was), &refs(&now)).unwrap(), None);

        // Renamed, it is still found by its shape; changed, it is named
        now[1].name = "Renamed".into();
        assert_eq!(unmatched(&refs(&was), &refs(&now)).unwrap(), None);
        let wider = boxes(&["A", "B", "C", "D"]).model.state().bodies[3].body.clone();
        now[1].body = wider;
        assert_eq!(unmatched(&refs(&was), &refs(&now)).unwrap(), Some("body B".to_string()));
    }

    #[test]
    fn the_first_body_that_differs_is_said_however_many_are_compared() {
        // More bodies than are measured at a time (64), each built again, so each is compared on
        // all cores by its record and then by its measure
        let row = |n: usize| {
            let mut s = Session::default();
            for i in 0..n {
                run(
                    &mut s,
                    "solid.box",
                    json!({"length": 10 + i, "width": 10, "height": 10, "corner": [100 * i, 0, 0], "body_name": format!("B{i}")}),
                );
            }
            s
        };
        let (one, two, more) = (row(70), row(70), row(72));
        let (was, now, more) = (one.model.state(), two.model.state(), more.model.state());
        let (was, mut now): (Vec<ModelBody>, Vec<ModelBody>) = (was.bodies.to_vec(), now.bodies.to_vec());
        fn refs(v: &[ModelBody]) -> Vec<&ModelBody> {
            v.iter().collect()
        }
        assert_eq!(unmatched(&refs(&was), &refs(&now)).unwrap(), None);

        // Renamed, each is found by its shape, past the first 64 too
        for b in &mut now {
            b.name = format!("{} again", b.name);
        }
        assert_eq!(unmatched(&refs(&was), &refs(&now)).unwrap(), None);

        // Two changed past the first 64: the first of them is said, as comparing one at a time said it
        now[66].body = more.bodies[70].body.clone();
        now[68].body = more.bodies[71].body.clone();
        assert_eq!(unmatched(&refs(&was), &refs(&now)).unwrap(), Some("body B66".to_string()));
    }

    #[test]
    fn a_solid_the_kernel_cannot_measure_is_compared_by_its_box_and_counts() {
        // As a body read from STEP whose pieces integrate to no volume ("no mass")
        let refused = || Err(solidcraft_kernel::KernelError::Invalid("no mass".into()));
        let bodies = boxes(&["A", "B"]).model.state().bodies.clone();
        let again = boxes(&["A", "B"]).model.state().bodies.clone();
        let mut moved = solidcraft_doc::IDENTITY;
        moved[3][1] = 5.0;
        let moved = solidcraft_kernel::transform_matrix(&bodies[0].body, moved).unwrap();
        let unmeasured = |b: &solidcraft_kernel::Body| Shape::from_measure(b, refused()).unwrap();
        assert!(unmeasured(&bodies[0].body).matches(&unmeasured(&again[0].body)));
        assert!(!unmeasured(&bodies[0].body).matches(&unmeasured(&moved)));
        assert!(!unmeasured(&bodies[0].body).matches(&unmeasured(&bodies[1].body)));
        assert!(!unmeasured(&bodies[0].body).matches(&Shape::of(&again[0].body).unwrap()));
    }

    /// A component of one `size` plate from the origin with holes of radius `r` through it along Z,
    /// at each of `holes` and drilled in that order.
    fn drilled(s: &mut Session, name: &str, size: [f64; 3], holes: &[[f64; 2]], r: f64) -> u64 {
        let made = run(s, "component.create", json!({"name": name, "grounded": false}));
        drilled_plate(s, &format!("{name}Body"), size, holes, r);
        run(s, "component.activate", json!({"component": 0}));
        made["component"].as_u64().unwrap()
    }

    fn drilled_plate(s: &mut Session, body: &str, [length, width, height]: [f64; 3], holes: &[[f64; 2]], r: f64) {
        run(s, "solid.box", json!({"length": length, "width": width, "height": height, "corner": [0, 0, 0], "body_name": body}));
        for [x, y] in holes {
            let cut = json!({"radius": r, "height": height + 10.0, "base": [x, y, -5], "axis": "Z", "operation": "cut", "targets": [body]});
            run(s, "solid.cylinder", cut);
        }
    }

    /// The names of the components `component.copies` finds for `linked`.
    fn copy_names(s: &mut Session, linked: u64) -> Vec<String> {
        let found = run(s, "component.copies", json!({"component": linked}));
        found["copies"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect()
    }

    /// `component.replace_with_link` refuses `name` for `linked`, and the design keeps its history.
    #[track_caller]
    fn refuses_to_replace(s: &mut Session, name: &str, linked: u64) {
        let before = serde_json::to_value(&*s.doc).unwrap();
        let err = s.execute("component.replace_with_link", &json!({"component": name, "with": linked})).unwrap_err().to_string();
        assert!(err.contains(&format!("{name} is not the same as")), "{err}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
    }

    /// The beams of #42417: 3000 x 100 x 200 mm, two 20 mm holes each. B's holes lie evenly nearer
    /// the middle, so everything measured of it is as A's; one of D's is 100 mm off, which moves the
    /// centre by a tenth of a millimetre. Only C is A again.
    #[test]
    fn a_beam_with_its_holes_elsewhere_is_no_copy() {
        let dir = folder("beams");
        let mut s = Session::default();
        let mut beam = |name: &str, x: [f64; 2]| drilled(&mut s, name, [3000.0, 100.0, 200.0], &x.map(|x| [x, 50.0]), 10.0);
        let a = beam("A", [400.0, 2600.0]);
        beam("B", [900.0, 2100.0]);
        let c = beam("C", [400.0, 2600.0]);
        beam("D", [400.0, 2500.0]);
        let out = run(&mut s, "component.extract", json!({"component": "A", "path": dir.join("a.sc")}));
        assert_eq!(out["copies"], json!([{"component": c, "name": "C"}]), "{out}");
        assert_eq!(copy_names(&mut s, a), ["C"]);
        refuses_to_replace(&mut s, "B", a);
        refuses_to_replace(&mut s, "D", a);
        let replaced = run(&mut s, "component.replace_with_link", json!({"component": "C", "with": a}));
        assert_eq!(replaced["replaced"], json!(["C"]), "{replaced}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A component of two plates, one over the other: the hole of the upper one 2 mm off makes it
    /// another part, whatever the bodies are called.
    #[test]
    fn every_solid_of_a_component_has_to_be_the_same_in_a_copy() {
        let dir = folder("two-plates");
        let mut s = Session::default();
        let mut pair = |name: &str, x: f64| {
            let made = run(&mut s, "component.create", json!({"name": name, "grounded": false}));
            for (part, z, x) in [("Lower", 0.0, 30.0), ("Upper", 20.0, x)] {
                let body = format!("{part}{name}");
                run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 5, "corner": [0, 0, z], "body_name": body}));
                let cut = json!({"radius": 3, "height": 9, "base": [x, 30, z - 2.0], "axis": "Z", "operation": "cut", "targets": [body]});
                run(&mut s, "solid.cylinder", cut);
            }
            run(&mut s, "component.activate", json!({"component": 0}));
            made["component"].as_u64().unwrap()
        };
        let first = pair("First", 30.0);
        pair("Again", 30.0);
        pair("Off", 32.0);
        run(&mut s, "component.extract", json!({"component": "First", "path": dir.join("first.sc")}));
        assert_eq!(copy_names(&mut s, first), ["Again"]);
        refuses_to_replace(&mut s, "Off", first);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Solids that measure the same are told apart by where their faces lie: a hole moved by 2 mm,
    /// both holes moved evenly, the mirror image. One drilled in another order, one with a side
    /// divided in two and one written to STEP and read again are the same solid.
    #[test]
    fn solids_that_measure_the_same_are_compared_by_their_faces() {
        let plate = |holes: [[f64; 2]; 2]| {
            let mut s = Session::default();
            drilled_plate(&mut s, "Plate", [100.0, 60.0, 5.0], &holes, 3.0);
            s
        };
        let body = |s: &Session| s.model.state().bodies[0].body.clone();
        let whole = body(&plate([[20.0, 15.0], [80.0, 45.0]]));
        let same = |other: &solidcraft_kernel::Body| (same_solid(&whole, other).unwrap(), same_solid(other, &whole).unwrap());
        for (what, holes) in [
            ("one hole moved by 2 mm", [[22.0, 15.0], [80.0, 45.0]]),
            ("both moved evenly", [[30.0, 15.0], [70.0, 45.0]]),
            ("the mirror image", [[80.0, 15.0], [20.0, 45.0]]),
        ] {
            let other = body(&plate(holes));
            assert!(Shape::of(&whole).unwrap().matches(&Shape::of(&other).unwrap()), "{what}: measures the same");
            assert_eq!(same(&other), (false, false), "{what}");
        }

        let reordered = body(&plate([[80.0, 45.0], [20.0, 15.0]]));
        assert_eq!(same(&reordered), (true, true), "drilled in another order");
        let mut divided = plate([[20.0, 15.0], [80.0, 45.0]]);
        let split = json!({"faces": [[50, 30, 5]], "body": "Plate", "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}});
        run(&mut divided, "solid.split_face", split);
        let divided = body(&divided);
        assert!(divided.face_count() > whole.face_count());
        assert_eq!(same(&divided), (true, true), "a side divided in two");
        let step = solidcraft_kernel::step_export_with_face_ids(&[&whole], "SolidCraft").unwrap().text;
        let read = solidcraft_kernel::step_import_shared(&step).unwrap();
        assert_eq!(same(&read.bodies[0].body), (true, true), "through STEP");
    }

    /// A plate as [`drilled_plate`] makes it, 100 x 60 x 5 with holes of radius 3, its holes cut from
    /// a sketch on the plane of the plate's bottom turned a quarter turn: each hole's seam is a
    /// quarter turn away from where a sketch on XY puts it.
    fn plate_drawn_turned(s: &mut Session, body: &str, holes: &[[f64; 2]], quarter: bool) {
        run(s, "solid.box", json!({"length": 100, "width": 60, "height": 5, "corner": [0, 0, 0], "body_name": body}));
        let (x_dir, y_dir) = if quarter { ([0, 1, 0], [-1, 0, 0]) } else { ([1, 0, 0], [0, 1, 0]) };
        let sketch = format!("{body} holes");
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": x_dir, "y_dir": y_dir}, "name": sketch}));
        for [x, y] in holes {
            let center = if quarter { [*y, -*x] } else { [*x, *y] };
            run(s, "sketch.circle.center", json!({"center": center, "radius": 3}));
        }
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": sketch, "distance": 5, "operation": "cut", "targets": [body]}));
    }

    /// Where a round hole's seam lies is no part of the solid: the same holes drawn in a sketch
    /// turned a quarter turn, or drilled from the other side, are the same, and so is the plate turned
    /// half round onto itself; a hole 2 mm off is told apart whatever its seam.
    #[test]
    fn the_seam_of_a_hole_is_no_part_of_the_solid() {
        let holes = [[20.0, 15.0], [80.0, 45.0]];
        let body = |s: &Session| s.model.state().bodies[0].body.clone();
        let drawn = |holes: &[[f64; 2]], quarter: bool| {
            let mut s = Session::default();
            plate_drawn_turned(&mut s, "Plate", holes, quarter);
            body(&s)
        };
        let from_below = {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
            for [x, y] in holes {
                let cut = json!({"radius": 3, "height": 15, "base": [x, y, 10], "axis": [0, 0, -1], "operation": "cut", "targets": ["Plate"]});
                run(&mut s, "solid.cylinder", cut);
            }
            body(&s)
        };
        let plain = drawn(&holes, false);
        let apart = |a: Vec3, b: Vec3| (a.x - b.x).abs().max((a.y - b.y).abs()).max((a.z - b.z).abs());
        // Where each round edge of a hole starts, which is where its seam meets it.
        let starts = |b: &solidcraft_kernel::Body| -> Vec<Vec3> {
            let edges = b.edges(0.01).unwrap();
            let ends = edges.iter().map(|e| (e.points[0], e.points[e.points.len() - 1]));
            ends.filter(|(first, last)| apart(*first, *last) < 1e-6).map(|(first, _)| first).collect()
        };
        let same = |other: &solidcraft_kernel::Body| (same_solid(&plain, other).unwrap(), same_solid(other, &plain).unwrap());
        // Where a hole's seam starts is the kernel's: from the sketch's start, or always on the same
        // side. Half a turn about its middle puts the plate on itself, each hole in the other's
        // place, with the seams on the opposite side whatever the kernel.
        let turned = {
            let mut s = Session::default();
            plate_drawn_turned(&mut s, "Plate", &holes, false);
            run(&mut s, "solid.move", json!({"bodies": ["Plate"], "origin": [50, 30, 0], "axis": [0, 0, 1], "angle": 180}));
            body(&s)
        };
        let (here, there) = (starts(&plain), starts(&turned));
        assert_eq!((here.len(), there.len()), (4, 4), "each hole has two round edges");
        assert!(there.iter().all(|p| here.iter().all(|q| apart(*p, *q) > 5.0)), "half a turn: its seams lie elsewhere, {here:?} {there:?}");
        for (what, other) in [("a quarter turn", drawn(&holes, true)), ("from the other side", from_below), ("half a turn", turned)] {
            assert_eq!(same(&other), (true, true), "{what}");
        }
        let off = [("2 mm", [[22.0, 15.0], [80.0, 45.0]]), ("evenly", [[30.0, 15.0], [70.0, 45.0]]), ("mirrored", [[80.0, 15.0], [20.0, 45.0]])];
        for (what, holes) in off {
            assert_eq!(same(&drawn(&holes, true)), (false, false), "{what}, a quarter turn");
        }
    }

    /// A component whose holes were drawn in a turned sketch is a copy of the one they were drawn
    /// straight in, and becomes a placement of it; with one of them 2 mm off it is not.
    #[test]
    fn a_copy_whose_holes_were_drawn_turned_is_found() {
        let dir = folder("turned-sketch");
        let mut s = Session::default();
        let mut part = |name: &str, x: f64, quarter: bool| {
            let made = run(&mut s, "component.create", json!({"name": name, "grounded": false}));
            plate_drawn_turned(&mut s, &format!("{name}Body"), &[[x, 15.0], [80.0, 45.0]], quarter);
            run(&mut s, "component.activate", json!({"component": 0}));
            made["component"].as_u64().unwrap()
        };
        let straight = part("Straight", 20.0, false);
        part("Turned", 20.0, true);
        part("Off", 22.0, true);
        run(&mut s, "component.extract", json!({"component": "Straight", "path": dir.join("straight.sc")}));
        assert_eq!(copy_names(&mut s, straight), ["Turned"]);
        refuses_to_replace(&mut s, "Off", straight);
        let replaced = run(&mut s, "component.replace_with_link", json!({"component": "Turned", "with": straight}));
        assert_eq!(replaced["replaced"], json!(["Turned"]), "{replaced}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two parts, A grounded and B on a slider joint picked on their faces, in one Unified design.
    fn slider_design() -> Session {
        let mut s = Session::default();
        for (name, x) in [("A", 0), ("B", 20)] {
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "component.create", json!({"name": name}));
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": format!("{name}Body")}));
        }
        run(&mut s, "component.activate", json!({"component": 0}));
        let a = s.doc.occurrence_of(s.doc.find_component("A").unwrap()).unwrap().id;
        run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
        run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"}));
        s
    }

    /// Volume, area and centre of mass of everything the design places, rounded past what a link's
    /// STEP round trip changes.
    fn mass(s: &Session) -> [i64; 5] {
        let (mut volume, mut area, mut moment) = (0.0, 0.0, [0.0; 3]);
        for b in s.world_state().unwrap().bodies.iter() {
            let m = solidcraft_kernel::measure(&b.body).unwrap();
            volume += m.volume;
            area += m.area;
            for (sum, c) in moment.iter_mut().zip([m.centroid.x, m.centroid.y, m.centroid.z]) {
                *sum += c * m.volume;
            }
        }
        let [x, y, z] = moment.map(|m| (m / volume * 100.0).round() as i64);
        [volume.round() as i64, area.round() as i64, x, y, z]
    }

    /// Split into Part Files: a two-part Unified design becomes two part files and, saved as an
    /// assembly file, a Linked design with the same bodies and mass, whose slider joint (picked on
    /// the parts' faces) still drives; one undo step brings the Unified design back, and the
    /// written files stay. Package then flattens it into one design again, links cut.
    #[test]
    fn split_all_makes_a_linked_design_with_the_same_bodies_mass_and_joints() {
        let dir = folder("split-all");
        let mut s = slider_design();
        run(&mut s, "file.save", json!({"path": dir.join("rig.sc")}));
        let (before, weight) = (shapes(&s), mass(&s));
        let out = run(&mut s, "component.split_all", json!({}));
        let parts: Vec<&str> = out["parts"].as_array().unwrap().iter().map(|p| p["path"].as_str().unwrap()).collect();
        assert_eq!(parts, [dir.join("A.scprt").to_str().unwrap(), dir.join("B.scprt").to_str().unwrap()], "{out}");
        assert_eq!(out["kept"], json!([]), "{out}");
        assert_eq!(out["assembly"], dir.join("rig.scasm").to_str().unwrap(), "{out}");
        assert_eq!(s.doc.links.len(), 2);
        assert_eq!((shapes(&s), mass(&s)), (before.clone(), weight));

        // Saved as the assembly file and opened again: the same, and the joint drives B.
        run(&mut s, "file.save_as", json!({"path": dir.join("rig.scasm")}));
        let mut linked = Session::default();
        run(&mut linked, "doc.open", json!({"path": dir.join("rig.scasm")}));
        assert_eq!(linked.doc.links.len(), 2);
        assert!(linked.model.results.iter().all(|r| r.error.is_none()));
        assert_eq!((shapes(&linked), mass(&linked)), (before.clone(), weight));
        let mut unified = slider_design();
        for x in [&mut linked, &mut unified] {
            let driven = run(x, "joint.drive", json!({"joint": "Rail", "value": 15}));
            assert_eq!(driven["moved"], true, "{driven}");
        }
        assert_eq!((shapes(&linked), mass(&linked)), (shapes(&unified), mass(&unified)));
        assert_ne!(shapes(&linked), before, "B slid");

        // Each part file is a design of its own, with its part's history.
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": dir.join("B.scprt")}));
        assert_eq!(volumes(&part).get("BBody"), Some(&1_000_000));

        // One undo step; the files stay.
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.links.is_empty() && s.doc.features.iter().all(|f| !matches!(f.kind, FeatureKind::Import { .. })));
        assert!(dir.join("A.scprt").is_file() && dir.join("B.scprt").is_file());

        // Split again: the part files are there, so nothing is written without `overwrite`.
        let e = s.execute("component.split_all", &json!({})).unwrap_err().to_string();
        assert!(e.contains("already there"), "{e}");
        run(&mut s, "component.split_all", json!({"overwrite": true}));

        // Package: one Unified design, nothing linked, the same bodies and mass.
        let flat = dir.join("flat.sc");
        run(&mut linked, "edit.undo", json!({}));
        run(&mut linked, "file.package", json!({"path": flat}));
        let mut packed = Session::default();
        run(&mut packed, "doc.open", json!({"path": flat}));
        assert!(packed.doc.links.is_empty());
        assert!(packed.doc.features.iter().any(|f| matches!(f.kind, FeatureKind::Box { .. })), "the parts' history came in");
        assert_eq!((shapes(&packed), mass(&packed)), (before, weight));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Split into Part Files names each part's file as Insert STEP's split names its files: a
    /// component named like a Windows device (`AUX`, `nul`) gets a leading `_`, and a long name is
    /// cut short, so every part file is written and the design opens on any system.
    #[test]
    fn split_all_names_part_files_every_file_system_takes() {
        let dir = folder("split-names");
        let long = "\u{1D538}".repeat(128);
        let mut s = Session::default();
        for (name, x) in [("AUX", 0), ("nul", 20), (long.as_str(), 40)] {
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "component.create", json!({"name": name}));
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
        }
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "file.save", json!({"path": dir.join("rig.sc")}));
        let out = s.execute("component.split_all", &json!({})).unwrap_or_else(|e| panic!("{e}"));
        let names: Vec<String> = out["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| std::path::Path::new(p["path"].as_str().unwrap()).file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 3, "{out}");
        for name in &names {
            assert!(!solidcraft_io::vfs::is_windows_device_name(name), "{name} is a Windows device");
            assert!(name.len() <= 255, "{} bytes", name.len());
            assert!(dir.join(name).is_file(), "{name}");
        }
        assert_eq!(names[..2], ["_AUX.scprt", "_nul.scprt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two components whose names differ only in Unicode form (`é` as one character, or as `e`
    /// with a combining accent) are one file name on macOS: each still gets a part file of its own.
    #[test]
    fn split_all_gives_names_of_one_unicode_spelling_their_own_files() {
        let dir = folder("split-forms");
        let mut s = Session::default();
        for (name, x, height) in [("\u{c9}tag\u{e8}re", 0, 10), ("E\u{301}tage\u{300}re", 20, 20)] {
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "component.create", json!({"name": name}));
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": height, "corner": [x, 0, 0], "body_name": format!("H{height}")}));
        }
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "file.save", json!({"path": dir.join("rig.sc")}));
        let out = s.execute("component.split_all", &json!({})).unwrap_or_else(|e| panic!("{e}"));
        let files: Vec<PathBuf> = out["parts"].as_array().unwrap().iter().map(|p| PathBuf::from(p["path"].as_str().unwrap())).collect();
        let keys: std::collections::BTreeSet<String> = files.iter().map(|f| solidcraft_io::vfs::name_key(&f.to_string_lossy())).collect();
        assert_eq!(keys.len(), 2, "{files:?}");
        // Each part file holds its own component's box.
        for (file, (body, volume)) in files.iter().zip([("H10", 1_000_000), ("H20", 2_000_000)]) {
            let mut part = Session::default();
            run(&mut part, "doc.open", json!({"path": file}));
            assert_eq!(volumes(&part).get(body), Some(&volume), "{}", file.display());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Split into Part Files whose second part file can't be written: the design is as it was, and
    /// so is its folder. The first part file written goes too, so trying again is not refused as
    /// "already there". A folder holding the second part file's name makes its write fail.
    #[test]
    fn split_all_that_fails_part_way_leaves_no_part_files() {
        let dir = folder("split-fails");
        let mut s = slider_design();
        run(&mut s, "file.save", json!({"path": dir.join("rig.sc")}));
        let taken = dir.join("B.scprt");
        std::fs::create_dir(&taken).unwrap();
        let names = || {
            let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            names
        };
        for _ in 0..2 {
            let e = s.execute("component.split_all", &json!({"overwrite": true})).unwrap_err().to_string();
            // Only the design, and the folder that was there before the split.
            assert_eq!(names(), ["B.scprt", "rig.sc"], "{e}");
            assert!(!e.contains("already there"), "{e}");
            assert!(e.contains("A.scprt"), "the reply names the file taken back: {e}");
            assert!(s.doc.links.is_empty());
        }
        std::fs::remove_dir(&taken).unwrap();
        run(&mut s, "component.split_all", json!({}));
        assert_eq!(names(), ["A.scprt", "B.scprt", "rig.sc"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Split into Part Files over a part file that is a link to a folder that is gone: the save
    /// through the link fails, and the link, there before the run, is left as it was, not taken
    /// back as a file the run made.
    #[cfg(any(windows, unix))]
    #[test]
    fn split_all_that_fails_keeps_a_link_that_was_there() {
        let dir = folder("split-fails-link");
        let mut s = slider_design();
        run(&mut s, "file.save", json!({"path": dir.join("rig.sc")}));
        let link = dir.join("A.scprt");
        let target = dir.join("missing").join("target.scprt");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&target, &link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&target, &link);
        // Making links may need rights this account lacks (Windows without Developer Mode).
        if made.is_err() {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let e = s.execute("component.split_all", &json!({"overwrite": true})).unwrap_err().to_string();
        assert!(std::fs::symlink_metadata(&link).is_ok(), "the link is still there: {e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Save as Part File: the part file goes beside the design, named after the component, and is
    /// a link at the same placement; a design with no file gives it nowhere to go, and says so.
    #[test]
    fn save_part_writes_a_part_file_beside_the_design() {
        let dir = folder("save-part");
        let (mut s, plate, _) = assembly();
        let (vol, cen) = (volumes(&s), centroids(&s));
        let e = s.execute("component.save_part", &json!({"component": "Plate"})).unwrap_err().to_string();
        assert!(e.contains("save the design first"), "{e}");
        run(&mut s, "file.save", json!({"path": dir.join("asm.sc")}));
        let out = run(&mut s, "component.save_part", json!({"component": "Plate"}));
        assert_eq!(out["path"], "Plate.scprt", "{out}");
        assert!(s.doc.links.contains_key(&plate));
        assert_eq!((volumes(&s), centroids(&s)), (vol, cen));
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": dir.join("Plate.scprt")}));
        assert!(part.doc.param("plate_h").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #33142 (review): a design's notes hold what its author asked the Assistant, so they stay with
    /// that design: a component saved to its own file leaves them behind, and a linked or packaged
    /// part brings none of its own along. A package of the design keeps the design's own, except one
    /// without history, whose features they name.
    #[test]
    fn design_notes_do_not_pass_from_one_design_to_another() {
        use solidcraft_doc::design_notes::DesignNote;
        let dir = folder("design-notes");
        let record = |s: &mut Session, request: &str| {
            run(s, "design_notes.record", json!({"on": true}));
            s.doc_mut().design_notes.push(DesignNote { request: request.into(), added: vec![1], ..DesignNote::default() });
        };
        let requests = |path: &Path| -> Vec<String> {
            let mut s = Session::default();
            run(&mut s, "doc.open", json!({"path": path}));
            assert!(!s.doc.design_notes.entries.is_empty() || !s.doc.design_notes.record, "nor does it start recording by itself");
            s.doc.design_notes.entries.iter().map(|e| e.request.clone()).collect()
        };
        let none = Vec::<String>::new();
        let (mut s, ..) = assembly();
        record(&mut s, "about the assembly");
        run(&mut s, "file.save", json!({"path": dir.join("asm.sc")}));
        run(&mut s, "component.save_part", json!({"component": "Plate"}));
        assert_eq!(requests(&dir.join("Plate.scprt")), none, "the part file has none of the assembly's");
        assert_eq!(s.doc.design_notes.entries.len(), 1, "which keeps its own");
        let copy = dir.join("copy.sc");
        run(&mut s, "file.save_as", json!({"path": copy}));
        assert_eq!(requests(&copy), ["about the assembly"], "Save As is the same design");

        let part = dir.join("part.sc");
        let mut p = Session::default();
        run(&mut p, "solid.box", json!({"length": 4, "width": 4, "height": 4}));
        record(&mut p, "about the part");
        run(&mut p, "file.save", json!({"path": part}));
        let mut host = Session::default();
        run(&mut host, "component.insert_design", json!({"path": part}));
        assert!(host.doc.design_notes.is_empty(), "a linked part's stay in its own file");
        record(&mut host, "about the host");
        run(&mut host, "file.save", json!({"path": dir.join("host.sc")}));
        let (package, flat) = (dir.join("package.sc"), dir.join("flat.sc"));
        run(&mut host, "file.package", json!({"path": package}));
        assert_eq!(requests(&package), ["about the host"], "the package is this design, with the part's history but not its notes");
        let out = run(&mut host, "file.package", json!({"path": flat, "keep_history": false}));
        assert_eq!(requests(&flat), none);
        assert!(out["left_out"].to_string().contains("saved notes"), "and it says so: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Save as Part File with no path names the file itself, so a file already under that name
    /// stays as it was.
    #[test]
    fn save_part_default_name_never_replaces_a_file() {
        let dir = folder("save-part-taken");
        let (mut s, plate, _) = assembly();
        run(&mut s, "file.save", json!({"path": dir.join("asm.sc")}));
        std::fs::write(dir.join("Plate.scprt"), b"another part").unwrap();
        let e = s.execute("component.save_part", &json!({"component": "Plate"})).unwrap_err().to_string();
        assert!(e.contains("already there"), "{e}");
        assert_eq!(std::fs::read(dir.join("Plate.scprt")).unwrap(), b"another part");
        assert!(!s.doc.links.contains_key(&plate));
        // A path of the caller's own choosing is written, as Save As writes it.
        run(&mut s, "component.save_part", json!({"component": "Plate", "path": dir.join("Plate.scprt")}));
        assert!(s.doc.links.contains_key(&plate));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A part file the design links is another component's source: a new part is never written
    /// over it, and Split into Part Files gives the new part a name of its own.
    #[test]
    fn a_linked_part_file_is_never_written_over() {
        let dir = folder("linked-taken");
        let (mut s, _, other) = assembly();
        run(&mut s, "file.save", json!({"path": dir.join("asm.sc")}));
        run(&mut s, "component.save_part", json!({"component": "Plate"}));
        let part = std::fs::read(dir.join("Plate.scprt")).unwrap();
        for command in ["component.extract", "component.save_part"] {
            let e = s.execute(command, &json!({"component": other, "path": dir.join("Plate.scprt")})).unwrap_err().to_string();
            assert!(e.contains("a file this design links"), "{command}: {e}");
        }
        assert_eq!(std::fs::read(dir.join("Plate.scprt")).unwrap(), part);

        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "NewBody"}));
        let out = run(&mut s, "component.split_all", json!({"overwrite": true}));
        assert_eq!(out["parts"][1]["path"], dir.join("Plate (2).scprt").to_str().unwrap(), "{out}");
        assert_eq!(std::fs::read(dir.join("Plate.scprt")).unwrap(), part);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A link to the design's own file is that file under another name.
    #[cfg(unix)]
    #[test]
    fn a_part_is_never_written_over_the_design_through_a_link() {
        let dir = folder("own-alias");
        let (mut s, plate, _) = assembly();
        run(&mut s, "file.save", json!({"path": dir.join("asm.sc")}));
        let design = std::fs::read(dir.join("asm.sc")).unwrap();
        std::os::unix::fs::symlink(dir.join("asm.sc"), dir.join("alias.sc")).unwrap();
        let e = s.execute("component.extract", &json!({"component": plate, "path": dir.join("alias.sc")})).unwrap_err().to_string();
        assert!(e.contains("this design's own"), "{e}");
        assert_eq!(std::fs::read(dir.join("asm.sc")).unwrap(), design);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A dangling link is something already there too: Split into Part Files does not write
    /// through it unasked.
    #[cfg(unix)]
    #[test]
    fn split_all_does_not_write_through_a_dangling_link() {
        let dir = folder("split-dangling");
        let (mut s, _, _) = assembly();
        run(&mut s, "file.save", json!({"path": dir.join("asm.sc")}));
        std::os::unix::fs::symlink(dir.join("elsewhere.scprt"), dir.join("Plate.scprt")).unwrap();
        let e = s.execute("component.split_all", &json!({})).unwrap_err().to_string();
        assert!(e.contains("already there"), "{e}");
        assert!(!dir.join("elsewhere.scprt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Part designs built on this thread: one per extraction, and one per component alike that
    // the search for identical copies builds.
    thread_local! {
        pub(super) static PART_DESIGNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    // Bodies `touched` read on this thread to find bodies by name.
    thread_local! {
        pub(super) static BODIES_INDEXED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// `n` boxes, each in a component of its own, moved apart: all alike, or each one taller.
    fn alike_boxes(n: usize, alike: bool) -> Session {
        let mut s = Session::default();
        for i in 0..n {
            run(&mut s, "component.activate", json!({"component": 0}));
            let made = run(&mut s, "component.create", json!({"name": format!("P{i}"), "grounded": false}));
            let height = if alike { 10 } else { 10 + i };
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": height, "body_name": format!("Body{i}")}));
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "occurrence.move", json!({"occurrence": made["occurrence"], "translate": [20 * i, 0, 0]}));
        }
        s
    }

    /// Split into Part Files as it was before #28831: `component.extract`, identical copies
    /// searched, for each top-level component in turn. Its parts, warnings and copies.
    fn split_finding_copies(s: &mut Session, dir: &Path) -> (Vec<Value>, Vec<String>, Vec<Value>) {
        let chosen: Vec<(u64, String)> = s.doc.components.iter().filter(|c| c.id != 0 && c.parent == 0).map(|c| (c.id, c.name.clone())).collect();
        let (mut parts, mut warnings, mut copies) = (Vec::new(), Vec::new(), Vec::new());
        for (component, name) in chosen {
            let path = dir.join(format!("{name}.scprt")).to_string_lossy().into_owned();
            let done = run(s, "component.extract", json!({"component": component, "path": path}));
            warnings.extend(done["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|w| format!("{name}: {w}")));
            copies.push(done["copies"].clone());
            parts.push(json!({"component": component, "name": name, "path": path}));
        }
        (parts, warnings, copies)
    }

    /// Split into Part Files builds one part design per part, where searching each part's
    /// identical copies built one more for every part alike still in the design (#28831), and
    /// splits as before: the same parts, warnings and design, and part files with the same
    /// content.
    #[test]
    fn split_all_builds_no_part_design_for_copies_and_splits_as_before() {
        let n = 4;
        for alike in [true, false] {
            let dir = folder(if alike { "split-alike" } else { "split-unlike" });
            let mut s = alike_boxes(n, alike);
            PART_DESIGNS.with(|c| c.set(0));
            let out = run(&mut s, "component.split_all", json!({"folder": dir, "overwrite": true}));
            let built = PART_DESIGNS.with(std::cell::Cell::get);
            // Each part file's document.json and other authored parts, as a link fingerprints
            // them: each save writes its caches anew, so the bytes of two saves can differ.
            let read = |s: &Session| {
                s.doc.links.values().map(|l| solidcraft_io::design_content_sha256(&std::fs::read(&l.path).unwrap()).unwrap()).collect::<Vec<_>>()
            };
            let files = read(&s);

            let mut old = alike_boxes(n, alike);
            PART_DESIGNS.with(|c| c.set(0));
            let (parts, warnings, copies) = split_finding_copies(&mut old, &dir);
            let built_before = PART_DESIGNS.with(std::cell::Cell::get);
            assert_eq!(out["parts"], json!(parts), "{out}");
            assert_eq!(out["warnings"], json!(warnings), "{out}");
            assert!(*s.doc == *old.doc, "alike: {alike}");
            assert_eq!(files.len(), n);
            assert!(files == read(&old), "alike: {alike}");

            assert_eq!(built, n, "alike: {alike}");
            if alike {
                // The first part has the three others as copies; each later one, those left.
                assert_eq!(copies.iter().map(|c| c.as_array().unwrap().len()).collect::<Vec<_>>(), [3, 2, 1, 0]);
                assert_eq!(built_before, 10);
            } else {
                assert!(copies.iter().all(|c| c == &json!([])));
                assert_eq!(built_before, n);
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// `touched` as it was before #29891: each name searched for along the state, the bodies it
    /// read added to `read`.
    fn touched_by_search(doc: &Document, before: &ModelState, after: &ModelState, read: &mut usize) -> BTreeSet<String> {
        fn find<'a>(state: &'a ModelState, name: &str, read: &mut usize) -> Option<&'a ModelBody> {
            let mut seen = 0;
            let found = state.bodies.iter().find(|b| {
                seen += 1;
                b.name == name
            });
            *read += seen;
            found
        }
        let mut out = BTreeSet::new();
        for b in &before.bodies {
            if find(after, &b.name, read).is_none() {
                out.insert(b.name.clone());
            }
        }
        for b in &after.bodies {
            let same =
                find(before, &b.name, read).is_some_and(|old| old.body.same(&b.body) && doc.model_body_component(old) == doc.model_body_component(b));
            if !same {
                out.insert(b.name.clone());
            }
        }
        out
    }

    /// `n` boxes built at the root, then each moved into a component of its own: checking a
    /// component goes back over the whole timeline for the feature that built its body.
    fn parts_from_bodies(n: usize) -> Session {
        let mut s = Session::default();
        for k in 0..n {
            run(&mut s, "solid.box", json!({"length": 8 + k, "width": 8, "height": 8, "corner": [12 * k, 0, 0], "body_name": format!("B{k}")}));
        }
        let bodies: Vec<String> = (0..n).map(|k| format!("B{k}")).collect();
        run(&mut s, "component.from_bodies", json!({"bodies": bodies}));
        s
    }

    /// Bodies found by name in one index per state are those the search along the state found:
    /// the same bodies touched along the timeline, between states out of order, and with two
    /// bodies of one name (the first counts); each body read once per call, not once per name.
    #[test]
    fn touched_finds_bodies_by_name_as_the_search_did_reading_each_once() {
        let n = 40;
        let s = parts_from_bodies(n);
        let empty = ModelState::default();
        let states: Vec<&ModelState> = std::iter::once(&empty).chain(s.model.results.iter().map(|r| &*r.state)).collect();
        let last = *states.last().unwrap();
        let mut twice = last.clone();
        twice.bodies.get_mut(1).unwrap().name = "B0".into();
        let along: Vec<(&ModelState, &ModelState)> = states.windows(2).map(|w| (w[0], w[1])).collect();

        // Along the timeline, as `history_from_outside` goes.
        let (mut searched, mut indexed) = (0, 0);
        for (before, after) in &along {
            BODIES_INDEXED.with(|c| c.set(0));
            assert_eq!(touched(&s.doc, before, after), touched_by_search(&s.doc, before, after, &mut searched));
            indexed += BODIES_INDEXED.with(std::cell::Cell::get);
        }
        assert!(searched >= 8 * indexed, "{searched} bodies read searching, {indexed} indexed");

        let mut others: Vec<(&ModelState, &ModelState)> = along.iter().map(|(a, b)| (*b, *a)).collect();
        others.extend([(last, &twice), (&twice, last), (&twice, &twice), (&empty, &twice), (&twice, &empty), (states[n / 2], last)]);
        for (before, after) in others {
            assert_eq!(touched(&s.doc, before, after), touched_by_search(&s.doc, before, after, &mut 0));
        }
        // Every part can go, as before.
        for c in s.doc.components.iter().filter(|c| c.id != 0) {
            assert_eq!(s.extract_refusal(c.id), None, "{}", c.name);
        }
    }

    /// Break Link brings the history in when a feature of this design picked a face or edge of the
    /// linked body: the feature's face and edge names follow the faces to the history's names, and
    /// a named selection of the faces still finds them. Undo and Redo of it, and a reopened design,
    /// agree with the live one.
    #[test]
    fn break_link_keeps_the_history_when_a_feature_picked_a_linked_face_or_edge() {
        let dir = folder("break-link-picks");
        let src = dir.join("src.sc");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
        run(&mut part, "file.save", json!({"path": src}));
        let picks = [
            ("solid.hole", json!({"position": [120, 15, 20], "direction": [0, 0, -1], "diameter": 6, "depth": 8})),
            ("solid.fillet", json!({"edges": [[120, 0, 20]], "radius": 2})),
            ("solid.chamfer", json!({"edges": [[120, 0, 20]], "distance": 2})),
            ("solid.shell", json!({"faces": [[120, 15, 20]], "thickness": 2})),
        ];
        for (id, params) in picks {
            let mut s = Session::default();
            let linked = run(&mut s, "component.insert_design", json!({"path": src, "name": "A", "translate": [100, 0, 0]}));
            let comp = linked["component"].as_u64().unwrap();
            run(&mut s, id, params);
            let face = {
                let st = s.world_state().unwrap();
                let b = &st.bodies[0];
                let i = solidcraft_doc::appearance::face_index_at(b, Vec3::new(105.0, 5.0, 0.0)).unwrap();
                json!({"type": "face", "body": b.name, "index": i, "point": [105, 5, 0]})
            };
            run(&mut s, "named_selection.save", json!({"name": "Top", "items": [face]}));
            let before = volumes(&s);
            let out = run(&mut s, "component.break_link", json!({"component": comp}));
            assert_eq!(out["history"], true, "{id}: {out}");
            assert_eq!(volumes(&s), before, "{id}");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{id}");
            let applied = run(&mut s, "named_selection.apply", json!({"selection": "Top"}));
            assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(1), Some(0)), "{id}: {applied}");
            let features: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.links.len(), 1, "{id}");
            assert_eq!(volumes(&s), before, "{id}: undone");
            run(&mut s, "edit.redo", json!({}));
            assert_eq!((s.doc.links.len(), volumes(&s)), (0, before.clone()), "{id}: redone");
            let file = dir.join("after.sc");
            run(&mut s, "file.save", json!({"path": file}));
            let mut reopened = Session::default();
            run(&mut reopened, "doc.open", json!({"path": file}));
            assert_eq!(volumes(&reopened), before, "{id}: reopened");
            assert_eq!(reopened.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>(), features, "{id}: reopened");
            assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{id}: reopened");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Saves Rig > Plate in `dir`, the plate a box of 40 x 20 x 5 mm from the origin (4000 mm³
    /// about (20, 10, 2.5)), with what `more` does at the root, and inserts it as Linked.
    fn insert_rig(dir: &Path, more: &[(&str, Value)]) -> (Session, u64) {
        let file = dir.join("rig.sc");
        save_rig(&file, more);
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": file, "name": "Linked"}))["component"].as_u64().unwrap();
        (s, comp)
    }

    fn save_rig(file: &Path, more: &[(&str, Value)]) {
        let mut part = Session::default();
        run(&mut part, "component.create", json!({"name": "Rig", "grounded": false}));
        run(&mut part, "component.create", json!({"name": "Plate", "grounded": false}));
        run(&mut part, "solid.box", json!({"length": 40, "width": 20, "height": 5, "body_name": "PB"}));
        run(&mut part, "component.activate", json!({"component": "root"}));
        for (id, params) in more {
            run(&mut part, id, params.clone());
        }
        run(&mut part, "file.save", json!({"path": file}));
    }

    /// A second Plate in Rig, 50 mm along Y.
    fn second_plate() -> (&'static str, Value) {
        ("occurrence.copy", json!({"component": "Plate", "translate": [0, 50, 0]}))
    }

    /// What [`shapes`] gives for a plate about each of `centres` (x, y), in mm: 4000 mm³, the
    /// middle of its height at 2.5 mm.
    fn plates(centres: &[(i64, i64)]) -> Vec<[i64; 4]> {
        let mut out: Vec<[i64; 4]> = centres.iter().map(|(x, y)| [4000, x * 100, y * 100, 250]).collect();
        out.sort_unstable();
        out
    }

    /// A link has a body for each placement of a part, the history one body with as many
    /// placements: Break Link took the second for a body the history doesn't build (#39552).
    #[test]
    fn break_link_keeps_the_history_of_a_part_placed_more_than_once() {
        let dir = folder("break-link-placements");
        let rect = json!({"components": ["Plate"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 30, "name": "Pat"});
        // By hand from the plate about (20, 10): moved 50 along Y; mirrored in XZ (y to -y); 30
        // apart along Y; turned by 90° about Z ((x, y) to (-y, x)); 50 along Y and 200 along X.
        let cases = [
            ("copy", vec![second_plate()], vec![(20, 10), (20, 60)]),
            ("mirror", vec![("component.mirror", json!({"components": ["Plate:1"], "plane": "XZ"}))], vec![(20, 10), (20, -10)]),
            ("rectangular", vec![("solid.pattern.rectangular", rect.clone())], vec![(20, 10), (20, 40), (20, 70)]),
            (
                "circular",
                vec![("solid.pattern.circular", json!({"components": ["Plate"], "axis": "Z", "count": 4}))],
                vec![(20, 10), (-10, 20), (-20, -10), (10, -20)],
            ),
            (
                "suppressed pattern",
                vec![("solid.pattern.rectangular", rect), ("timeline.suppress", json!({"feature": "Pat", "suppressed": true}))],
                vec![(20, 10)],
            ),
            (
                "twice in twice",
                vec![second_plate(), ("occurrence.copy", json!({"component": "Rig", "translate": [200, 0, 0]}))],
                vec![(20, 10), (20, 60), (220, 10), (220, 60)],
            ),
        ];
        for (case, more, centres) in cases {
            let want = plates(&centres);
            let (mut s, comp) = insert_rig(&dir, &more);
            assert_eq!(shapes(&s), want, "{case}: linked");
            let out = run(&mut s, "component.break_link", json!({"component": comp}));
            assert_eq!((&out["history"], &out["warnings"]), (&json!(true), &json!([])), "{case}: {out}");
            assert!(s.doc.links.is_empty(), "{case}");
            assert_eq!(shapes(&s), want, "{case}");
            assert_eq!(s.model.state().bodies.len(), 1, "{case}: one plate, however often it is placed");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{case}");
            let file = dir.join("after.sc");
            run(&mut s, "file.save", json!({"path": file}));
            let mut reopened = Session::default();
            run(&mut reopened, "doc.open", json!({"path": file}));
            assert_eq!(shapes(&reopened), want, "{case}: reopened");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!((s.doc.links.len(), shapes(&s)), (1, want.clone()), "{case}: undone");
            run(&mut s, "edit.redo", json!({}));
            assert_eq!((s.doc.links.len(), shapes(&s)), (0, want), "{case}: redone");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A drawing's dimension follows the plate the history builds; a balloon on a further placement
    /// of it, which has no body of its own any more, reads lost, and Break Link says so.
    #[test]
    fn break_link_of_a_part_placed_more_than_once_keeps_what_a_drawing_can_keep() {
        let dir = folder("break-link-placements-drawing");
        let (mut s, comp) = insert_rig(&dir, &[second_plate()]);
        let occ = s.doc.occurrences.iter().find(|o| o.component == comp).unwrap().id;
        run(&mut s, "drawing.create", json!({"name": "Drawing"}));
        run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1"}));
        let edge = |at: [f64; 3]| json!({"point": at, "path": [occ]});
        run(&mut s, "drawing.dimension.add", json!({"view": "Top", "kind": {"length": {"edge": edge([20.0, 0.0, 5.0])}}}));
        run(&mut s, "drawing.balloon.add", json!({"view": "Top", "edge": edge([20.0, 50.0, 5.0]), "at": [30, 20]}));
        let lost = |s: &mut Session| check_kinds(s).into_iter().filter(|k| k == "lost").count();
        assert_eq!(lost(&mut s), 0);
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["history"], true, "{out}");
        let warnings = out["warnings"].as_array().unwrap();
        assert!(matches!(&warnings[..], [w] if w.as_str().is_some_and(|w| w.contains("1 reference of drawing `Drawing`"))), "{out}");
        assert_eq!(lost(&mut s), 1, "only the balloon on the second placement");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The configurations of a design that places its plate twice come in with the history (#36025),
    /// and their material column goes by the name the plate has here, where another body is `PB`.
    #[test]
    fn break_link_brings_the_configurations_of_a_part_placed_more_than_once() {
        let dir = folder("break-link-placements-configurations");
        let file = dir.join("rig.sc");
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "w", "expression": "20 mm"}));
        run(&mut part, "component.create", json!({"name": "Plate", "grounded": false}));
        run(&mut part, "solid.box", json!({"length": 40, "width": "w", "height": 5, "body_name": "PB"}));
        run(&mut part, "component.activate", json!({"component": "root"}));
        run(&mut part, "occurrence.copy", json!({"component": "Plate", "translate": [0, 50, 0]}));
        run(&mut part, "config.configure", json!({"params": ["w"], "materials": ["PB"]}));
        run(&mut part, "config.row", json!({"name": "Wide", "values": {"param:w": "30 mm", "material:PB": "Steel"}}));
        run(&mut part, "file.save", json!({"path": file}));

        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 7, "width": 7, "height": 7, "body_name": "PB"}));
        let comp = run(&mut s, "component.insert_design", json!({"path": file, "configuration": "Wide"}))["component"].as_u64().unwrap();
        // This design's cube of 343 mm³; by hand 40 x 30 x 5 mm about (20, 15), and 50 along Y.
        let wide = vec![[343, 350, 350, 350], [6000, 2000, 1500, 250], [6000, 2000, 6500, 250]];
        assert_eq!(shapes(&s), wide, "linked");
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!((&out["history"], &out["warnings"], &out["notices"]), (&json!(true), &json!([]), &json!([])), "{out}");
        assert_eq!(shapes(&s), wide);
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).filter(|name| name != "PB").collect();
        assert_eq!(names.len(), 1, "one plate, however often it is placed: {names:?}");
        assert_eq!(s.doc.configs.columns, [Column::Param("w".into()), Column::Material(names[0].clone())]);
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert_eq!(shapes(&s), [vec![[343, 350, 350, 350]], plates(&[(20, 10), (20, 60)])].concat());
        run(&mut s, "config.activate", json!({"row": "Wide"}));
        assert_eq!(shapes(&s), wide);
        assert_eq!(s.doc.materials.get(&names[0]).map(String::as_str), Some("Steel"));
        assert_eq!(s.doc.materials.get("PB"), None, "this design's own cube keeps its material");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same with the link placed twice here, away from where it was inserted, beside a body
    /// of this design that has the plate's name; and through a design that links the rig.
    #[test]
    fn break_link_keeps_the_history_of_a_part_placed_more_than_once_wherever_the_link_is() {
        let dir = folder("break-link-placed-placements");
        insert_rig(&dir, &[second_plate()]);
        let mut middle = Session::default();
        run(&mut middle, "component.insert_design", json!({"path": dir.join("rig.sc"), "name": "Inner"}));
        run(&mut middle, "file.save", json!({"path": dir.join("middle.sc")}));
        for file in ["rig.sc", "middle.sc"] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 7, "width": 7, "height": 7, "body_name": "PB"}));
            let linked = run(&mut s, "component.insert_design", json!({"path": dir.join(file), "name": "Linked", "translate": [100, 0, 0]}));
            run(&mut s, "occurrence.copy", json!({"component": "Linked", "translate": [100, 0, 0]}));
            // The two plates 100 and 200 mm along X, and this design's cube of 343 mm³.
            let mut want = plates(&[(120, 10), (120, 60), (220, 10), (220, 60)]);
            want.insert(0, [343, 350, 350, 350]);
            assert_eq!(shapes(&s), want, "{file}: linked");
            let out = run(&mut s, "component.break_link", json!({"component": linked["component"]}));
            assert_eq!((&out["history"], &out["warnings"]), (&json!(true), &json!([])), "{file}: {out}");
            assert_eq!(shapes(&s), want, "{file}");
            assert_eq!(s.model.state().bodies.len(), 2, "{file}: the cube and one plate");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A further placement that is hidden stays the hidden one under its new name, and one the
    /// linked design's configuration suppresses does not appear.
    #[test]
    fn break_link_keeps_a_hidden_and_a_suppressed_placement_out_of_sight() {
        let dir = folder("break-link-hidden-placement");
        let (mut s, comp) = insert_rig(&dir, &[second_plate()]);
        let hidden = |s: &Session| -> Vec<i64> { centroids(s).into_iter().filter(|(name, _)| !s.body_visible(name)).map(|(_, c)| c[1]).collect() };
        let second = centroids(&s).into_iter().find(|(_, c)| c[1] == 60_000).unwrap().0;
        run(&mut s, "browser.visibility", json!({"items": [second], "visible": false}));
        assert_eq!(hidden(&s), [60_000]);
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["history"], true, "{out}");
        assert_eq!(hidden(&s), [60_000]);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(hidden(&s), [60_000], "undone");

        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": dir.join("rig.sc")}));
        let id = part.doc.occurrences.iter().find(|o| o.name == "Plate:2").unwrap().id;
        run(&mut part, "config.configure", json!({"occurrences": [id]}));
        run(&mut part, "config.row", json!({"name": "Default", "values": {format!("suppress_occurrence:{id}"): true}}));
        // Editing a row doesn't apply it, not even the active one's.
        run(&mut part, "config.activate", json!({"row": "Default"}));
        assert_eq!(shapes(&part), plates(&[(20, 10)]), "suppressed in the part");
        run(&mut part, "file.save", json!({"path": dir.join("rig.sc")}));
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": dir.join("rig.sc")}))["component"].as_u64().unwrap();
        assert_eq!(shapes(&s), plates(&[(20, 10)]));
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["history"], true, "{out}");
        assert!(out["notices"].to_string().contains("Plate:2"), "{out}");
        assert_eq!(shapes(&s), plates(&[(20, 10)]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A joint of this design on a further placement's face can't name that face on the link's
    /// component any more: it stays where it was, and Break Link says so. The colours a further
    /// placement had of its own are said to go, as its body is the first one's now.
    #[test]
    fn break_link_holds_a_joint_on_a_further_placement_where_it_was() {
        let dir = folder("break-link-placement-joint");
        let (mut s, comp) = insert_rig(&dir, &[second_plate()]);
        let second = centroids(&s).into_iter().find(|(_, c)| c[1] == 60_000).unwrap().0;
        run(&mut s, "material.assign", json!({"bodies": [second], "material": "Steel"}));
        run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "Pin"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let occurrence = |s: &Session, name: &str| s.doc.occurrences.iter().find(|o| o.name == name).unwrap().id;
        let (linked, pin) = (occurrence(&s, "Linked:1"), occurrence(&s, "Pin:1"));
        // The middle of the second plate's top face, and of the pin's bottom.
        run(
            &mut s,
            "joint.create",
            json!({"name": "Hold", "type": "rigid", "a": {"occurrence": linked, "face": [20, 60, 5]}, "b": {"occurrence": pin, "face": [2, 2, 0]}}),
        );
        let before = shapes(&s);
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["history"], true, "{out}");
        let said = out["warnings"].to_string();
        assert!(said.contains("joint Hold stays where it is, as a frame") && said.contains("PB (Rig:1/Plate:2) (as PB: material"), "{out}");
        let joint = run(&mut s, "joint.inspect", json!({"joint": "Hold"}));
        assert_eq!((&joint["joints"][0]["a"]["resolves"], &joint["joints"][0]["errors"]), (&json!(true), &json!([])), "{joint}");
        run(&mut s, "joint.solve", json!({}));
        assert_eq!(shapes(&s), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A pattern places all its copies again, from the placement it copies. When the linked design's
    /// configuration suppresses that one, or a copy, the history comes in without the pattern, and
    /// the plates shown stay where they are.
    #[test]
    fn break_link_keeps_the_copies_of_a_pattern_a_configuration_suppresses_a_placement_of() {
        let dir = folder("break-link-suppressed-seed");
        // By hand from the plate about (20, 10): three in all, 30 apart along Y; those again 60
        // along X; or the plate 50 along Y copied twice, 60 apart along X.
        let along_y = [("Plate:1", (20, 10)), ("Plate:2", (20, 40)), ("Plate:3", (20, 70))];
        let along_x = [("Plate:1", (20, 10)), ("Plate:2", (20, 60)), ("Plate:3", (80, 60)), ("Plate:4", (140, 60))];
        let both = [along_y[0], along_y[1], along_y[2], ("Plate:4", (80, 10)), ("Plate:5", (80, 40)), ("Plate:6", (80, 70))];
        let again = ("solid.pattern.rectangular", json!({"features": ["Pat"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60, "name": "Again"}));
        let off = ("timeline.suppress", json!({"feature": "Pat", "suppressed": true}));
        let cases = [
            ("the first", false, None, "Plate:1", &along_y[..]),
            ("a copy", false, None, "Plate:2", &along_y[..]),
            ("the one picked", true, None, "Plate:2", &along_x[..]),
            ("a copy of the one picked", true, None, "Plate:3", &along_x[..]),
            ("a pattern of the pattern", false, Some(again), "Plate:2", &both[..]),
            ("a suppressed pattern", true, Some(off), "Plate:2", &along_x[..2]),
        ];
        for (case, picked, more_steps, gone, all) in cases {
            let more = if picked { vec![second_plate()] } else { Vec::new() };
            save_rig(&dir.join("rig.sc"), &more);
            let mut part = Session::default();
            run(&mut part, "doc.open", json!({"path": dir.join("rig.sc")}));
            let placement = |s: &Session, name: &str| s.doc.occurrences.iter().find(|o| o.name == name).unwrap().id;
            if picked {
                let path = [placement(&part, "Rig:1"), placement(&part, "Plate:2")];
                run(
                    &mut part,
                    "solid.pattern.rectangular",
                    json!({"occurrences": [path], "dir1": [1, 0, 0], "count1": 3, "spacing1": 60, "name": "Pat"}),
                );
            } else {
                run(
                    &mut part,
                    "solid.pattern.rectangular",
                    json!({"components": ["Plate"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 30, "name": "Pat"}),
                );
            }
            if let Some((command, params)) = more_steps {
                run(&mut part, command, params);
            }
            let id = placement(&part, gone);
            let everywhere: Vec<(i64, i64)> = all.iter().map(|(_, at)| *at).collect();
            assert_eq!(shapes(&part), plates(&everywhere), "{case}: in the part");
            run(&mut part, "config.configure", json!({"occurrences": [id]}));
            run(&mut part, "config.row", json!({"name": "Default", "values": {format!("suppress_occurrence:{id}"): true}}));
            run(&mut part, "config.activate", json!({"row": "Default"}));
            run(&mut part, "file.save", json!({"path": dir.join("rig.sc")}));

            let left: Vec<(i64, i64)> = all.iter().filter(|(name, _)| *name != gone).map(|(_, at)| *at).collect();
            let want = plates(&left);
            let mut s = Session::default();
            let comp = run(&mut s, "component.insert_design", json!({"path": dir.join("rig.sc")}))["component"].as_u64().unwrap();
            assert_eq!(shapes(&s), want, "{case}: linked");
            let out = run(&mut s, "component.break_link", json!({"component": comp}));
            assert_eq!((&out["history"], &out["warnings"]), (&json!(true), &json!([])), "{case}: {out}");
            let said = out["notices"].to_string();
            assert!(said.contains(&format!("placement {gone} was left out")) && said.contains("pattern Pat was left out"), "{case}: {out}");
            assert_eq!(shapes(&s), want, "{case}");
            assert_eq!(s.model.state().bodies.len(), 1, "{case}: one plate, however often it is placed");
            // Built again from the file, they are still there.
            run(&mut s, "file.save", json!({"path": dir.join("after.sc")}));
            let mut reopened = Session::default();
            run(&mut reopened, "doc.open", json!({"path": dir.join("after.sc")}));
            assert_eq!(shapes(&reopened), want, "{case}: reopened");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!((s.doc.links.len(), shapes(&s)), (1, want), "{case}: undone");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A pattern whose spacing another part of the linked design reads can't be left out: its
    /// history is refused, and the link and its bodies stay.
    #[test]
    fn break_link_leaves_no_pattern_out_that_a_parameter_reads() {
        let dir = folder("break-link-read-pattern");
        save_rig(
            &dir.join("rig.sc"),
            &[("solid.pattern.rectangular", json!({"components": ["Plate"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 30, "name": "Pat"}))],
        );
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": dir.join("rig.sc")}));
        let spacing = part.doc.features.iter().find(|f| f.name == "Pat").unwrap().param_names[1].clone();
        run(&mut part, "parameters.add", json!({"name": "gap", "expression": spacing}));
        run(&mut part, "solid.box", json!({"length": "gap", "width": 4, "height": 4, "corner": [300, 0, 0], "body_name": "Pin"}));
        let id = part.doc.occurrences.iter().find(|o| o.name == "Plate:2").unwrap().id;
        run(&mut part, "config.configure", json!({"occurrences": [id]}));
        run(&mut part, "config.row", json!({"name": "Default", "values": {format!("suppress_occurrence:{id}"): true}}));
        run(&mut part, "config.activate", json!({"row": "Default"}));
        run(&mut part, "file.save", json!({"path": dir.join("rig.sc")}));
        // The first and third plate, and the pin of 30 x 4 x 4 mm, 300 along X.
        let mut want = plates(&[(20, 10), (20, 70)]);
        want.insert(0, [480, 31_500, 200, 200]);
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": dir.join("rig.sc")}))["component"].as_u64().unwrap();
        assert_eq!(shapes(&s), want, "linked");
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["history"], false, "{out}");
        assert!(out["warnings"].to_string().contains("couldn't be brought in"), "{out}");
        assert_eq!(shapes(&s), want);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// All that a further placement had set on it goes with its name, so Break Link says what: here
    /// each thing that is set by body name, on the second plate alone, then on the first alone.
    #[test]
    fn break_link_says_what_was_set_on_one_placement_of_a_part() {
        let dir = folder("break-link-placement-records");
        for on_second in [true, false] {
            let (mut s, comp) = insert_rig(&dir, &[second_plate()]);
            let (body, y) = if on_second { ("PB (Rig:1/Plate:2)", 60) } else { ("PB", 10) };
            run(&mut s, "body.mass", json!({"body": body, "include": false}));
            run(&mut s, "body.collision", json!({"body": body, "shape": "none"}));
            run(&mut s, "body.print_face", json!({"body": body, "point": [20, y, 0]}));
            run(&mut s, "config.configure", json!({"materials": [body]}));
            let out = run(&mut s, "component.break_link", json!({"component": comp}));
            assert_eq!(out["history"], true, "{out}");
            let said = out["warnings"].to_string();
            for what in ["PB (Rig:1/Plate:2) (as PB: ", "left out of the mass", "collision shape", "print face", "configuration columns"] {
                assert!(said.contains(what), "second {on_second}, {what}: {out}");
            }
            assert!(!said.contains("appearance") && !said.contains("plastic rule"), "{out}");

            // A body left out of the mass takes no given one, so that is set apart.
            let (mut s, comp) = insert_rig(&dir, &[second_plate()]);
            run(&mut s, "body.mass", json!({"body": body, "mass": 2.0}));
            let out = run(&mut s, "component.break_link", json!({"component": comp}));
            assert!(out["warnings"].to_string().contains("PB (Rig:1/Plate:2) (as PB: given mass)"), "second {on_second}: {out}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two placements painted alike have nothing to say, wherever on the face each was picked; and
    /// the last look given to a face is the one it shows, so the same two in the other order differ.
    #[test]
    fn break_link_compares_the_looks_the_faces_of_two_placements_show() {
        let dir = folder("break-link-placement-paint");
        let (red, blue) = (json!([255, 0, 0]), json!([0, 0, 255]));
        let second = "PB (Rig:1/Plate:2)";
        // All on the top faces, 5 mm up: the first plate's about (20, 10), the second's about (20, 60).
        let cases = [
            ("other spots", vec![("PB", 10, 10, &red), (second, 30, 60, &red)], true),
            ("painted over", vec![("PB", 10, 10, &red), ("PB", 30, 10, &blue), (second, 30, 60, &blue)], true),
            ("other order", vec![("PB", 10, 10, &red), ("PB", 30, 10, &blue), (second, 30, 60, &blue), (second, 10, 60, &red)], false),
            ("other look", vec![("PB", 10, 10, &red), (second, 10, 60, &blue)], false),
            ("one alone", vec![(second, 10, 60, &red)], false),
        ];
        for (case, paints, alike) in cases {
            let (mut s, comp) = insert_rig(&dir, &[second_plate()]);
            for (body, x, y, color) in paints {
                run(&mut s, "appearance.assign", json!({"faces": [{"body": body, "point": [x, y, 5]}], "color": color}));
            }
            let out = run(&mut s, "component.break_link", json!({"component": comp}));
            assert_eq!(out["history"], true, "{case}: {out}");
            if alike {
                assert_eq!(out["warnings"], json!([]), "{case}: {out}");
            } else {
                assert!(out["warnings"].to_string().contains("PB (Rig:1/Plate:2) (as PB: face appearances)"), "{case}: {out}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same set on both placements is still set on both, so there is nothing to say; and an
    /// intended contact with the second plate is still with that one.
    #[test]
    fn break_link_keeps_an_intended_contact_with_a_further_placement() {
        let dir = folder("break-link-placement-contact");
        let (mut s, comp) = insert_rig(&dir, &[second_plate()]);
        let second = "PB (Rig:1/Plate:2)";
        run(&mut s, "body.mass", json!({"body": "PB", "include": false}));
        run(&mut s, "body.mass", json!({"body": second, "include": false}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 60, 5], "body_name": "Pin"}));
        run(&mut s, "assembly.intended_contact.add", json!({"a": second, "b": "Pin", "reason": "press fit"}));
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!((&out["history"], &out["warnings"]), (&json!(true), &json!([])), "{out}");
        let listed = run(&mut s, "assembly.intended_contact.list", json!({}));
        let (a, b) = (&listed["contacts"][0]["a"], &listed["contacts"][0]["b"]);
        assert_eq!((&a["found"], &b["found"], &b["name"]), (&json!(true), &json!(true), &json!("Pin")), "{listed}");
        // The second plate's middle is 60 mm along Y.
        assert_eq!(centroids(&s)[a["name"].as_str().unwrap()][1], 60_000, "{listed}");
        run(&mut s, "edit.undo", json!({}));
        let listed = run(&mut s, "assembly.intended_contact.list", json!({}));
        assert_eq!((&listed["contacts"][0]["a"]["name"], &listed["contacts"][0]["a"]["found"]), (&json!(second), &json!(true)), "undone: {listed}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two linked bodies whose names were exchanged here: each keeps its name, and what is set on
    /// it, though the history gives that name to the other. For parts placed once, and beside one
    /// placed twice.
    #[test]
    fn break_link_keeps_what_is_set_on_bodies_whose_names_were_exchanged() {
        let dir = folder("break-link-exchanged-names");
        let cube = ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Cube"}));
        for more in [vec![cube.clone()], vec![second_plate(), cube]] {
            let (mut s, comp) = insert_rig(&dir, &more);
            for (from, to) in [("PB", "T"), ("Cube", "PB"), ("T", "Cube")] {
                run(&mut s, "body.rename", json!({"body": from, "name": to}));
            }
            // The first plate is called Cube now, and the cube PB.
            run(&mut s, "material.assign", json!({"bodies": ["Cube"], "material": "Steel"}));
            run(&mut s, "body.mass", json!({"body": "PB", "include": false}));
            run(&mut s, "browser.visibility", json!({"items": ["PB"], "visible": false}));
            let (vol, before) = (volumes(&s), shapes(&s));
            let out = run(&mut s, "component.break_link", json!({"component": comp}));
            assert_eq!(out["history"], true, "{out}");
            assert_eq!(shapes(&s), before);
            // 40 x 20 x 5 and 10 x 10 x 10 mm.
            assert_eq!((volumes(&s)["Cube"], volumes(&s)["PB"]), (4_000_000, 1_000_000));
            assert_eq!(s.doc.materials.get("Cube").map(String::as_str), Some("Steel"));
            assert_ne!(s.doc.materials.get("PB").map(String::as_str), Some("Steel"));
            assert!(s.doc.massless_bodies.contains("PB") && !s.doc.massless_bodies.contains("Cube"), "{:?}", s.doc.massless_bodies);
            assert!(!s.body_visible("PB") && s.body_visible("Cube"));
            run(&mut s, "edit.undo", json!({}));
            assert_eq!((s.doc.links.len(), volumes(&s)), (1, vol), "undone");
            assert!(!s.body_visible("PB") && s.body_visible("Cube"), "undone");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The first placement's name given to the second one here: the history still comes in, and
    /// each plate keeps its place.
    #[test]
    fn break_link_keeps_the_history_when_a_further_placement_has_the_parts_name() {
        let dir = folder("break-link-taken-name");
        let (mut s, comp) = insert_rig(&dir, &[second_plate()]);
        run(&mut s, "body.rename", json!({"body": "PB", "name": "Foo"}));
        run(&mut s, "body.rename", json!({"body": "PB (Rig:1/Plate:2)", "name": "PB"}));
        run(&mut s, "body.mass", json!({"body": "PB", "include": false}));
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["history"], true, "{out}");
        assert!(out["warnings"].to_string().contains("PB (as Foo: left out of the mass)"), "{out}");
        assert_eq!(shapes(&s), plates(&[(20, 10), (20, 60)]));
        assert_eq!(centroids(&s)["Foo"][1], 10_000);
        assert!(s.doc.massless_bodies.is_empty(), "{:?}", s.doc.massless_bodies);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A history that doesn't build the bodies shown is still refused: the second plate stands
    /// elsewhere in the file now, or this design cut it alone. The link's bodies stay.
    #[test]
    fn break_link_refuses_a_history_that_puts_a_further_placement_elsewhere() {
        let dir = folder("break-link-other-placement");
        for changed in [true, false] {
            let (mut s, comp) = insert_rig(&dir, &[second_plate()]);
            if changed {
                save_rig(&dir.join("rig.sc"), &[("occurrence.copy", json!({"component": "Plate", "translate": [0, 80, 0]}))]);
            } else {
                run(&mut s, "solid.hole", json!({"position": [20, 60, 5], "direction": [0, 0, -1], "diameter": 6, "depth": 3}));
            }
            let before = shapes(&s);
            let out = run(&mut s, "component.break_link", json!({"component": comp}));
            assert_eq!(out["history"], false, "changed {changed}: {out}");
            assert!(out["warnings"].to_string().contains("the history doesn't build body PB (Rig:1/Plate:2)"), "changed {changed}: {out}");
            assert_eq!(shapes(&s), before, "changed {changed}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A feature whose pick Break Link can't carry over says why, with its verb in agreement.
    #[test]
    fn break_link_names_the_cause_when_a_sketch_on_a_linked_face_stays_behind() {
        let dir = folder("break-link-sketch");
        let src = dir.join("src.sc");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
        run(&mut part, "file.save", json!({"path": src}));
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": src, "name": "A"}))["component"].as_u64().unwrap();
        run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}, "name": "OnTop"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [5, 5]}));
        run(&mut s, "solid.extrude", json!({"distance": 5}));
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        let warning = out["warnings"][0].as_str().unwrap_or_default();
        assert_eq!(out["history"], false, "{out}");
        assert!(warning.contains("OnTop, Extrude1 may depend on a face or edge of A that its history names differently"), "{warning}");
        assert!(warning.contains("and they would fail once the history comes in: delete them and redo them after Break Link"), "{warning}");
        // One feature: the verb and the pronouns are singular.
        let mut one = Session::default();
        let comp = run(&mut one, "component.insert_design", json!({"path": src, "name": "A"}))["component"].as_u64().unwrap();
        run(&mut one, "sketch.create", json!({"plane": {"face": [20, 15, 20]}, "name": "OnTop"}));
        let out = run(&mut one, "component.break_link", json!({"component": comp}));
        let warning = out["warnings"][0].as_str().unwrap_or_default();
        assert!(warning.contains(": OnTop may depend on a face or edge of A") && warning.contains("and it would fail"), "{warning}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Replace with Link brings no history in, so its refusal of a feature that would fail names
    /// no Break Link.
    #[test]
    fn replace_with_links_refusal_says_nothing_of_break_link() {
        let dir = folder("replace-refusal");
        let src = dir.join("plate.sc");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
        run(&mut part, "file.save", json!({"path": src}));
        let mut s = Session::default();
        let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}, "name": "OnTop"}));
        run(&mut s, "sketch.finish", json!({}));
        let err = s.execute("component.replace_with_link", &json!({"component": plate, "path": src})).unwrap_err().to_string();
        assert!(err.contains("OnTop depends on the history of Plate"), "{err}");
        assert!(!err.contains("Break Link"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Kept measurements (#39287) follow a part into a file of its own, onto the linked part that
    /// replaces it, and back into the design when the link is broken, each in its own placement.
    #[test]
    fn kept_measurements_follow_a_part_into_its_file_and_back() {
        let dir = folder("kept-measurements");
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
        let part = |s: &mut Session, name: &str| {
            let made = run(s, "component.create", json!({"name": name, "grounded": false}));
            run(
                s,
                "solid.box",
                json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": format!("{name} body")}),
            );
            run(s, "component.activate", json!({"component": 0}));
            (made["component"].clone(), made["occurrence"].clone())
        };
        // The first part is measured as a loose body, before it is a component.
        run(
            &mut s,
            "solid.box",
            json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "Part"}),
        );
        let loose = |kind: &str, body: &str, p: [f64; 3]| json!({"type": kind, "body": body, "at": p});
        let items = [loose("face", "Base", [10.0, 5.0, 5.0]), loose("face", "Part", [20.0, 5.0, 5.0])];
        run(&mut s, "measurement.add", json!({"value": "distance", "items": items}));
        let comp = run(&mut s, "component.from_bodies", json!({"bodies": ["Part"]}))["components"][0]["component"].clone();
        run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [30, 0, 0]}));
        let (twin, placed) = part(&mut s, "Twin");
        run(&mut s, "occurrence.move", json!({"occurrence": placed, "translate": [60, 0, 0], "capture": true}));
        // The gap from the base to the others too, and an edge, the volume and a face of them.
        let world = s.world_state().unwrap();
        let at = |x: f64| world.bodies.iter().find(|b| (b.body.exact_bounds().unwrap().min.x - x).abs() < 1e-6).unwrap().name.clone();
        let pick = |kind: &str, x: f64, p: [f64; 3]| json!({"type": kind, "body": at(x), "at": p});
        for x in [50.0, 80.0] {
            let items = [pick("face", 0.0, [10.0, 5.0, 5.0]), pick("face", x, [x, 5.0, 5.0])];
            run(&mut s, "measurement.add", json!({"value": "distance", "items": items}));
        }
        run(&mut s, "measurement.add", json!({"value": "length", "items": [pick("edge", 50.0, [55.0, 0.0, 10.0])]}));
        run(&mut s, "measurement.add", json!({"value": "volume", "items": [{"type": "body", "body": at(50.0)}]}));
        run(&mut s, "measurement.add", json!({"value": "area", "items": [pick("face", 80.0, [85.0, 5.0, 10.0])]}));
        #[track_caller]
        fn assert_same(s: &mut Session) {
            let list = run(s, "measurement.list", json!({}));
            let rows = list["measurements"].as_array().unwrap();
            let got: Vec<Option<f64>> = rows.iter().map(|m| ["mm", "mm2", "mm3"].iter().find_map(|k| m[*k].as_f64())).collect();
            let want = [10.0, 40.0, 70.0, 10.0, 1000.0, 100.0];
            assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.is_some_and(|g| (g - w).abs() < 1e-6)), "{list}");
        }
        assert_same(&mut s);
        run(&mut s, "component.extract", json!({"component": comp, "path": dir.join("part.sc")}));
        assert_same(&mut s);
        run(&mut s, "component.replace_with_link", json!({"component": twin, "with": comp}));
        assert_same(&mut s);
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["history"], true, "{out}");
        assert_same(&mut s);
        for _ in 0..3 {
            run(&mut s, "edit.undo", json!({}));
            assert_same(&mut s);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The number of each kept measurement, in the order they were kept (`None`: it is lost).
    fn kept_numbers(s: &mut Session) -> Vec<Option<f64>> {
        let list = run(s, "measurement.list", json!({}));
        let rows = list["measurements"].as_array().unwrap().iter().map(|m| {
            let n = ["mm", "mm2", "mm3"].iter().find_map(|k| m[*k].as_f64());
            assert_eq!(m["state"], if n.is_some() { "ok" } else { "lost" }, "{m}");
            n.map(|n| (n * 1e6).round() / 1e6)
        });
        rows.collect()
    }

    /// A body in two pieces is two bodies in the link, and neither is the one measured: its volume
    /// is lost and never that of the first piece. Its faces and edges are each on the piece that
    /// has them.
    #[test]
    fn a_kept_measurement_of_a_body_in_pieces_never_takes_one_piece_for_it() {
        let dir = folder("kept-pieces");
        let mut s = Session::default();
        let comp = run(&mut s, "component.create", json!({"name": "Part"}))["component"].clone();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Pair"}));
        run(&mut s, "solid.box", json!({"corner": [30, 0, 0], "length": 40, "width": 10, "height": 10, "operation": "join", "targets": ["Pair"]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let state = s.model.state();
        assert_eq!((state.bodies.len(), state.bodies[0].body.lumps().unwrap().len()), (1, 2), "one body in two pieces");
        let pick = |kind: &str, p: [f64; 3]| json!({"type": kind, "body": "Pair", "at": p});
        for (value, item) in [
            ("volume", json!({"type": "body", "body": "Pair"})),
            ("area", pick("face", [0.0, 5.0, 5.0])),
            ("area", pick("face", [50.0, 5.0, 10.0])),
            ("length", pick("edge", [50.0, 0.0, 10.0])),
        ] {
            run(&mut s, "measurement.add", json!({"value": value, "items": [item]}));
        }
        let all = [Some(5000.0), Some(100.0), Some(400.0), Some(40.0)];
        assert_eq!(kept_numbers(&mut s), all);
        run(&mut s, "component.extract", json!({"component": comp, "path": dir.join("part.sc")}));
        assert_eq!(s.world_state().unwrap().bodies.len(), 2);
        assert_eq!(kept_numbers(&mut s), [None, Some(100.0), Some(400.0), Some(40.0)]);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(kept_numbers(&mut s), all);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The upper edge of a small chamfer on a large disc has the disc's radius less the chamfer, and
    /// the display line of the lower one comes nearer to most of its points than its own. Kept there,
    /// at eight points of each disc, it stays that edge in the file and back in the design.
    #[test]
    fn a_kept_edge_of_a_chamfer_is_not_taken_for_the_one_beside_it_in_the_file() {
        let dir = folder("kept-chamfers");
        let mut s = Session::default();
        let comp = run(&mut s, "component.create", json!({"name": "Part"}))["component"].clone();
        let mut picks = Vec::new();
        let mut x = 0.0;
        for r in [20.0, 50.0, 200.0] {
            for c in [0.05, 0.1, 0.5] {
                x += 2.5 * r;
                let body = format!("Disc {r} {c}");
                let disc = json!({"diameter": 2.0 * r, "height": 10, "base": [x, 0, 0], "operation": "new_body", "body_name": body});
                run(&mut s, "solid.cylinder", disc);
                run(&mut s, "solid.chamfer", json!({"body": body, "edges": [[x + r, 0, 10]], "distance": c}));
                for i in 0..8 {
                    let (sin, cos) = cad_geom::det::sin_cos((7.0 + 46.3 * f64::from(i)).to_radians());
                    let at = [x + (r - c) * cos, (r - c) * sin, 10.0];
                    picks.push((r - c, json!({"type": "edge", "body": body, "at": at})));
                }
                x += 2.5 * r;
            }
        }
        run(&mut s, "component.activate", json!({"component": 0}));
        for (_, edge) in &picks {
            run(&mut s, "measurement.add", json!({"value": "radius", "items": [edge]}));
        }
        let assert_same = |s: &mut Session, when: &str| {
            let got = kept_numbers(s);
            let wrong: Vec<_> =
                got.iter().zip(&picks).filter(|(n, (r, _))| n.is_none_or(|n| (n - r).abs() > 1e-6)).map(|(n, (r, _))| (*r, *n)).collect();
            assert!(got.len() == 72 && wrong.is_empty(), "{when}: {} of {} wrong, (radius, shown) {wrong:?}", wrong.len(), got.len());
        };
        assert_same(&mut s, "kept");
        run(&mut s, "component.extract", json!({"component": comp, "path": dir.join("part.sc")}));
        assert_same(&mut s, "in the file");
        run(&mut s, "component.break_link", json!({"component": comp}));
        assert_same(&mut s, "back");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same for an edge a joint lost and finds again where it was ([`renamed_with`] in place),
    /// where the display line nearest to its point is the other one's.
    #[test]
    fn an_edge_found_again_in_place_is_named_by_its_curve() {
        let disc = |shift: usize| {
            let mut s = Session::default();
            // Features made before give the disc's faces other names.
            for i in 0..shift {
                run(&mut s, "solid.box", json!({"corner": [500, 20 * i, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}));
            }
            run(&mut s, "solid.cylinder", json!({"diameter": 400, "height": 10, "operation": "new_body", "body_name": "Disc"}));
            run(&mut s, "solid.chamfer", json!({"body": "Disc", "edges": [[200, 0, 10]], "distance": 0.1}));
            s.model.state()
        };
        let (old, new) = (disc(0), disc(2));
        let (was, now) = (old.body("Disc").unwrap(), new.body("Disc").unwrap());
        let (names, names_now) = (solidcraft_doc::naming::edge_names(was), solidcraft_doc::naming::edge_names(now));
        let radius = |b: &ModelBody, e: usize| solidcraft_kernel::edge_circle(&b.body, e).map(|c| c.radius);
        let mut asked = 0;
        for (e, name) in names.iter().enumerate() {
            let Some(r) = radius(was, e) else { continue };
            let z = solidcraft_kernel::edge_middle(&was.body, e).unwrap().unwrap().z;
            for i in 0..12 {
                let (sin, cos) = cad_geom::det::sin_cos((3.0 + 31.0 * f64::from(i)).to_radians());
                let found = renamed_with(&old, &[now], name, Vec3::new(r * cos, r * sin, z), true).unwrap();
                let there = names_now.iter().position(|n| *n == found).unwrap();
                assert_eq!(radius(now, there).map(|r| (r * 1e6).round()), Some((r * 1e6).round()), "{name} at {i}: {found}");
                asked += 1;
            }
        }
        assert_eq!(asked, 36, "three circles");
    }

    /// An edge picked in a corner, where three meet, is that edge in the file all the same.
    #[test]
    fn a_kept_edge_picked_in_a_corner_stays_that_edge_in_the_file() {
        let dir = folder("kept-corners");
        let mut s = Session::default();
        let comp = run(&mut s, "component.create", json!({"name": "Part"}))["component"].clone();
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Box"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let corners = [[0, 0, 0], [10, 0, 0], [0, 20, 0], [10, 20, 0], [0, 0, 30], [10, 0, 30], [0, 20, 30], [10, 20, 30]];
        for (index, at) in (0..12).flat_map(|i| corners.map(|at| (i, at))) {
            let edge = json!({"type": "edge", "body": "Box", "index": index, "at": at});
            // Refused where the edge does not end in this corner.
            let _ = s.execute("measurement.add", &json!({"value": "length", "items": [edge]}));
        }
        let before = kept_numbers(&mut s);
        let mut lengths: Vec<_> = before.iter().map(|n| n.unwrap()).collect();
        lengths.sort_by(f64::total_cmp);
        assert_eq!(lengths, [[10.0; 8], [20.0; 8], [30.0; 8]].concat(), "each edge has two corners");
        run(&mut s, "component.extract", json!({"component": comp, "path": dir.join("part.sc")}));
        assert_eq!(kept_numbers(&mut s), before);
        run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(kept_numbers(&mut s), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What goes into the file with a component keeps its measurements too: a linked part placed in
    /// it and elsewhere, whose body has another name in the link, and a part of a component inside
    /// it, which has a frame of its own. The linked part's other placement keeps its own. So it is
    /// when a file made before replaces the component, and when the link is broken.
    #[test]
    fn kept_measurements_follow_the_parts_inside_an_extracted_component() {
        let dir = folder("kept-inside");
        let mut s = Session::default();
        let block = run(&mut s, "component.create", json!({"name": "Block"}))["component"].clone();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BlockBody"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let holder = run(&mut s, "component.create", json!({"name": "Holder"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"corner": [0, 0, -2], "length": 60, "width": 5, "height": 2, "body_name": "Base"}));
        let pin = run(&mut s, "component.create", json!({"name": "Pin", "parent": holder, "grounded": false}))["occurrence"].clone();
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 7, "body_name": "PinBody"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.move", json!({"occurrence": pin, "translate": [50, 20, 0], "capture": true}));
        let copy = run(&mut s, "occurrence.copy", json!({"component": "Block", "translate": [30, 0, 5]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "occurrence.reparent", json!({"occurrence": copy, "parent": holder}));
        run(&mut s, "component.extract", json!({"component": block, "path": dir.join("block.sc")}));

        let world = s.world_state().unwrap();
        let at = |min: [f64; 3]| {
            let here = |b: &&ModelBody| b.body.exact_bounds().unwrap().min.dist(Vec3::from(min)) < 1e-6;
            world.bodies.iter().find(here).unwrap_or_else(|| panic!("no body at {min:?}")).name.clone()
        };
        let (base, first, second, pin) = (at([0.0, 0.0, -2.0]), at([0.0; 3]), at([30.0, 0.0, 5.0]), at([50.0, 20.0, 0.0]));
        let face = |body: &str, p: [f64; 3]| json!({"type": "face", "body": body, "at": p});
        let end = face(&base, [0.0, 2.5, -1.0]);
        for (value, items) in [
            ("distance", json!([end, face(&second, [40.0, 5.0, 8.0])])),
            ("distance", json!([end, face(&first, [10.0, 5.0, 8.0])])),
            ("distance", json!([end, face(&pin, [52.0, 21.0, 3.0])])),
            ("volume", json!([{"type": "body", "body": second}])),
            ("volume", json!([{"type": "body", "body": pin}])),
        ] {
            run(&mut s, "measurement.add", json!({"value": value, "items": items}));
        }
        let all = kept_numbers(&mut s);
        assert_eq!((all[3], all[4]), (Some(1000.0), Some(28.0)), "{all:?}");
        assert!(all.iter().all(Option::is_some), "{all:?}");
        // The same when a design file made before takes the holder's place.
        let (file, mut replaced) = (dir.join("holder-made-before.sc"), s.scratch());
        run(&mut s.scratch(), "component.extract", json!({"component": holder, "path": file}));
        run(&mut replaced, "component.replace_with_link", json!({"component": holder, "path": file}));
        assert_eq!(kept_numbers(&mut replaced), all, "replaced with a link");
        run(&mut s, "component.extract", json!({"component": holder, "path": dir.join("holder.sc")}));
        assert_eq!(kept_numbers(&mut s), all);
        // And back, when the link is broken.
        let mut broken = s.scratch();
        let out = run(&mut broken, "component.break_link", json!({"component": holder}));
        assert_eq!(out["history"], true, "{out}");
        assert_eq!(kept_numbers(&mut broken), all, "the link broken");
        // Its own placement of the holder is what each is in: the holder gone, so are they, and
        // the block at the root is not taken for the one that was inside.
        let inside = s.doc.occurrence_of(holder).unwrap().id;
        run(&mut s, "selection.delete", json!({"occurrences": [inside]}));
        assert_eq!(kept_numbers(&mut s), [None; 5]);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(kept_numbers(&mut s), all);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(kept_numbers(&mut s), all);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Three pins at one place are three bodies in the link. Each measurement goes with the pin it
    /// was made on, so it follows that one when the file moves it, also when a file made before
    /// takes the component's place.
    #[test]
    fn a_kept_measurement_of_one_of_several_placements_at_one_place_stays_with_it_in_the_file() {
        for replaced in [false, true] {
            let dir = folder(&format!("kept-coincident-{replaced}"));
            let mut s = Session::default();
            let rig = run(&mut s, "component.create", json!({"name": "Rig"}))["component"].as_u64().unwrap();
            run(&mut s, "solid.box", json!({"corner": [0, 0, -2], "length": 60, "width": 5, "height": 2, "body_name": "Base"}));
            let first = run(&mut s, "component.create", json!({"name": "Pin", "parent": rig, "grounded": false}))["occurrence"].as_u64().unwrap();
            run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 7, "body_name": "PinBody"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            let mut pins = vec![first];
            for _ in 0..2 {
                pins.push(run(&mut s, "occurrence.copy", json!({"component": "Pin", "translate": [0, 0, 0]}))["occurrence"].as_u64().unwrap());
            }
            let world = s.world_state().unwrap();
            let shown: Vec<String> = world.bodies.iter().map(|b| b.name.clone()).filter(|n| n != "Base").collect();
            assert_eq!(shown.len(), 3, "{shown:?}");
            let face = |body: &str, p: [f64; 3]| json!({"type": "face", "body": body, "at": p});
            for pin in &shown {
                let items = [face("Base", [0.0, 2.5, -1.0]), face(pin, [2.0, 1.0, 3.0])];
                run(&mut s, "measurement.add", json!({"value": "distance", "items": items}));
            }
            assert_eq!(kept_numbers(&mut s), [Some(2.0); 3]);
            let measured: Vec<Vec<u64>> = s.doc.measurements.iter().map(|m| m.items[1].path[1..].to_vec()).collect();
            assert_eq!(measured, pins.iter().map(|p| vec![*p]).collect::<Vec<_>>());

            let file = dir.join("rig.sc");
            if replaced {
                run(&mut s.scratch(), "component.extract", json!({"component": rig, "path": file}));
                run(&mut s, "component.replace_with_link", json!({"component": rig, "path": file}));
            } else {
                run(&mut s, "component.extract", json!({"component": rig, "path": file}));
            }
            assert_eq!(kept_numbers(&mut s), [Some(2.0); 3], "replaced: {replaced}");
            for (i, pin) in pins.iter().enumerate() {
                let mut source = Session::default();
                run(&mut source, "doc.open", json!({"path": file}));
                run(&mut source, "occurrence.move", json!({"occurrence": pin, "translate": [10, 0, 0], "capture": true}));
                run(&mut source, "file.save", json!({}));
                run(&mut s, "component.update_links", json!({}));
                let want: Vec<Option<f64>> = (0..3).map(|k| Some(if k <= i { 12.0 } else { 2.0 })).collect();
                assert_eq!(kept_numbers(&mut s), want, "replaced: {replaced}, pin {i} moved in the file");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A named selection made on a body that is gone stays stale through Break Link, though a
    /// linked body has taken its name.
    #[test]
    fn break_link_leaves_a_selection_of_a_removed_body_stale() {
        let dir = folder("break-link-stale");
        let src = dir.join("src.sc");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
        run(&mut part, "file.save", json!({"path": src}));
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Block"}));
        run(&mut s, "named_selection.save", json!({"name": "Old", "items": [{"type": "body", "name": "Block"}]}));
        run(&mut s, "solid.remove", json!({"bodies": ["Block"]}));
        let comp = run(&mut s, "component.insert_design", json!({"path": src, "name": "A"}))["component"].as_u64().unwrap();
        let skipped = |s: &mut Session| run(s, "named_selection.apply", json!({"selection": "Old"}))["skipped"].as_u64();
        assert_eq!(skipped(&mut s), Some(1));
        let out = run(&mut s, "component.break_link", json!({"component": comp}));
        assert_eq!(out["history"], true, "{out}");
        assert_eq!(skipped(&mut s), Some(1), "{out}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn the_new_design_has_the_components_part_properties_not_the_assemblys() {
        let dir = std::env::temp_dir().join(format!("solidcraft-extract-properties-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        run(&mut s, "document.metadata.set", json!({"values": {"part_number": "ASSY-1", "description": "Whole assembly", "author": "Jane"}}));
        let unit = run(&mut s, "component.create", json!({"name": "Unit"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(
            &mut s,
            "component.metadata.set",
            json!({"component": unit, "part_number": "UNIT-7", "revision": "B", "finish": "zinc plate", "properties": {"vendor": "Acme"}}),
        );
        let path = dir.join("unit.solidcraft");
        run(&mut s, "component.extract", json!({"component": unit, "path": path}));

        let mut new = Session::default();
        run(&mut new, "doc.open", json!({"path": path}));
        let m = run(&mut new, "component.metadata", json!({"component": 0}));
        assert_eq!((&m["part_number"], &m["revision"], &m["finish"]), (&json!("UNIT-7"), &json!("B"), &json!("zinc plate")), "{m}");
        assert_eq!(m["description"], Value::Null, "the component has none: {m}");
        assert_eq!(m["metadata"]["author"], "Jane");

        let mut other = Session::default();
        run(&mut other, "component.insert_design", json!({"path": path}));
        let bom = run(&mut other, "assembly.bom", json!({}));
        let row = &bom["rows"][0];
        assert_eq!((&row["part_number"], &row["description"], &row["properties"]["vendor"]), (&json!("UNIT-7"), &json!(""), &json!("Acme")), "{bom}");
    }

    /// A component with no free properties of its own gives its link none: the link does not take
    /// them from the first subcomponent of the new design.
    #[test]
    fn a_component_without_free_properties_links_with_none_not_its_subcomponents() {
        let dir = std::env::temp_dir().join(format!("solidcraft-extract-no-properties-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        let unit = run(&mut s, "component.create", json!({"name": "Unit"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let pin = run(&mut s, "component.create", json!({"name": "Pin", "parent": unit}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [20, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.metadata.set", json!({"component": pin, "properties": {"vendor": "Acme"}}));
        let path = dir.join("unit.solidcraft");
        run(&mut s, "component.extract", json!({"component": unit, "path": path}));

        let mut other = Session::default();
        run(&mut other, "component.insert_design", json!({"path": path, "name": "Unit"}));
        let bom = run(&mut other, "assembly.bom", json!({}));
        let vendors: Vec<_> = bom["rows"].as_array().unwrap().iter().map(|r| r["properties"]["vendor"].clone()).collect();
        assert!(vendors.iter().all(Value::is_null), "the Unit has no vendor, only its Pin does: {bom}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Sheet metal rules stay in the extracted or saved part, so every parameter their expression
    /// fields reference (and any parameter those expressions read) must stay too (#35428).
    #[test]
    fn extract_and_save_part_keep_parameters_referenced_by_sheet_metal_rules() {
        let dir = folder("sheet-rule-params");
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "sheet_t", "expression": "2 mm"}));
        run(&mut s, "parameters.add", json!({"name": "base_r", "expression": "1 mm"}));
        run(&mut s, "parameters.add", json!({"name": "relief_d", "expression": "base_r * 2"}));
        run(&mut s, "parameters.add", json!({"name": "bend_r", "expression": "2 mm"}));
        run(&mut s, "parameters.add", json!({"name": "relief_w", "expression": "1.5 mm"}));
        run(&mut s, "parameters.add", json!({"name": "relief_h", "expression": "1 mm"}));
        run(&mut s, "parameters.add", json!({"name": "hem_g", "expression": "0.02 mm"}));
        run(&mut s, "parameters.add", json!({"name": "corner_g", "expression": "0.5 mm"}));
        run(&mut s, "parameters.add", json!({"name": "sheet_k", "expression": "0.44", "unit": ""}));
        run(&mut s, "parameters.add", json!({"name": "unfold_v", "expression": "4.5 mm"}));
        run(&mut s, "parameters.add", json!({"name": "unused_p", "expression": "9 mm"}));
        run(
            &mut s,
            "sheet.manage_rules",
            json!({
                "name": "CustomSheet",
                "thickness": "sheet_t",
                "k_factor": "sheet_k",
                "bend_radius": "bend_r",
                "relief_width": "relief_w",
                "relief_depth": "relief_h",
                "corner_relief": "relief_d",
                "corner_relief_shape": "round",
                "hem_gap": "hem_g",
                "gap": "corner_g",
                "active": true
            }),
        );
        // Outside a rule's own `thickness`, `Thickness` names that thickness rather than a design
        // parameter; `unfold_value` is kept when `unfold_method` is `allowance` or `deduction`.
        run(&mut s, "parameters.add", json!({"name": "Thickness", "expression": "5 mm"}));
        run(
            &mut s,
            "sheet.manage_rules",
            json!({
                "name": "AllowanceSheet",
                "thickness": "3 mm",
                "bend_radius": "2 mm",
                "corner_relief": "Thickness * 2",
                "unfold_method": "allowance",
                "unfold_value": "unfold_v"
            }),
        );

        let part_a = run(&mut s, "component.create", json!({"name": "PartA"}))["component"].as_u64().unwrap();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BaseA"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "BaseA", "rule": "CustomSheet"}));

        run(&mut s, "component.activate", json!({"component": 0}));
        let part_b = run(&mut s, "component.create", json!({"name": "PartB"}))["component"].as_u64().unwrap();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BaseB"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [60, 0], "p1": [110, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "BaseB", "rule": "CustomSheet"}));
        run(&mut s, "component.activate", json!({"component": 0}));

        run(&mut s, "file.save", json!({"path": dir.join("asm.sc")}));
        let (vol, cen) = (volumes(&s), centroids(&s));
        let extracted = dir.join("PartA.scprt");
        run(&mut s, "component.extract", json!({"component": part_a, "path": extracted}));
        run(&mut s, "component.save_part", json!({"component": part_b}));

        assert_eq!((volumes(&s), centroids(&s)), (vol, cen));
        for path in [extracted, dir.join("PartB.scprt")] {
            let mut part = Session::default();
            run(&mut part, "doc.open", json!({"path": path}));
            for name in ["sheet_t", "base_r", "relief_d", "bend_r", "relief_w", "relief_h", "hem_g", "corner_g", "sheet_k", "unfold_v"] {
                assert!(part.doc.param(name).is_some(), "{}: missing {name}", path.display());
            }
            assert!(part.doc.param("unused_p").is_none(), "{}: kept unused_p", path.display());
            assert!(part.doc.param("Thickness").is_none(), "{}: kept unrelated Thickness", path.display());
            assert!(part.model.results.iter().all(|r| r.error.is_none()), "{}: {:?}", path.display(), part.model.results);
            assert_eq!(part.model.state().bodies.len(), 1, "{}", path.display());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
