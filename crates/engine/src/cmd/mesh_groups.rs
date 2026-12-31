//! `mesh.groups`: the triangles behind each face Convert Mesh's Reconstruct makes of a mesh, and the
//! edits of those groups `mesh.convert` takes (#37829).

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::mesh_reconstruct::groups::{FaceGroup, Grow, State, Surface};
use solidcraft_doc::mesh_reconstruct::{MeshReading, mesh_area, read_mesh, runs, triangles_digest};
use solidcraft_doc::{DocError, FeatureKind, MeshConvertMethod, MeshGroupAs, MeshGroupEdit, MeshGroups, ModelBody};

use super::features::typed_value;
use super::mesh::{kind_of, target};
use crate::params::bad;
use crate::schema::mesh::{
    MeshGroupAsParam, MeshGroupBorder, MeshGroupDeviation, MeshGroupItem, MeshGroupState, MeshGroupSurface, MeshGroupsParam, MeshGroupsParams,
    MeshGroupsResult, MeshGrow, MeshSelectParam, MeshSelected,
};
use crate::{EngineError, Result, Session};

/// The tolerance when none is given (mm).
const TOLERANCE: f64 = 0.05;
/// The angle a selection grows by when none is given (degrees).
const GROW_ANGLE: f64 = 10.0;
/// Most edits of one conversion: each is applied to the whole painting.
const MOST_EDITS: usize = 1000;

/// The groups `param` changes, as the design saves them.
fn edits(param: &MeshGroupsParam, cmd: &str) -> Result<Vec<MeshGroupEdit>> {
    if param.edits.len() > MOST_EDITS {
        return Err(bad(cmd, format!("`groups` has {} edits, more than {MOST_EDITS}", param.edits.len())));
    }
    let edit = |e: &crate::schema::mesh::MeshGroupEditParam| MeshGroupEdit {
        triangles: e.triangles.clone(),
        wanted: match e.wanted {
            MeshGroupAsParam::Fit => MeshGroupAs::Fit,
            MeshGroupAsParam::Plane => MeshGroupAs::Plane,
            MeshGroupAsParam::Cylinder => MeshGroupAs::Cylinder,
            MeshGroupAsParam::Cone => MeshGroupAs::Cone,
            MeshGroupAsParam::Sphere => MeshGroupAs::Sphere,
            MeshGroupAsParam::Torus => MeshGroupAs::Torus,
            MeshGroupAsParam::Facets => MeshGroupAs::Facets,
        },
    };
    Ok(param.edits.iter().map(edit).collect())
}

/// `body`'s groups with `param`'s edits, refused when those are of another mesh than it is now.
fn read(body: &ModelBody, tolerance: f64, repair: bool, param: &MeshGroupsParam, cmd: &str) -> Result<(Arc<MeshReading>, MeshGroups)> {
    let shown = &body.name;
    let (positions, triangles) = body.body.triangle_mesh().ok_or_else(|| bad(cmd, format!("`{shown}` is {}, not a mesh body", kind_of(body))))?;
    if repair && !cfg!(feature = "mesh-convert") {
        return Err(bad(cmd, "mesh repair is not available in this build"));
    }
    let edits = edits(param, cmd)?;
    let refused = |e: DocError| {
        let cancelled = solidcraft_kernel::watch::cancelled() || solidcraft_doc::progress::cancelled();
        if cancelled { EngineError::Cancelled(cmd.into()) } else { bad(cmd, e.to_string()) }
    };
    let groups_of = |reading: &MeshReading, edits| {
        let (positions, triangles) = reading.mesh();
        MeshGroups { mesh: triangles_digest(triangles), area: mesh_area(positions, triangles), edits }
    };
    if let Some(mesh) = &param.mesh {
        // Another mesh is told before its triangles are taken for those meant.
        let now = groups_of(&*read_mesh(positions, triangles, tolerance, repair, &[]).map_err(refused)?, Vec::new());
        let given = MeshGroups { mesh: mesh.clone(), area: param.area.unwrap_or(now.area), edits: Vec::new() };
        if !given.is_of(&now) {
            return Err(bad(cmd, solidcraft_doc::mesh_reconstruct::MESH_CHANGED));
        }
    }
    let reading = read_mesh(positions, triangles, tolerance, repair, &edits).map_err(refused)?;
    let groups = groups_of(&reading, edits);
    Ok((reading, groups))
}

/// The groups `mesh.convert` saves for `param`, or none without edits. They are fitted here, so that a
/// group no surface holds is refused before a feature is made, and the feature takes the same fit.
pub(super) fn to_save(
    s: &Session,
    body: &ModelBody,
    tolerance: &str,
    method: MeshConvertMethod,
    repair: bool,
    param: &Value,
) -> Result<Option<Box<MeshGroups>>> {
    let cmd = "mesh.convert";
    let param: MeshGroupsParam = serde_json::from_value(param.clone()).map_err(|e| bad(cmd, format!("`groups`: {e}")))?;
    if param.edits.is_empty() {
        return Ok(None);
    }
    if method != MeshConvertMethod::Reconstruct {
        return Err(bad(cmd, "`groups` needs `method: reconstruct`: the standard method has no face groups"));
    }
    let tolerance = typed_value(&s.doc, tolerance, Kind::Length).map_err(|e| bad(cmd, format!("tolerance: {e}")))?;
    let (reading, groups) = read(body, tolerance, repair, &param, cmd)?;
    match reading.refusal() {
        Some(why) => Err(bad(cmd, why)),
        None => Ok(Some(Box::new(groups))),
    }
}

/// `mesh.groups`.
pub(super) fn groups(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mesh.groups";
    let given: MeshGroupsParams = crate::schema::read(cmd, p)?;
    let length = |e: &str, what: &str| typed_value(&s.doc, e, Kind::Length).map_err(|why| bad(cmd, format!("{what}: {why}")));
    let mut tolerance = None;
    let mut repair = false;
    let mut saved = MeshGroupsParam::default();
    let (state, name) = match given.feature {
        None => {
            let name = target(s, p, cmd)?;
            (s.model.state(), s.own_body_name(&name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?)
        }
        Some(_) if given.body.is_some() => return Err(bad(cmd, "give `body` or `feature`, not both")),
        Some(id) => {
            let feature = s.doc.feature(id).ok_or_else(|| bad(cmd, format!("no feature {id}")))?;
            let FeatureKind::MeshConvert { body, tolerance: of, method: MeshConvertMethod::Reconstruct, repair: repaired, groups, .. } =
                &feature.kind
            else {
                return Err(bad(cmd, format!("feature {id} is not a Convert Mesh by the Reconstruct method")));
            };
            tolerance = Some(length(of, "tolerance")?);
            repair = *repaired;
            if let Some(groups) = groups {
                saved = serde_json::from_value(serde_json::to_value(groups).map_err(|e| EngineError::Other(e.to_string()))?)
                    .map_err(|e| EngineError::Other(e.to_string()))?;
            }
            (s.model.state_before(id), body.to_string())
        }
    };
    let body = state.body(&name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
    if let Some(e) = &given.tolerance {
        tolerance = Some(length(&e.0, "tolerance")?);
    }
    let changed = given.groups.unwrap_or(saved);
    let (reading, groups) = read(body, tolerance.unwrap_or(TOLERANCE), given.repair.unwrap_or(repair), &changed, cmd)?;
    let selected = given.select.map(|select| {
        let distance = select.distance.as_ref().map(|e| length(&e.0, "distance")).transpose()?;
        selected(&reading, &select, distance, cmd)
    });
    let found = reading.groups();
    let reply = MeshGroupsResult {
        body: name,
        triangles: reading.mesh().1.len(),
        mesh: groups.mesh,
        area: groups.area,
        tolerance: reading.tolerance(),
        groups: found.groups.iter().map(item).collect(),
        worst: found.worst(),
        excluded: runs(&found.excluded),
        unassigned: runs(&found.unassigned),
        refusal: reading.refusal(),
        selected: selected.transpose()?,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// The triangles `select` means, grown from each.
fn selected(reading: &MeshReading, select: &MeshSelectParam, distance: Option<f64>, cmd: &str) -> Result<MeshSelected> {
    let count = reading.mesh().1.len();
    let by = match select.grow {
        None => None,
        Some(MeshGrow::Connected) => Some(Grow::Connected),
        Some(MeshGrow::Angle) => Some(Grow::Angle(select.angle.unwrap_or(GROW_ANGLE))),
        Some(MeshGrow::Tolerance) => Some(Grow::Tolerance(distance.unwrap_or_else(|| reading.tolerance()))),
        Some(MeshGrow::Group) => Some(Grow::Group),
    };
    let mut taken = vec![false; count];
    for &[first, last] in &select.triangles {
        if first > last || last as usize >= count {
            return Err(bad(cmd, format!("`select` names triangles {first} to {last}, and the mesh has {count}")));
        }
        for seed in first..=last {
            // One already grown over grows into the same.
            if taken.get(seed as usize) == Some(&true) {
                continue;
            }
            for t in by.map_or_else(|| vec![seed], |by| reading.grown(seed, by)) {
                if let Some(taken) = taken.get_mut(t as usize) {
                    *taken = true;
                }
            }
        }
    }
    let triangles: Vec<u32> = (0u32..).zip(&taken).filter(|(_, t)| **t).map(|(k, _)| k).collect();
    let holds = |g: &FaceGroup| g.triangles.iter().any(|&t| taken.get(t as usize) == Some(&true));
    let groups = reading.groups().groups.iter().enumerate().filter(|(_, g)| holds(g)).map(|(k, _)| k).collect();
    Ok(MeshSelected { triangles: runs(&triangles), triangle_count: triangles.len(), groups })
}

fn item(g: &FaceGroup) -> MeshGroupItem {
    let surface = g.surface.map(|s| match s {
        Surface::Plane { origin: point, normal } => MeshGroupSurface::Plane { point, normal },
        Surface::Cylinder { axis, point, radius } => MeshGroupSurface::Cylinder { point, axis, radius },
        Surface::Cone { axis, apex, half_angle } => MeshGroupSurface::Cone { apex, axis, half_angle_deg: half_angle.to_degrees() },
        Surface::Sphere { center, radius } => MeshGroupSurface::Sphere { center, radius },
        Surface::Torus { axis, center, major, minor } => MeshGroupSurface::Torus { center, axis, major_radius: major, minor_radius: minor },
    });
    MeshGroupItem {
        triangles: runs(&g.triangles),
        triangle_count: g.triangles.len(),
        state: match g.state {
            State::Fitted => MeshGroupState::Fitted,
            State::Faceted => MeshGroupState::Faceted,
            State::Unresolved => MeshGroupState::Unresolved,
        },
        edited: g.edited,
        area: g.area,
        surface,
        deviation: g.deviation.map(|d| MeshGroupDeviation { max: d.max, rms: d.rms, triangle: d.triangle, at: d.at, middles: d.middles }),
        borders: g.borders.iter().map(|b| MeshGroupBorder { group: b.group, edges: b.edges, sharpest_deg: b.sharpest }).collect(),
    }
}
