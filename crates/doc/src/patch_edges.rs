//! What each free edge of a patch runs along (#37049).
//!
//! A free edge of a sheet lies beside one face, so all the edges of a one-face patch have that
//! face's name and are told apart by a number for where they lie (`F2:face:0~2`). An edit of the
//! sketch gives the number to another edge, and with it the name of the wall Thicken makes there
//! (`F3:blend(F2:face:0~2)`): a round on one side moved to another. A patch with
//! [`Feature::edges_along`] names each edge by the sketch curve it runs along too, as an extrusion
//! names its walls: `F2:along:l3|F2:face:0`. Neither the order of the edges nor how many there are
//! is in that name. Edges of one curve (one cut in two, a spline) are still told apart by a number.
//!
//! The patch says it for each edge as it is built. The edge history of each later step hands it
//! on, for as long as the edge stays free.

use std::sync::Arc;

use solidcraft_kernel::Body;
use solidcraft_kernel::history::{EdgeOrigin, EdgeProv};

use crate::lineage::{Lineage, Operand};
use crate::name_lookup::split_top_level_bars;
use crate::piece_names::strip_edge_number;
use crate::{Document, Feature, FeatureKind, ModelState};

/// By edge of a body, what it runs along as its name says it (`F2:along:l3`), `None` for an edge
/// that isn't known to run along anything.
pub(crate) type RunsAlong = Arc<Vec<Option<String>>>;

/// `None` where nothing is known of any edge.
fn known(edges: Vec<Option<String>>) -> Option<RunsAlong> {
    edges.iter().any(Option::is_some).then(|| Arc::new(edges))
}

/// The edges of a patch feature `feature` made, each along the sketch curve with that id.
pub(crate) fn along_curves(feature: u64, curves: impl IntoIterator<Item = Option<String>>) -> Option<RunsAlong> {
    let part = |id: String| crate::persistent_name::text_fits_name(&id).then(|| format!("F{feature}:along:{id}"));
    known(curves.into_iter().map(|id| id.and_then(part)).collect())
}

/// Whether `part`, one side of an edge's name, says what the edge runs along. It names no face.
pub(crate) fn is_along(part: &str) -> bool {
    let role = part.strip_prefix('F').map(|rest| rest.trim_start_matches(|c: char| c.is_ascii_digit()));
    role.is_some_and(|role| role.starts_with(":along:"))
}

/// Whether the edge name `name` says what the edge runs along, and that alone tells the edge.
pub(crate) fn tells_the_edge(name: &str) -> bool {
    strip_edge_number(name).len() == name.len() && split_top_level_bars(name).into_iter().any(is_along)
}

/// The name of a free edge beside the face `face` that runs along `part`. A face that no feature
/// names (a body's own number for it) keeps the edge name it always had.
pub(crate) fn named(face: String, part: Option<&str>) -> String {
    match part.filter(|_| crate::persistent_name::made_by(&face).is_some()) {
        Some(part) if part < face.as_str() => format!("{part}|{face}"),
        Some(part) => format!("{face}|{part}"),
        None => face,
    }
}

/// `was`, by the edges of a body, for `now`, that body moved: a mirrored one numbers its edges anew.
pub(crate) fn moved(was: &RunsAlong, now: &Body) -> Option<RunsAlong> {
    let history = now.history().filter(|h| h.operands == 1 && h.edges.len() == now.edge_count())?;
    let along = |edge: &EdgeProv| match edge.origins.as_slice() {
        [EdgeOrigin::Edge { edge, .. }] => was.get(*edge).cloned().flatten(),
        _ => None,
    };
    known(history.edges.iter().map(along).collect())
}

/// What the edges of `body`, made with `lineage` from the bodies of `before`, run along: each free
/// edge what the one edge it comes from did.
pub(crate) fn carried(before: &ModelState, lineage: Option<&Lineage>, body: &Body) -> Option<RunsAlong> {
    let lineage = lineage?;
    let of_operand = |operand: &Arc<Operand>| -> Option<RunsAlong> {
        match operand.as_ref() {
            Operand::Body(name) => crate::naming::runs_along(before.body(name)?),
            _ => None,
        }
    };
    let had: Vec<Option<RunsAlong>> = lineage.operands.iter().map(of_operand).collect();
    if had.iter().all(Option::is_none) || body.is_mesh() || lineage.history.edges.len() != body.edge_count() {
        return None;
    }
    let topology = body.topology();
    let along = |(at, made): (usize, &EdgeProv)| -> Option<String> {
        let [EdgeOrigin::Edge { operand, edge }] = made.origins.as_slice() else { return None };
        if !topology.edge_uses(at).is_some_and(|uses| uses.len() == 1) {
            return None;
        }
        had.get(*operand)?.as_ref()?.get(*edge)?.clone()
    };
    known(lineage.history.edges.iter().enumerate().map(along).collect())
}

/// Whether `text` names an edge of a face of feature `feature` by a number, or a corner of it: by its
/// place among the edges (`F2:face:0~2`) or around the rim (`F2:face:0#[rim:4:l1]~3`).
fn numbers_an_edge_of(text: &str, feature: u64) -> bool {
    let face = format!("F{feature}:face:");
    text.match_indices(&face).any(|(at, _)| {
        let rest = text.get(at.saturating_add(face.len())..).unwrap_or_default();
        let after = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        after.len() < rest.len() && (after.starts_with('~') || after.starts_with("#[rim:"))
    })
}

impl Document {
    /// Whether `patch`, a patch of this design made before patches named their edges by what they run
    /// along, can do so from now on ([`Feature::edges_along`]): it is of a sketch alone, and nothing else
    /// in the design holds one of its edges by a number, which would find nothing any more.
    pub fn can_name_patch_edges(&self, patch: &Feature) -> bool {
        if patch.edges_along || !names_edges_along(&patch.kind) {
            return false;
        }
        // (an import names no edge, and its records are large)
        let imported = |f: &Feature| matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. });
        // What can't be written can't be looked through: the patch stays as it is.
        let holds = |text: serde_json::Result<String>| text.map_or(true, |text| numbers_an_edge_of(&text, patch.id));
        if self.features.iter().filter(|f| f.id != patch.id && !imported(f)).any(|f| holds(serde_json::to_string(f))) {
            return false;
        }
        let mut rest = self.clone();
        rest.features = Default::default();
        !holds(serde_json::to_string(&rest))
    }
}

/// Whether a feature of this kind, made now, names its edges by what they run along: a patch of a
/// sketch. The edges of a patch on body edges keep their numbers.
pub fn names_edges_along(kind: &FeatureKind) -> bool {
    matches!(kind, FeatureKind::Patch { sketch: Some(_), edges, .. } if edges.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edge_is_named_by_its_face_and_what_it_runs_along() {
        assert_eq!(named("F2:face:0".into(), Some("F2:along:l3")), "F2:along:l3|F2:face:0");
        assert_eq!(named("F10:face:0".into(), Some("F2:along:l3")), "F10:face:0|F2:along:l3");
        assert_eq!(named("F2:face:0".into(), None), "F2:face:0");
        assert_eq!(named("Sheet:face:0".into(), Some("F2:along:l3")), "Sheet:face:0");
        for (name, tells) in [
            ("F2:along:l3|F2:face:0", true),
            ("F10:face:0|F2:along:l3", true),
            ("F2:along:l3|F2:face:0~2", false),
            ("F2:face:0~2", false),
            ("F2:face:0#[rim:4:l1]~3", false),
            ("F3:blend(F2:along:l3|F2:face:0)|F3:inner(F2:face:0)", false),
        ] {
            assert_eq!(tells_the_edge(name), tells, "{name}");
        }
    }

    /// The name reads as an edge between two parts and writes back the same, in a wall's name too, and
    /// a copy's features take their new numbers in it.
    #[test]
    fn the_name_reads_and_is_copied_as_any_edges() {
        let ids = std::collections::BTreeMap::from([(2, 12), (3, 13)]);
        for (name, copied) in [
            ("F2:along:w1|F2:face:0", "F12:along:w1|F12:face:0"),
            ("F3:blend(F2:along:w1|F2:face:0)|F3:inner(F2:face:0)", "F13:blend(F12:along:w1|F12:face:0)|F13:inner(F12:face:0)"),
        ] {
            assert_eq!(crate::persistent_name::EdgeName::parse(name).unwrap().to_string(), name);
            assert_eq!(crate::clipboard::remap_topology(name, &ids, &Default::default()), copied);
        }
    }

    #[test]
    fn a_number_of_a_patchs_edge_is_found_in_a_text() {
        for (text, found) in [
            (r#"{"edge_names":["F3:blend(F2:face:0~2)|F3:inner(F2:face:0)"]}"#, true),
            (r#"["F2:face:0#[rim:4:l1]~3"]"#, true),
            (r#"["F2:face:0","F2:face:10~1"]"#, true),
            (r#"["F2:face:0","F3:inner(F2:face:0)","F12:face:0~2","F2:face:~2"]"#, false),
            (r#"["F2:along:l1|F2:face:0"]"#, false),
        ] {
            assert_eq!(numbers_an_edge_of(text, 2), found, "{text}");
        }
    }
}
