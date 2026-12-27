//! Qualify one refined free-edge collapse against the original native charts.
use super::{Definition, FittedSource, convert_source, sew, stitched_roots};
use crate::{DocError, Result, kernel};
use solidcraft_feature_forms::hierarchy::BoundaryCollapse;
use solidcraft_geom::CollectBTree as _;
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel::api::{Vec3, record::brep::Surface};
use std::collections::{BTreeMap, BTreeSet};

/// Exact native preview and stable target/neighbor identities.
pub struct PreparedBoundaryCollapse {
    pub body: kernel::Body,
    pub site: BoundaryCollapse,
    pub face_owners: Vec<usize>,
    pub point: Vec3,
}

/// Author the triangle only after exact native conversion succeeds.
pub fn author_boundary_collapse(definition: &Definition, vertices: [usize; 2], tolerance: f64) -> Result<Definition> {
    let candidate = candidate(definition, vertices)?;
    convert_source(&candidate, tolerance)?;
    Ok(candidate)
}

/// Replace one fitted free-edge quad by its trimmed triangle on the same
/// exact planar support. All other source sheets enter sewing unchanged.
pub fn prepare_boundary_collapse(definition: &Definition, vertices: [usize; 2], tolerance: f64) -> Result<PreparedBoundaryCollapse> {
    let candidate = candidate(definition, vertices)?;
    let site = candidate
        .hierarchy
        .as_ref()
        .ok_or_else(|| invalid("missing authored Collapse hierarchy"))?
        .validated_boundary_collapse()
        .map_err(invalid)?
        .ok_or_else(|| invalid("missing authored Collapse site"))?;
    let (body, report, source) = convert_source(&candidate, tolerance)?;
    let point = definition.placement.point(apex(&source, site)?);
    Ok(PreparedBoundaryCollapse { body, site, face_owners: report.patch_roots, point })
}

fn candidate(definition: &Definition, vertices: [usize; 2]) -> Result<Definition> {
    if definition.profile.is_some() || definition.matching.is_some() || definition.pipe.is_some() || definition.symmetry.is_some() {
        return Err(invalid("refined Collapse requires an independent Form without symmetry"));
    }
    let mut candidate = definition.clone();
    let hierarchy = candidate.hierarchy.as_mut().ok_or_else(|| invalid("refined Collapse needs a retained hierarchy"))?;
    hierarchy.reserve_boundary_collapse(vertices).map_err(invalid)?;
    Ok(candidate)
}

pub(super) fn stitch(source: &mut FittedSource, site: BoundaryCollapse, refused: &mut bool) -> Result<(kernel::Body, Vec<usize>)> {
    if !source.trimmed_roots {
        return Err(invalid("refined Collapse requires fitted original leaf charts"));
    }
    let owners = &source.fit.patch_roots;
    if source.sheets.len() != owners.len() || owners.iter().copied().collect_btree_set().len() != owners.len() {
        return Err(invalid("refined Collapse requires one fitted sheet per logical face"));
    }
    let operand = owners.iter().position(|&face| face == site.face).ok_or_else(|| invalid("missing exact Collapse sheet owner"))?;
    let old = source.sheets.get(operand).ok_or_else(|| invalid("missing exact Collapse sheet"))?;
    if (0..old.topology().face_count()).any(|face| !matches!(old.face_exact(face).map(|f| f.surface), Some(Surface::Plane { .. }))) {
        return Err(invalid("refined Collapse currently requires an exact planar leaf"));
    }
    if old.face_count() != 1 {
        return Err(invalid("refined Collapse requires one original native leaf face"));
    }
    let support = source.fit.patches.get(site.root).ok_or_else(|| invalid("missing original Collapse support"))?;
    let triangle = kernel::nurbs_region_sheet_with_planar_support(support, &[site.parameters.to_vec()])?;
    if triangle.topology().face_count() != 1 {
        return Err(invalid("refined Collapse did not create one native triangle"));
    }
    if !matches!(triangle.face_exact(0).map(|new| new.surface), Some(Surface::Plane { .. })) {
        return Err(invalid("refined Collapse could not retain exact planar support"));
    }
    let original = sew(&source.sheets, refused)?;
    let original_owners = stitched_roots(&original, &source.sheets, owners)?;
    if !original.is_surface() || original.shell_count() != 1 || !kernel::validity(&original).ok() {
        return Err(invalid("refined Collapse requires one valid open native skin"));
    }
    *source.sheets.get_mut(operand).ok_or_else(|| invalid("missing Collapse sheet slot"))? = triangle;
    let body = sew(&source.sheets, refused)?;
    let face_owners = stitched_roots(&body, &source.sheets, owners)?;
    if !body.is_surface() || body.shell_count() != 1 || !kernel::validity(&body).ok() || face_owners.len() != original_owners.len() {
        return Err(invalid("refined Collapse did not retain one valid open native skin"));
    }
    let expected: BTreeSet<_> = original_owners.iter().copied().collect_btree_set();
    let actual: BTreeSet<_> = face_owners.iter().copied().collect_btree_set();
    if actual != expected || actual.len() != face_owners.len() {
        return Err(invalid("refined Collapse changed native face ownership"));
    }
    if connections(&body, &face_owners)? != connections(&original, &original_owners)? {
        return Err(invalid("refined Collapse changed an existing connection between native faces"));
    }
    let face = face_owners.iter().position(|&owner| owner == site.face).ok_or_else(|| invalid("missing trimmed Collapse face"))?;
    let loops = kernel::face_boundaries(&body, face)?;
    let [boundary] = loops.as_slice() else { return Err(invalid("refined Collapse needs one triangular native boundary")) };
    let neighbors = boundary.iter().filter_map(|edge| edge.neighbor.and_then(|id| face_owners.get(id))).collect::<Vec<_>>();
    if boundary.len() != 3 || neighbors != [&site.retained_neighbor] {
        return Err(invalid("refined Collapse did not retain the original opposite seam"));
    }
    let local = apex(source, site)?;
    let apex_uses = boundary
        .iter()
        .filter(|edge| {
            body.topology()
                .edge_vertices(edge.edge)
                .is_some_and(|ends| ends.iter().any(|&id| body.vertex_point(id as usize).is_some_and(|point| local.dist(point) <= 1e-7)))
        })
        .count();
    if apex_uses != 2 {
        return Err(invalid("refined Collapse lost the original midpoint station"));
    }
    Ok((body, face_owners))
}

fn apex(source: &FittedSource, site: BoundaryCollapse) -> Result<Vec3> {
    let support = source.fit.patches.get(site.root).ok_or_else(|| invalid("missing original Collapse support"))?;
    let [u, v] = site.parameters[0];
    support.eval(u, v).map_err(invalid)
}

fn connections(body: &kernel::Body, owners: &[usize]) -> Result<BTreeMap<[usize; 2], usize>> {
    let mut result = BTreeMap::new();
    let topology = body.topology();
    for edge in 0..topology.edge_count() {
        let uses = topology.edge_uses(edge).into_iter().flatten().map(|u| u.face).collect::<Vec<_>>();
        match uses.as_slice() {
            [_] => {}
            &[a, b] => {
                let owner = |id: u32| owners.get(id as usize).copied().ok_or_else(|| invalid("missing Collapse edge face owner"));
                let (a, b) = (owner(a)?, owner(b)?);
                *result.entry([a.min(b), a.max(b)]).or_default() += 1;
            }
            _ => return Err(invalid("refined Collapse found a nonmanifold native edge")),
        }
    }
    Ok(result)
}

fn invalid(error: impl std::fmt::Display) -> DocError {
    DocError::Invalid(error.to_string())
}
