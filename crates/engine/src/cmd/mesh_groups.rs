//! `mesh.groups`: the triangles behind each face Convert Mesh's Reconstruct makes of a mesh, and the
//! edits of those groups `mesh.convert` takes (#37829).

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::mesh_reconstruct::groups::{FaceGroup, Grow, State, Surface};
use solidcraft_doc::mesh_reconstruct::{MeshReading, mesh_area, read_mesh, runs};
use solidcraft_doc::{DocError, FeatureKind, MeshConvertMethod, MeshGroupAs, MeshGroupEdit, MeshGroups, MeshIdentity, ModelBody};

use super::features::built_length;
use super::mesh::{kind_of, target};
use crate::params::bad;
use crate::schema::mesh::{
    MeshGroupAsParam, MeshGroupBorder, MeshGroupDeviation, MeshGroupItem, MeshGroupState, MeshGroupSurface, MeshGroupsParam, MeshGroupsParams,
    MeshGroupsResult, MeshGrow, MeshIdentityItem, MeshSelectParam, MeshSelected,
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
        runs: e.runs.clone(),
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
    let mesh = MeshIdentity::converted(positions, triangles, repair).map_err(refused)?;
    if let Some(given) = &param.mesh {
        // Another mesh is told before its triangles are taken for those meant.
        let given = MeshIdentity { digest: given.digest.clone(), shape: given.shape };
        if !given.is_of(&mesh) {
            return Err(bad(cmd, solidcraft_doc::mesh_reconstruct::MESH_CHANGED));
        }
    }
    let reading = read_mesh(positions, triangles, tolerance, repair, &edits).map_err(refused)?;
    Ok((reading, MeshGroups { mesh, edits }))
}

/// A length given to a command (mm), as the feature made with it builds it: a bare number is in the design's
/// unit.
fn given_length(s: &Session, e: &str, cmd: &str, what: &str) -> Result<f64> {
    saved_length(s, &s.doc.with_design_unit(e, Kind::Length), cmd, what)
}

/// A length a feature saves (mm), as it builds it.
fn saved_length(s: &Session, e: &str, cmd: &str, what: &str) -> Result<f64> {
    built_length(s, e).map_err(|why| bad(cmd, format!("{what}: {why}")))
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
    let tolerance = given_length(s, tolerance, cmd, "tolerance")?;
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
            tolerance = Some(saved_length(s, of, cmd, "tolerance")?);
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
        tolerance = Some(given_length(s, &e.0, cmd, "tolerance")?);
    }
    let changed = given.groups.unwrap_or(saved);
    let (reading, groups) = read(body, tolerance.unwrap_or(TOLERANCE), given.repair.unwrap_or(repair), &changed, cmd)?;
    let selected = given.select.map(|select| {
        let distance = select.distance.as_ref().map(|e| given_length(s, &e.0, cmd, "distance")).transpose()?;
        selected(&reading, &select, distance, cmd)
    });
    let found = reading.groups();
    let (positions, triangles) = reading.mesh();
    let reply = MeshGroupsResult {
        body: name,
        triangles: triangles.len(),
        mesh: MeshIdentityItem { digest: groups.mesh.digest, shape: groups.mesh.shape },
        area: mesh_area(positions, triangles),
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
    if let Some([first, last]) = select.runs.iter().find(|[first, last]| first > last || *last as usize >= count) {
        return Err(bad(cmd, format!("`select` names triangles {first} to {last}, and the mesh has {count}")));
    }
    // By a distance a selection grows over the surface of the seed's own group, so the seeds are taken group
    // by group, and what one covered is remembered with its group.
    let mut given = vec![false; count];
    for &[first, last] in &select.runs {
        if let Some(run) = given.get_mut(first as usize..=last as usize) {
            run.fill(true);
        }
    }
    let mut seeds: Vec<(usize, u32)> = (0u32..).zip(&given).filter(|(_, given)| **given).map(|(seed, _)| (0, seed)).collect();
    if matches!(by, Some(Grow::Tolerance(_))) {
        let mut group_of = vec![usize::MAX; count];
        for (g, group) in reading.groups().groups.iter().enumerate() {
            for &t in &group.members {
                if let Some(of) = group_of.get_mut(t as usize) {
                    *of = g;
                }
            }
        }
        for (of, seed) in &mut seeds {
            *of = group_of.get(*seed as usize).copied().unwrap_or(usize::MAX);
        }
        seeds.sort_unstable();
    }
    let mut taken = vec![false; count];
    let mut grown_from = vec![None; count];
    for (of, seed) in seeds {
        // One already grown over from its own group grows into the same.
        if grown_from.get(seed as usize) == Some(&Some(of)) {
            continue;
        }
        if solidcraft_kernel::watch::cancelled() {
            return Err(EngineError::Cancelled(cmd.into()));
        }
        for t in by.map_or_else(|| vec![seed], |by| reading.grown(seed, by)) {
            if let (Some(taken), Some(from)) = (taken.get_mut(t as usize), grown_from.get_mut(t as usize)) {
                (*taken, *from) = (true, Some(of));
            }
        }
    }
    let triangles: Vec<u32> = (0u32..).zip(&taken).filter(|(_, t)| **t).map(|(k, _)| k).collect();
    let holds = |g: &FaceGroup| g.members.iter().any(|&t| taken.get(t as usize) == Some(&true));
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
        triangles: runs(&g.members),
        triangle_count: g.members.len(),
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
