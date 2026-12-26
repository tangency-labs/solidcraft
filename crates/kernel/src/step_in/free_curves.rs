//! Free 3D curves: the curves of a file's geometric sets that no edge uses. The import takes
//! solids and surfaces, so these are left out, and it says so.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::metadata::usable_identifier;
use super::p21::{Exchange, Instance, Param};

/// How many curve names a message gives, and how many characters of each.
const NAMES: usize = 3;
const NAME_CHARS: usize = 60;

/// The curve entities a geometric set may list (a complex instance says `CURVE` itself).
const CURVES: &[&str] = &[
    "LINE",
    "CIRCLE",
    "ELLIPSE",
    "PARABOLA",
    "HYPERBOLA",
    "CLOTHOID",
    "POLYLINE",
    "B_SPLINE_CURVE",
    "B_SPLINE_CURVE_WITH_KNOTS",
    "BEZIER_CURVE",
    "UNIFORM_CURVE",
    "QUASI_UNIFORM_CURVE",
    "TRIMMED_CURVE",
    "COMPOSITE_CURVE",
    "OFFSET_CURVE_3D",
    "CURVE_REPLICA",
    "SURFACE_CURVE",
    "SEAM_CURVE",
    "INTERSECTION_CURVE",
    "BOUNDED_CURVE",
    "BOUNDED_SURFACE_CURVE",
];

pub(super) struct FreeCurves {
    count: usize,
    names: Vec<String>,
    /// Whether the representations hold no geometry but these curves and points.
    pub(super) only: bool,
}

impl FreeCurves {
    /// How many there are, and the first names the file gives them: `2 free curve(s) ("A", "B")`.
    pub(super) fn counted(&self) -> String {
        let count = self.count;
        if self.names.is_empty() {
            return format!("{count} free curve(s)");
        }
        let more = if count > self.names.len() && self.names.len() == NAMES { ", …" } else { "" };
        let names: Vec<String> = self.names.iter().map(|n| format!("\"{n}\"")).collect();
        format!("{count} free curve(s) ({}{more})", names.join(", "))
    }
}

/// The free curves of the geometric sets that the representations `reps` (each one's items)
/// list; `None` when there are none. A set that no representation lists (an annotation's
/// drawing) is not looked at, and a curve that an edge uses is that edge's, not a free one.
pub(super) fn find<'a>(ex: &Exchange, reps: impl Iterator<Item = &'a [u64]>) -> Option<FreeCurves> {
    let mut curves: BTreeMap<u64, u64> = BTreeMap::new(); // curve → the first set listing it
    let mut only = true;
    let listed: BTreeSet<u64> = reps.flatten().copied().collect();
    for set in listed {
        let Some(e) = ex.get(set) else { continue };
        if !(e.has("GEOMETRIC_SET") || e.has("GEOMETRIC_CURVE_SET")) {
            only &= is_point(e) || holds_no_geometry(e);
            continue;
        }
        // A complex instance keeps the list in its `GEOMETRIC_SET` record, without the name.
        let elements = if e.is_complex() { e.record("GEOMETRIC_SET").and_then(|p| p.first()) } else { e.params().get(1) };
        for id in elements.and_then(Param::as_list).into_iter().flatten().filter_map(Param::as_ref_id) {
            let Some(item) = ex.get(id) else { continue };
            if item.has("CURVE") || CURVES.contains(&item.name()) {
                curves.entry(id).or_insert(set);
            } else if !is_point(item) {
                only = false;
            }
        }
    }
    if curves.is_empty() {
        return None;
    }
    for id in edge_curves(ex) {
        curves.remove(&id);
    }
    if curves.is_empty() {
        return None;
    }
    let mut names: Vec<String> = Vec::new();
    for (&curve, &set) in &curves {
        if names.len() == NAMES {
            break;
        }
        if let Some(name) = [curve, set].into_iter().find_map(|id| given_name(ex.get(id)?))
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    Some(FreeCurves { count: curves.len(), names, only })
}

fn is_point(e: &Instance) -> bool {
    e.has("POINT") || e.name().ends_with("POINT")
}

/// Whether a representation's item places or describes something and draws nothing itself.
fn holds_no_geometry(e: &Instance) -> bool {
    let name = e.name();
    name.starts_with("AXIS")
        || name.starts_with("CARTESIAN_TRANSFORMATION_OPERATOR")
        || name == "MAPPED_ITEM"
        || name.ends_with("STYLED_ITEM")
        || name.ends_with("REPRESENTATION_ITEM")
        || e.has("MEASURE_REPRESENTATION_ITEM")
}

/// The curves the file's edges lie on: each `EDGE_CURVE`'s geometry and, through trimmed,
/// surface and replica curves, the curves that one is made from.
fn edge_curves(ex: &Exchange) -> HashSet<u64> {
    let mut used = HashSet::new();
    for e in ex.instances().map(|(_, e)| e).filter(|e| e.name() == "EDGE_CURVE") {
        let mut next = e.params().get(3).and_then(Param::as_ref_id);
        // A curve seen before ends the walk, so a cycle does too.
        while let Some(id) = next.filter(|id| used.insert(*id)) {
            next = ex.get(id).filter(|c| wraps_a_curve(c.name())).and_then(|c| c.params().get(1)).and_then(Param::as_ref_id);
        }
    }
    used
}

/// Whether a curve of this name is made from the curve its second attribute names.
fn wraps_a_curve(name: &str) -> bool {
    matches!(name, "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "BOUNDED_SURFACE_CURVE" | "TRIMMED_CURVE" | "CURVE_REPLICA")
}

/// The name the file gives an item, when it says something.
fn given_name(e: &Instance) -> Option<String> {
    let params = if e.is_complex() { e.record("REPRESENTATION_ITEM")? } else { e.params() };
    let name = params.first()?.as_str()?.trim();
    let name: String = name.chars().filter(|c| !c.is_control()).take(NAME_CHARS).collect();
    usable_identifier(&name).then_some(name)
}
