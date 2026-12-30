//! Fill Holes: a copy of a mesh body with its flat holes closed. The holes and the triangles that
//! close one are worked out by `cad_geom::mesh_holes`; here are the holes asked for, the words for
//! one that stays open and the new body.

use std::sync::Arc;

use cad_geom::mesh_holes::{self, FlatFill, Hole, NoFill, RimFault};
use cad_values::Vec3;
use solidcraft_kernel as kernel;

use crate::{BodyName, DocError, Document, Feature, ModelBody, ModelState, Result};

/// How many edges a hole may have when none are picked: more is likely the border of a scan.
pub const MAX_EDGES: usize = 300;

/// The holes a Fill Holes closes.
#[derive(Clone, Copy, Debug)]
pub struct Wanted<'a> {
    /// A point near the middle of each, in the mesh's own coordinates; `None` for every one that
    /// is flat and has at most `max_edges` edges.
    pub holes: Option<&'a [[f64; 3]]>,
    /// How far a rim may be from flat, in mm.
    pub tolerance: f64,
    /// Not for holes that are named.
    pub max_edges: usize,
}

/// What becomes of a hole.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Filled(FlatFill),
    /// It isn't one of those named.
    NotAsked,
    /// It has more edges than asked for.
    TooLong,
    Refused(NoFill),
}

/// Every hole of a mesh and what becomes of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub holes: Vec<(Hole, Outcome)>,
}

impl Plan {
    /// The triangles that close holes, over the mesh's own corners.
    pub fn facets(&self) -> impl Iterator<Item = [u32; 3]> + '_ {
        self.holes.iter().filter_map(|(_, outcome)| if let Outcome::Filled(fill) = outcome { Some(&fill.facets) } else { None }).flatten().copied()
    }
}

/// The name of the copy of `body`, unless the feature has another.
pub(crate) fn copy_name(body: &str) -> String {
    format!("{body} Filled")
}

pub(crate) fn at(p: Vec3) -> String {
    // No minus before a nought.
    let round = |x: f64| (x * 1000.0).round() / 1000.0 + 0.0;
    format!("({}, {}, {})", round(p.x), round(p.y), round(p.z))
}

/// Why a hole stays open, to follow "it" or its place.
pub fn why_open(outcome: &Outcome, tolerance: f64) -> Option<String> {
    Some(match outcome {
        Outcome::Filled(_) => return None,
        Outcome::NotAsked => "was not picked".into(),
        Outcome::TooLong => "has more edges than the limit".into(),
        Outcome::Refused(NoFill::Rim(RimFault::Branched)) => "has a rim that branches: more than two of its edges meet at a corner".into(),
        Outcome::Refused(NoFill::Rim(RimFault::Wound)) => "has triangles along it that face opposite ways".into(),
        Outcome::Refused(NoFill::NoArea) => "is a crack: its rim encloses no area".into(),
        Outcome::Refused(NoFill::Off(off)) => format!("has a rim {} mm away from flat, more than the {tolerance} mm allowed", three_digits(*off)),
        Outcome::Refused(NoFill::InTheWay) => "has triangles of the mesh in it".into(),
        Outcome::Refused(NoFill::Crossed) => "has a rim that touches or crosses itself".into(),
    })
}

/// A length in mm with three digits, and never as nought.
fn three_digits(x: f64) -> String {
    if x >= 100.0 {
        return format!("{x:.0}");
    }
    let places = (0..12).find(|&n| x * cad_geom::det::powi(10.0, n) >= 100.0).unwrap_or(12) as usize;
    let text = format!("{x:.places$}");
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_owned() } else { text }
}

pub(crate) fn stopped_or<T>(made: Option<T>) -> Result<T> {
    made.ok_or_else(|| kernel::KernelError::Stopped("filling holes cancelled".into()).into())
}

/// The holes of the mesh `body` and what becomes of each.
///
/// # Errors
/// A body that is no mesh, limits that are no number, or a point that names no hole or one
/// already named.
pub fn plan(body: &kernel::Body, wanted: &Wanted<'_>) -> Result<Plan> {
    let (positions, triangles) = body.triangle_mesh().ok_or_else(|| DocError::Invalid("select a mesh body".into()))?;
    if !wanted.tolerance.is_finite() || wanted.tolerance < 0.0 {
        return Err(DocError::Invalid("the tolerance must not be below 0".into()));
    }
    let stop = crate::forms::stopped;
    let holes = stopped_or(mesh_holes::holes(positions, triangles, stop))?;
    let mut chosen: Vec<usize> = Vec::new();
    match wanted.holes {
        None => chosen.extend((0..holes.len()).filter(|&i| holes.get(i).is_some_and(|h| h.edges <= wanted.max_edges))),
        Some(points) => {
            for &point in points {
                let point = Vec3::from(point);
                let i = mesh_holes::hole_at(&holes, point).ok_or_else(|| DocError::Invalid(format!("the mesh has no hole at {}", at(point))))?;
                if chosen.contains(&i) {
                    return Err(DocError::Invalid(format!("the hole at {} is named twice", at(point))));
                }
                chosen.push(i);
            }
        }
    }
    let mesher = |outline: Vec<[f64; 2]>| kernel::tessellate::triangulate_planar(&[outline]).ok();
    let fills = stopped_or(mesh_holes::fill_flat(positions, triangles, (&holes, &chosen), wanted.tolerance, mesher, stop))?;
    let left = if wanted.holes.is_some() { Outcome::NotAsked } else { Outcome::TooLong };
    let mut outcomes = vec![left; holes.len()];
    for (i, fill) in chosen.into_iter().zip(fills) {
        if let Some(slot) = outcomes.get_mut(i) {
            *slot = fill.map_or_else(Outcome::Refused, Outcome::Filled);
        }
    }
    Ok(Plan { holes: holes.into_iter().zip(outcomes).collect() })
}

// What a plan that closes nothing, or not all that was named, is refused with.
fn refusal(plan: &Plan, wanted: &Wanted<'_>) -> Option<String> {
    if plan.holes.is_empty() {
        return Some("the mesh has no holes".into());
    }
    let why = |(hole, outcome): &(Hole, Outcome)| Some(format!("the one at {} {}", at(hole.center), why_open(outcome, wanted.tolerance)?));
    if wanted.holes.is_some() {
        let refused = plan.holes.iter().find(|(_, outcome)| matches!(outcome, Outcome::Refused(_)));
        return match refused {
            Some(hole) => why(hole).map(|why| format!("a picked hole can't be closed flat: {why}")),
            None if plan.facets().next().is_none() => Some("pick a hole to close".into()),
            None => None,
        };
    }
    if plan.facets().next().is_some() {
        return None;
    }
    // The first three reasons tell what to do.
    let whys: Vec<String> = plan.holes.iter().filter_map(why).take(3).collect();
    let more = plan.holes.len().saturating_sub(whys.len());
    let more = if more == 0 { String::new() } else { format!("; and {more} more") };
    Some(format!("no hole of the mesh can be closed flat: {}{more}", whys.join("; ")))
}

/// Adds the copy of the mesh body `body` with its holes closed to `st`.
pub(crate) fn evaluate(
    doc: &Document,
    f: &Feature,
    st: &mut ModelState,
    warning: &mut Option<String>,
    body: &BodyName,
    wanted: &Wanted<'_>,
) -> Result<()> {
    let source = st.body(body).cloned().ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
    if doc.model_body_component(&source) != f.component {
        return Err(DocError::Invalid("activate the mesh body's component before filling its holes".into()));
    }
    let plan = plan(&source.body, wanted)?;
    if let Some(why) = refusal(&plan, wanted) {
        return Err(DocError::Invalid(why));
    }
    let (positions, triangles) = source.body.triangle_mesh().ok_or_else(|| DocError::Invalid("select a mesh body".into()))?;
    let mut all = triangles.to_vec();
    all.extend(plan.facets());
    // A fill is flat, and shaded so.
    let mut normals = source.body.triangle_corner_normals().unwrap_or_default().to_vec();
    if !normals.is_empty() {
        for (hole, outcome) in &plan.holes {
            if let (Outcome::Filled(fill), Some(plane)) = (outcome, mesh_holes::rim_plane(positions, hole)) {
                normals.extend(fill.facets.iter().map(|_| [plane.normal; 3]));
            }
        }
    }
    // The corners keep their numbers, so the marks on the sides that split a polygon still hold.
    let diagonals = source.body.fan_diagonals().unwrap_or_default();
    let mut filled = kernel::mesh_body_with_fan_diagonals(positions, &all, &normals, diagonals)?.with_color(source.body.color());
    if wanted.holes.is_none() {
        let open = plan.holes.iter().filter(|(_, outcome)| !matches!(outcome, Outcome::Filled(_)));
        let whys: Vec<String> = open
            .clone()
            .filter_map(|(hole, outcome)| Some(format!("the one at {} {}", at(hole.center), why_open(outcome, wanted.tolerance)?)))
            .take(3)
            .collect();
        let count = open.count();
        if count > 0 {
            let holes = if count == 1 { "1 hole stays open".to_owned() } else { format!("{count} holes stay open") };
            let more = if count > whys.len() { format!("; and {} more", count - whys.len()) } else { String::new() };
            crate::eval::append_warning(warning, format!("{holes}: {}{more}", whys.join("; ")));
        }
    }
    // A stored placement for the new body takes precedence, as for a reduced copy.
    let name = crate::eval::copy_body_name(st, f, 0, &copy_name(body));
    let offset = doc.model_body_offset(&source).copied().filter(|_| !doc.body_offsets.contains_key(&name));
    if let Some(offset) = offset {
        filled = kernel::transform_matrix(&filled, offset)?;
    }
    let inputs = crate::lineage::MeshInputs::of_fill(&source, wanted, offset.as_ref(), &filled);
    let mut result = ModelBody::new(name, filled, f.id);
    result.mesh_inputs = inputs.map(Arc::new);
    st.bodies.push(result);
    Ok(())
}
