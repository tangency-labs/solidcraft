//! Source indices for one Reconstruct painting pass, before the solid builder
//! can demote a fitted surface or split it into several faces.

use solidcraft_feature_mesh_fit::untessellator::paint::Painted;
use solidcraft_feature_mesh_fit::untessellator::surface::Surface;

#[derive(Debug, PartialEq)]
pub(super) struct Sources {
    // Each list is in source order. The first triangle identifies the group
    // within this input even if the fitter enumerates groups differently.
    pub groups: Vec<(Vec<usize>, Option<Surface>)>,
    pub unassigned: Vec<usize>,
}

/// Return the groups in canonical order alongside the original fits.
/// Indices refer to the exact triangle stream passed to the painter.
/// Reordering or repairing the mesh requires a new report.
pub(super) fn collect(painted: &Painted, triangle_count: usize) -> Result<Sources, &'static str> {
    if painted.owner.len() != triangle_count {
        return Err("wrong source triangle count");
    }
    let mut groups = vec![Vec::new(); painted.groups.len()];
    let mut unassigned = Vec::new();
    for (triangle, &owner) in painted.owner.iter().enumerate() {
        if owner == -1 {
            unassigned.push(triangle);
        } else {
            let index = usize::try_from(owner).map_err(|_| "invalid group index")?;
            groups.get_mut(index).ok_or("missing group")?.push(triangle);
        }
    }
    if unassigned.len() != painted.unpainted {
        return Err("unassigned triangle count differs");
    }
    // A group list can be in growth order. Check membership without sorting
    // or mutating it and reject repeats even if the length is correct.
    let mut seen = vec![false; triangle_count];
    let mut ordered = Vec::with_capacity(groups.len());
    for (index, (group, triangles)) in painted.groups.iter().zip(groups).enumerate() {
        if group.id != index || group.tris.len() != triangles.len() || triangles.is_empty() {
            return Err("inconsistent group");
        }
        for &triangle in &group.tris {
            let used = seen.get_mut(triangle).ok_or("invalid source triangle")?;
            if *used || painted.owner.get(triangle).and_then(|&id| usize::try_from(id).ok()) != Some(index) {
                return Err("inconsistent triangle assignment");
            }
            *used = true;
        }
        ordered.push((triangles, group.fit.map(|fit| fit.surface)));
    }
    ordered.sort_unstable_by_key(|(triangles, _)| triangles.first().copied());
    Ok(Sources { groups: ordered, unassigned })
}
