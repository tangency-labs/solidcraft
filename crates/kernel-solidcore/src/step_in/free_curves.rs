//! Free 3D curves: the curves of a file's geometric sets that no edge uses. The import takes
//! solids and surfaces, so these are left out, and it says so.

use std::collections::{BTreeMap, HashSet};

use super::p21::{Entity, Exchange, Param};
use super::usable_identifier;

/// How many curve names a message gives, and how many characters of each.
const NAMES: usize = 3;
const NAME_CHARS: usize = 60;

/// The curve entities a geometric set may list (a complex instance says `CURVE` itself).
const CURVES: [&str; 20] = [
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
];

pub(super) struct FreeCurves {
    count: usize,
    names: Vec<String>,
    /// Whether the sets list nothing but curves and points.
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
    let sets: std::collections::BTreeSet<u64> = reps.flatten().copied().collect();
    for set in sets {
        let Some(e) = ex.get(set).filter(|e| matches!(e.name(), "GEOMETRIC_CURVE_SET" | "GEOMETRIC_SET")) else { continue };
        for id in e.params().get(1).and_then(Param::as_list).into_iter().flatten().filter_map(Param::as_ref_id) {
            let Some(item) = ex.get(id) else { continue };
            if item.has("CURVE") || CURVES.contains(&item.name()) {
                curves.entry(id).or_insert(set);
            } else if !(item.has("POINT") || item.name().ends_with("POINT")) {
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

/// The curves the file's edges lie on: each `EDGE_CURVE`'s geometry, and the 3D curve of one
/// that is a surface or seam curve.
fn edge_curves(ex: &Exchange) -> HashSet<u64> {
    let mut used = HashSet::new();
    for e in ex.entities.values().filter(|e| e.name() == "EDGE_CURVE") {
        let Some(id) = e.params().get(3).and_then(Param::as_ref_id) else { continue };
        used.insert(id);
        if let Some(on) = ex.get(id).filter(|c| matches!(c.name(), "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE")) {
            used.extend(on.params().get(1).and_then(Param::as_ref_id));
        }
    }
    used
}

/// The name the file gives an item, when it says something.
fn given_name(e: &Entity) -> Option<String> {
    let params = if e.is_complex() { e.record("REPRESENTATION_ITEM")? } else { e.params() };
    let name = params.first()?.as_str()?.trim();
    let name: String = name.chars().filter(|c| !c.is_control()).take(NAME_CHARS).collect();
    usable_identifier(&name).then_some(name)
}
