//! Remove Region: a copy of a mesh body without the triangles that reach into a box, or another
//! convex solid with flat faces, its openings closed flat. The triangles and the fills are worked
//! out by `cad_geom::mesh_region` and `cad_geom::mesh_holes`; here are the two bodies, what is
//! refused and the new body.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cad_geom::mesh_holes::{self, FlatFill, Hole};
use cad_geom::mesh_region::{self, Side};
use solidcraft_kernel as kernel;

use crate::mesh_fill::{Outcome, at, stopped_or, why_open};
use crate::{BodyName, DocError, Document, Feature, Mat, ModelBody, ModelState, Result};

/// How deep in the region a triangle must reach to be taken out, in mm: one that only touches it
/// stays, such as those of the flat face a box stands on.
const DEPTH: f64 = 1e-6;

/// What becomes of the mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// For each triangle of the mesh, whether it goes.
    goes: Vec<bool>,
    /// How many go.
    pub removed: usize,
    /// The openings that leaves, each with the triangles that close it.
    pub filled: Vec<(Hole, FlatFill)>,
}

impl Plan {
    /// Whether the mesh's triangle with this index goes.
    #[must_use]
    pub fn takes(&self, triangle: usize) -> bool {
        self.goes.get(triangle) == Some(&true)
    }

    /// The area of the triangles that close openings, in mm².
    #[must_use]
    pub fn area(&self) -> f64 {
        self.filled.iter().map(|(_, fill)| fill.area).sum()
    }
}

/// The name of the copy of `body`, unless the feature has another.
pub(crate) fn copy_name(body: &str) -> String {
    format!("{body} Cleaned")
}

/// The sides of the region `tool` takes up, seen from a mesh; `to_mesh` takes the tool's
/// coordinates to the mesh's.
///
/// # Errors
/// A tool that is no convex solid with flat faces.
pub fn sides(tool: &kernel::Body, to_mesh: &Mat) -> Result<Vec<Side>> {
    let wrong = || DocError::Invalid("the region must be a box or another solid with flat faces and no notch, hole or hollow".into());
    if tool.is_mesh() || !tool.is_manifold_solid()? {
        return Err(wrong());
    }
    let faces: Option<Vec<Side>> = tool.faces(0.01)?.iter().map(|face| Some((face.centroid, face.plane_normal?))).collect();
    let corners: Option<Vec<_>> = (0..tool.vertex_count()).map(|i| tool.vertex_point(i)).collect();
    let (faces, corners) = faces.zip(corners).ok_or_else(wrong)?;
    let sides = mesh_region::convex_sides(&faces, &corners, DEPTH).ok_or_else(wrong)?;
    Ok(sides.into_iter().map(|(on, out)| (crate::apply_point(to_mesh, on), crate::apply_vector(to_mesh, out))).collect())
}

/// What taking the region with these `sides` out of `mesh` does, its openings closed where their
/// rims are within `tolerance` of flat.
///
/// # Errors
/// A body that is no mesh, a tolerance that is no number, a region with none or all of the mesh
/// in it, or an opening that can't be closed flat.
pub fn plan(mesh: &kernel::Body, sides: &[Side], tolerance: f64) -> Result<Plan> {
    let (positions, triangles) = mesh.triangle_mesh().ok_or_else(|| DocError::Invalid("select a mesh body".into()))?;
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err(DocError::Invalid("the tolerance must not be below 0".into()));
    }
    let stop = crate::forms::stopped;
    let corner = |i: u32| positions.get(i as usize).copied();
    let mut goes = Vec::with_capacity(triangles.len());
    let (mut kept, mut removed) = (Vec::with_capacity(triangles.len()), Vec::new());
    for (i, &t) in triangles.iter().enumerate() {
        if i % 4096 == 0 && stop() {
            return stopped_or(None);
        }
        let inside = match t.map(corner) {
            [Some(a), Some(b), Some(c)] => mesh_region::reaches_into([a, b, c], sides, DEPTH),
            _ => false,
        };
        goes.push(inside);
        if inside { &mut removed } else { &mut kept }.push(t);
    }
    if removed.is_empty() {
        return Err(DocError::Invalid("no triangle of the mesh is inside the region".into()));
    }
    if kept.is_empty() {
        return Err(DocError::Invalid("the whole mesh is inside the region: nothing would be left".into()));
    }
    let holes = stopped_or(mesh_holes::holes(positions, &kept, stop))?;
    let opened = mesh_region::opened(&holes, &removed);
    // What a letter such as O encloses stays, as an island the fill goes round.
    let opened = mesh_holes::with_islands(positions, (&holes, &opened), tolerance);
    let mesher = |outlines: Vec<Vec<[f64; 2]>>| kernel::tessellate::triangulate_planar(&outlines).ok();
    let fills = stopped_or(mesh_holes::fill_round_islands(positions, &kept, (&holes, &opened), tolerance, mesher, stop))?;
    let mut filled = Vec::with_capacity(fills.len());
    for (group, fill) in opened.iter().zip(fills) {
        let mut rims = group.iter().filter_map(|&i| holes.get(i));
        let Some(hole) = rims.next() else { continue };
        match fill {
            Ok(fill) => {
                let edges = hole.edges + rims.map(|island| island.edges).sum::<usize>();
                filled.push((Hole { edges, ..hole.clone() }, fill));
            }
            Err(no) => {
                let why = why_open(&Outcome::Refused(no), tolerance).unwrap_or_default();
                return Err(DocError::Invalid(format!("the opening can't be closed flat: the one at {} {why}", at(hole.center))));
            }
        }
    }
    Ok(Plan { goes, removed: removed.len(), filled })
}

/// What takes the coordinates `tool` is kept in to those of `mesh`.
///
/// # Errors
/// A placement that can't be undone.
pub fn tool_to_mesh(doc: &Document, tool: &ModelBody, mesh: &ModelBody) -> Result<Mat> {
    let inverse =
        crate::mat_inverse(&doc.body_frame_at(mesh, &[])?).ok_or_else(|| DocError::Invalid("the placement of the mesh body is singular".into()))?;
    Ok(crate::mat_mul(&inverse, &doc.body_frame_at(tool, &[])?))
}

// The marks on the sides that split polygons, `(old, new)` being the same triangles by their old and
// new corners. A side on the rim of an opening splits nothing any more.
fn kept_diagonals(marks: &[[u32; 2]], plan: &Plan, (old, new): (&[[u32; 3]], &[[u32; 3]])) -> Vec<[u32; 2]> {
    if marks.is_empty() {
        return Vec::new();
    }
    let number: HashMap<u32, u32> = old.iter().flatten().copied().zip(new.iter().flatten().copied()).collect();
    let rims = plan.filled.iter().flat_map(|(hole, _)| hole.rim.iter().zip(hole.rim.iter().cycle().skip(1)));
    let open: HashSet<(u32, u32)> = rims.map(|(&a, &b)| (a.min(b), a.max(b))).collect();
    let kept = marks.iter().filter(|[a, b]| !open.contains(&(*a.min(b), *a.max(b))));
    kept.filter_map(|[a, b]| Some([*number.get(a)?, *number.get(b)?])).collect()
}

/// Adds the copy of the mesh body `body` without what lies in the body `inside` to `st`.
pub(crate) fn evaluate(doc: &Document, f: &Feature, st: &mut ModelState, body: &BodyName, inside: &BodyName, tolerance: f64) -> Result<()> {
    let find = |name: &BodyName| st.body(name).cloned().ok_or_else(|| DocError::Unknown(format!("body `{name}`")));
    let (source, tool) = (find(body)?, find(inside)?);
    if doc.model_body_component(&source) != f.component {
        return Err(DocError::Invalid("activate the mesh body's component before removing a region of it".into()));
    }
    let sides = sides(&tool.body, &tool_to_mesh(doc, &tool, &source)?)?;
    let plan = plan(&source.body, &sides, tolerance)?;
    let (positions, triangles) = source.body.triangle_mesh().ok_or_else(|| DocError::Invalid("select a mesh body".into()))?;
    let stays = |i: usize| plan.goes.get(i) == Some(&false);
    let mut all: Vec<[u32; 3]> = triangles.iter().enumerate().filter(|(i, _)| stays(*i)).map(|(_, t)| *t).collect();
    all.extend(plan.filled.iter().flat_map(|(_, fill)| &fill.facets));
    // A fill is flat, and shaded so.
    let normals = source.body.triangle_corner_normals().unwrap_or_default();
    let mut normals: Vec<_> = normals.iter().enumerate().filter(|(i, _)| stays(*i)).map(|(_, n)| *n).collect();
    if !normals.is_empty() {
        for (hole, fill) in &plan.filled {
            if let Some(plane) = mesh_holes::rim_plane(positions, hole) {
                normals.extend(fill.facets.iter().map(|_| [plane.normal; 3]));
            }
        }
    }
    let (positions, compacted) = mesh_region::compact(positions, &all);
    let diagonals = kept_diagonals(source.body.fan_diagonals().unwrap_or_default(), &plan, (&all, &compacted));
    let mut cleaned = kernel::mesh_body_with_fan_diagonals(&positions, &compacted, &normals, &diagonals)?.with_color(source.body.color());
    // A stored placement for the new body takes precedence, as for a reduced copy.
    let name = crate::eval::copy_body_name(st, f, 0, &copy_name(body));
    let offset = doc.model_body_offset(&source).copied().filter(|_| !doc.body_offsets.contains_key(&name));
    if let Some(offset) = offset {
        cleaned = kernel::transform_matrix(&cleaned, offset)?;
    }
    let inputs = crate::lineage::MeshInputs::of_region(&source, &sides, tolerance, offset.as_ref(), &cleaned);
    let mut result = ModelBody::new(name, cleaned, f.id);
    result.mesh_inputs = inputs.map(Arc::new);
    st.bodies.push(result);
    Ok(())
}
