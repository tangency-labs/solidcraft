//! Independent copies of a component definition graph, assembled and evaluated atomically.
use cad_values::Vec3;
use solidcraft_doc::BodyName;
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

use crate::params::bad;
use crate::schema::component::PasteNewResult;
use crate::{Result, Sel, Session};
use serde_json::Value;
use solidcraft_doc::{Document, Feature, FeatureKind, Mat, Occurrence};
use solidcraft_kernel::{Body, BodyDistance, Members, PointClass};

#[path = "component_clone_annotations.rs"]
mod annotations;
#[path = "component_clone_external.rs"]
mod external;

const CMD: &str = "component.paste_new";
const MAX_WORK: usize = 10_000;
/// Bound the work of checking one copied body. Charging the whole component together refused
/// ordinary assemblies made of many small bodies (#32994).
const MAX_PROOF_WORK: usize = 200_000_000;

/// Charge the source and copy's boundary members for 27 points and up to six replacements each.
/// Keep the four traversals per probe of the previous budget as a work estimate.
fn proof_work(members_a: usize, members_b: usize) -> Result<()> {
    if members_a.saturating_add(members_b).saturating_mul(27 * 7 * 4) > MAX_PROOF_WORK {
        return Err(bad(CMD, "geometry verification exceeds copy work limit"));
    }
    Ok(())
}

/// Whether the copy's body is the original's own shape where the original's was: the same record
/// (and, for a mesh body, the same mesh) under the same body offset. Nothing was rebuilt, so there
/// is nothing to measure. A body made again (from STEP, an imported mesh, whose copy gets a mesh of
/// its own, or by features that came out differently) is not, and is measured.
fn copied_exactly(original: &solidcraft_kernel::Body, from: Option<&Mat>, copy: &solidcraft_kernel::Body, to: Option<&Mat>) -> bool {
    from.unwrap_or(&solidcraft_doc::IDENTITY) == to.unwrap_or(&solidcraft_doc::IDENTITY)
        && (original.same_shape(copy) || (!original.is_mesh() && !copy.is_mesh() && original.same_content(copy)))
}

#[cfg(test)]
thread_local! {
    /// Copied bodies this thread has measured against their originals.
    static MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn closest_boundary(body: &Body, point: Vec3) -> Result<Option<BodyDistance>> {
    let faces: Vec<_> = (0..body.face_count()).collect();
    Ok(solidcraft_kernel::point_closest(point, body, Members::Faces(&faces))?)
}

fn boundary_distance(body: &Body, point: Vec3, class: PointClass) -> Result<Option<f64>> {
    // An imported mesh has no trimmed faces. Its classifier reads its native facets.
    if body.is_mesh() {
        return Ok(Some(if class == PointClass::OnBoundary { 0. } else { f64::INFINITY }));
    }
    Ok(closest_boundary(body, point)?.map(|closest| closest.distance))
}

/// A local face, edge or vertex tolerance can classify a point as on the boundary even when
/// its distance exceeds the copy tolerance. Compare both bodies at the boundary itself.
fn boundary_sides_match(on: &Body, other: &Body, point: Vec3, reach: f64) -> Result<bool> {
    let Some(on_point) = closest_boundary(on, point)?.map(|closest| closest.to) else { return Ok(false) };
    let Some(closest) = closest_boundary(other, on_point)? else { return Ok(false) };
    if !closest.distance.is_finite() || closest.distance > reach {
        return Ok(false);
    }
    // Surface bodies have no material on either side, so matching walls are all there is to compare.
    let mut transition = on.is_surface() && other.is_surface();
    // Include the diagonals so a box corner can enter stock even where its axes graze faces.
    for direction in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::new(1., 1., 1.), Vec3::new(1., 1., -1.), Vec3::new(1., -1., 1.), Vec3::new(1., -1., -1.)] {
        let sides = on.material_sides_at(on_point, direction)?;
        if sides != other.material_sides_at(closest.to, direction)? {
            return Ok(false);
        }
        transition |= sides.negative != sides.positive;
    }
    Ok(transition)
}

fn material_probes_match(a: &Body, b: &Body, points: &[Vec3], reach: f64) -> Result<bool> {
    if !reach.is_finite() || reach <= 0. || !(4. * reach).is_finite() {
        return Ok(false);
    }
    let classes_a = a.classify_points(points)?;
    let classes_b = b.classify_points(points)?;
    for ((&point, class_a), class_b) in points.iter().zip(classes_a).zip(classes_b) {
        if class_a == class_b {
            continue;
        }
        if !a.is_mesh() && !b.is_mesh() && (class_a == PointClass::OnBoundary || class_b == PointClass::OnBoundary) {
            let (on, other) = if class_a == PointClass::OnBoundary { (a, b) } else { (b, a) };
            if !boundary_sides_match(on, other, point, reach)? {
                return Ok(false);
            }
            continue;
        }
        if !boundary_distance(a, point, class_a)?.is_some_and(|distance| distance <= reach)
            || !boundary_distance(b, point, class_b)?.is_some_and(|distance| distance <= reach)
        {
            return Ok(false);
        }
        // A point in both tolerance bands can change sides after a STEP round trip. Compare
        // the nearby stock and void on points outside both bands.
        let neighbors = cad_geom::vec_geom::axis_offset_points(point, 4. * reach);
        let mut material = false;
        let mut void = false;
        for ((neighbor, class_a), class_b) in neighbors.into_iter().zip(a.classify_points(&neighbors)?).zip(b.classify_points(&neighbors)?) {
            if class_a == PointClass::OnBoundary
                || class_b == PointClass::OnBoundary
                || !boundary_distance(a, neighbor, class_a)?.is_some_and(|distance| distance > reach)
                || !boundary_distance(b, neighbor, class_b)?.is_some_and(|distance| distance > reach)
            {
                continue;
            }
            if class_a != class_b {
                return Ok(false);
            }
            material |= class_a == PointClass::Inside;
            void |= class_a == PointClass::Outside;
        }
        if !(material && void) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the copied body `copy` of `design` had to be measured to be shown the same as its
/// `original` of `source`; an error when it is not the same.
fn same_as_original(source: &Document, original: &solidcraft_doc::ModelBody, design: &Document, copy: &solidcraft_doc::ModelBody) -> Result<bool> {
    let (from, to) = (source.model_body_offset(original), design.model_body_offset(copy));
    // Measuring and meshing both bodies takes most of a large paste (#35940).
    if copied_exactly(&original.body, from, &copy.body, to) {
        return Ok(false);
    }
    let a = solidcraft_kernel::transform_matrix(&original.body, *from.unwrap_or(&solidcraft_doc::IDENTITY))?;
    let b = solidcraft_kernel::transform_matrix(&copy.body, *to.unwrap_or(&solidcraft_doc::IDENTITY))?;
    // The copy holds the very record the source has where it stands: every measure below would
    // agree, and measuring takes most of a large paste. `copy`, not `b`: moving a body by
    // nothing can still round its record.
    let in_place = design.model_body_offset(copy).is_none_or(|m| *m == solidcraft_doc::IDENTITY);
    if in_place && !a.is_mesh() && !copy.body.is_mesh() && a.same_content(&copy.body) {
        return Ok(false);
    }
    let ma = solidcraft_kernel::measure(&a)?;
    let mb = solidcraft_kernel::measure(&b)?;
    let tolerance = 1e-5 * (1.0 + ma.bbox.diagonal()) + ma.bbox.scaled_corner_lengths(64. * f64::EPSILON);
    let members = |b: &Body, m: &solidcraft_kernel::BodyMeasure| {
        if b.is_mesh() { m.faces } else { m.faces.saturating_add(m.edges).saturating_add(m.vertices) }
    };
    proof_work(members(&a, &ma), members(&b, &mb))?;
    let fractions = [0.2, 0.5, 0.8];
    let mut points = Vec::with_capacity(27);
    for x in fractions {
        for y in fractions {
            for z in fractions {
                points.push(ma.bbox.point_at_fractions(Vec3::new(x, y, z)));
            }
        }
    }
    // The two queries receive the same representable points. Each boundary can move within
    // its own modelling tolerance, so add those two allowances rounded up.
    let reach = cad_geom::interval::round_up(a.tolerance() + b.tolerance());
    // Meshes of the same current circular section can have different
    // chord-volume biases after STEP. Only independently certified current
    // sections may replace that volume comparison; shape mismatches still
    // refuse even when their volumes happen to agree.
    let volume_matches = match solidcraft_kernel::certified_prism_equivalent(&a, &b)? {
        Some(same) => same,
        None => (ma.volume - mb.volume).abs() <= 1e-5 * (1.0 + ma.volume.abs()),
    };
    if !volume_matches
        || (ma.area - mb.area).abs() > 1e-5 * (1.0 + ma.area.abs())
        || ma.centroid.dist(mb.centroid) > tolerance
        || ma.bbox.min.dist(mb.bbox.min) > tolerance
        || ma.bbox.max.dist(mb.bbox.max) > tolerance
        || !material_probes_match(&a, &b, &points, reach)?
    {
        return Err(bad(CMD, format!("copy geometry differs for body {}", original.name)));
    }
    Ok(true)
}

/// Checks each copied body against its original, on several threads: the checks only read, and they
/// take most of a large paste (#35940). How many are done goes to whoever watches the paste.
fn check_copies(source: &Document, design: &Document, pairs: &[(&solidcraft_doc::ModelBody, &solidcraft_doc::ModelBody)]) -> Result<()> {
    // The free memory only says how many threads may work at once. Windows takes some 10 ms to tell it,
    // as long as the copy of a small part itself, so it is not asked for one body (#42177 review).
    let memory = if pairs.len() > 1 { solidcraft_kernel::available_memory_bytes() } else { None };
    let threads = super::clearance::clearance_worker_limit(pairs.len(), memory);
    // Counted and told under one lock: a thread that told its count late would set the count back.
    let checked = std::sync::Mutex::new(0);
    let told = |more: usize| {
        let mut done = checked.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *done += more;
        if let Some(watch) = solidcraft_kernel::watch::current() {
            watch.progress("checking", *done, pairs.len());
        }
    };
    told(0);
    let results = solidcraft_kernel::map_on_threads(pairs, threads, |(original, copy)| {
        if solidcraft_kernel::watch::cancelled() {
            return Err(bad(CMD, "cancelled"));
        }
        let same = same_as_original(source, original, design, copy);
        told(1);
        same
    });
    for ((original, _), result) in pairs.iter().zip(results) {
        let measured = result.unwrap_or_else(|| Err(bad(CMD, format!("the copy of body {} could not be checked", original.name))))?;
        #[cfg(test)]
        MEASURED.set(MEASURED.get() + usize::from(measured));
        #[cfg(not(test))]
        let _ = measured;
    }
    Ok(())
}

fn cloned_path(source: &Document, path: &[u64], root: u64, destination: &[u64], occurrences: &BTreeMap<u64, u64>) -> Result<Vec<u64>> {
    // The design's own root (Break Link copies a whole design) has no placement: a path in it
    // starts inside the copy.
    let start = if root == 0 {
        0
    } else {
        path.iter()
            .position(|id| source.occurrences.iter().any(|o| o.id == *id && o.component == root))
            .ok_or_else(|| bad(CMD, "copied Emboss placement is outside the copied component tree"))?
            + 1
    };
    let mut mapped = destination.to_vec();
    for id in path.iter().skip(start) {
        mapped.push(*occurrences.get(id).ok_or_else(|| bad(CMD, "copied Emboss path has an external descendant"))?);
    }
    if mapped.len() > 64 {
        return Err(bad(CMD, "copied Emboss path exceeds placement depth limit"));
    }
    Ok(mapped)
}

/// A name for a copy of `base` that isn't in `used` (and then is): numbered, or with `keep`
/// (pasting into another design, where the original isn't) `base` itself while it is free.
fn unique(base: &str, used: &mut BTreeSet<String>, keep: bool) -> String {
    let name = if keep && !used.contains(base.trim()) { base.trim().to_string() } else { solidcraft_doc::copy_name(base, |n| used.contains(n)) };
    used.insert(name.clone());
    name
}

/// Whether `built`, the bodies a feature made, are the ones its `stored` names give, one for one. A
/// name is built as stored, or as `stored (n)` when a body of that name exists already: the solids
/// of a STEP file that share a label are stored as `X`, `X`, `X` and built as `X`, `X (2)`, `X (3)`,
/// and a second import of a file builds `Aa (2)` for the stored `Aa`.
pub(super) fn named_by(stored: &[String], built: &[String]) -> bool {
    !stored.is_empty()
        && stored.len() == built.len()
        && stored.iter().zip(built).all(|(stored, built)| {
            let base = stored.trim();
            !base.is_empty()
                && (built == base
                    || built
                        .strip_prefix(base)
                        .and_then(|rest| rest.strip_prefix(" (")?.strip_suffix(')'))
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        })
}

/// The definitions under `root` (0: the whole design), parents before children.
pub(crate) fn graph(doc: &Document, root: u64) -> Result<Vec<u64>> {
    let definitions: BTreeSet<_> = doc.components.iter().map(|c| c.id).chain((root == 0).then_some(0)).collect();
    let mut children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for occurrence in &doc.occurrences {
        children.entry(occurrence.parent).or_default().push(occurrence.component);
    }
    let mut output = Vec::new();
    let mut seen = BTreeSet::new();
    let mut stack = vec![(root, Vec::<u64>::new())];
    let mut work = 0;
    while let Some((id, mut ancestors)) = stack.pop() {
        work += 1;
        if work > MAX_WORK || ancestors.len() >= 64 {
            return Err(bad(CMD, "component graph exceeds copy work limit"));
        }
        if ancestors.contains(&id) {
            return Err(bad(CMD, "component graph contains a cycle"));
        }
        if !definitions.contains(&id) {
            return Err(bad(CMD, "component graph has a missing definition"));
        }
        if !seen.insert(id) {
            continue;
        }
        output.push(id);
        ancestors.push(id);
        if let Some(children) = children.get(&id) {
            if work.saturating_add(stack.len()).saturating_add(children.len()) > MAX_WORK {
                return Err(bad(CMD, "component graph exceeds copy work limit"));
            }
            for child in children.iter().rev() {
                stack.push((*child, ancestors.clone()));
            }
        }
    }
    // A shared node may be reached by a longer path after its first DFS visit. Check the
    // longest path over the complete DAG, rather than trusting the first placement depth.
    let mut indegree: BTreeMap<u64, usize> = output.iter().map(|id| (*id, 0)).collect();
    for parent in &output {
        if let Some(edges) = children.get(parent) {
            for child in edges {
                if let Some(degree) = indegree.get_mut(child) {
                    *degree += 1;
                }
            }
        }
    }
    let mut ready = std::collections::VecDeque::from([root]);
    let mut depth = BTreeMap::from([(root, 1usize)]);
    let mut sorted = Vec::new();
    while let Some(parent) = ready.pop_front() {
        sorted.push(parent);
        let parent_depth = *depth.get(&parent).unwrap_or(&1);
        if let Some(edges) = children.get(&parent) {
            for child in edges {
                let next = parent_depth + 1;
                if next > 64 {
                    return Err(bad(CMD, "component graph exceeds copy depth limit"));
                }
                depth.entry(*child).and_modify(|d| *d = (*d).max(next)).or_insert(next);
                if let Some(degree) = indegree.get_mut(child) {
                    *degree = degree.saturating_sub(1);
                    if *degree == 0 {
                        ready.push_back(*child);
                    }
                }
            }
        }
    }
    if sorted.len() != output.len() {
        return Err(bad(CMD, "component graph contains a cycle"));
    }
    Ok(sorted)
}

/// The pieces join `id` split off its targets in `state`, in the order its `split_names` name them,
/// each with the target it was split off (empty: not known).
pub(crate) fn split_off(state: &solidcraft_doc::ModelState, id: u64) -> Vec<(String, String)> {
    let target = |piece: &str| state.body(piece).and_then(|b| b.split_from.clone()).unwrap_or_default();
    state.split_off(id).iter().map(|piece| (piece.clone(), target(piece))).collect()
}

/// Evaluated model view used by [`Source`]: either a live session's [`solidcraft_doc::Model`]
/// or the slim [`crate::CopiedModel`] stored inside a [`crate::ForeignCopy`].
pub(super) enum SourceModel<'a> {
    Live(&'a solidcraft_doc::Model),
    Copied(&'a crate::CopiedModel),
}

impl SourceModel<'_> {
    fn state(&self) -> std::sync::Arc<solidcraft_doc::ModelState> {
        match self {
            SourceModel::Live(model) => model.state(),
            SourceModel::Copied(copied) => copied.state(),
        }
    }

    fn body_count(&self, state: &solidcraft_doc::ModelState) -> usize {
        match self {
            SourceModel::Live(_) => state.bodies.len(),
            SourceModel::Copied(copied) => copied.source_body_count,
        }
    }

    fn feature_has_error(&self, id: u64) -> bool {
        match self {
            SourceModel::Live(model) => model.result(id).is_some_and(|r| r.error.is_some()),
            SourceModel::Copied(copied) => copied.results.get(&id).is_some_and(|r| r.has_error),
        }
    }

    fn result_is_active(&self, id: u64) -> bool {
        match self {
            SourceModel::Live(model) => model.result(id).is_some_and(|r| !r.skipped && r.error.is_none()),
            SourceModel::Copied(copied) => copied.results.get(&id).is_some_and(|r| !r.skipped && !r.has_error),
        }
    }

    /// The bodies feature `id` made: with `kept`, the material a cut that keeps what it removes
    /// kept (named in its `kept_names`), else the others (named in its `body_names`).
    fn created_body_names(&self, id: u64, kept: bool) -> Option<Vec<String>> {
        match self {
            SourceModel::Live(model) => model
                .result(id)
                .map(|result| result.state.bodies.iter().filter(|b| b.feature == id && b.kept_removed == kept).map(|b| b.name.clone()).collect()),
            SourceModel::Copied(copied) => copied.results.get(&id).map(|r| if kept { r.kept_bodies.clone() } else { r.created_bodies.clone() }),
        }
    }

    /// Every body feature `id` made, the kept material of a cut included.
    fn all_created_body_names(&self, id: u64) -> Option<Vec<String>> {
        let mut names = self.created_body_names(id, false)?;
        names.extend(self.created_body_names(id, true).unwrap_or_default());
        Some(names)
    }

    /// The pieces join `id` split off its targets ([`split_off`]).
    fn split_off(&self, id: u64) -> Vec<(String, String)> {
        match self {
            SourceModel::Live(model) => model.result(id).map(|r| split_off(&r.state, id)),
            SourceModel::Copied(copied) => copied.results.get(&id).map(|r| r.split_bodies.clone()),
        }
        .unwrap_or_default()
    }

    fn result_state(&self, id: u64) -> Option<std::sync::Arc<solidcraft_doc::ModelState>> {
        match self {
            SourceModel::Live(model) => model.result(id).map(|r| r.state.clone()),
            SourceModel::Copied(copied) => copied.results.get(&id).map(|r| r.external_after.clone().unwrap_or_default()),
        }
    }

    fn state_before(&self, id: u64) -> std::sync::Arc<solidcraft_doc::ModelState> {
        match self {
            SourceModel::Live(model) => model.state_before(id),
            SourceModel::Copied(copied) => copied.results.get(&id).map_or_else(|| copied.state(), |r| r.external_before.clone().unwrap_or_default()),
        }
    }

    fn edited_body(&self, id: u64) -> Option<String> {
        match self {
            SourceModel::Live(model) => edited_body_live(model, id),
            SourceModel::Copied(copied) => copied.results.get(&id).and_then(|r| r.edited_body.clone()),
        }
    }
}

/// The design Paste New copies from: its document, its evaluated model and its placements moved
/// but not yet applied. The session pasted into is the target; they are the same design for a
/// paste within one design.
pub(super) struct Source<'a> {
    pub doc: &'a Document,
    pub model: SourceModel<'a>,
    pub pending_moves: std::borrow::Cow<'a, BTreeMap<u64, Mat>>,
    /// Another design than the target: the copy can't point at anything outside it (it is
    /// refused, saying what), and the user parameters it uses come along.
    pub other_design: bool,
    /// The design's configuration table is to come too (Break Link, into a design that has
    /// none): the parameters it names are copied with those the features use.
    pub with_configs: bool,
}

impl<'a> Source<'a> {
    /// The session's own design.
    pub fn of(s: &'a Session) -> Source<'a> {
        Source { doc: &s.doc, model: SourceModel::Live(&s.model), pending_moves: s.uncaptured_moves(), other_design: false, with_configs: false }
    }

    /// Another live session's design (e.g., Break Link).
    pub fn other_design(s: &'a Session) -> Source<'a> {
        Source { doc: &s.doc, model: SourceModel::Live(&s.model), pending_moves: s.uncaptured_moves(), other_design: true, with_configs: false }
    }

    /// What was copied in another design.
    pub fn copied(copy: &'a crate::ForeignCopy) -> Source<'a> {
        Source {
            doc: &copy.doc,
            model: SourceModel::Copied(&copy.model),
            pending_moves: std::borrow::Cow::Borrowed(&copy.pending_moves),
            other_design: true,
            with_configs: false,
        }
    }
}

/// Where a copy goes: a new component under a parent, or into a component that is already there
/// (Break Link), which keeps its identity, name, placements and looks.
#[derive(Clone)]
enum Destination {
    New { parent: u64, parent_path: Option<Vec<u64>> },
    Into { component: u64, path: Vec<u64> },
}

/// What a copy made besides its reply: the names the user parameters it brought got, by their
/// names in the source, and what each thing of the source became (for its configuration table).
pub(super) struct Copied {
    pub parameters: BTreeMap<String, String>,
    pub config_maps: solidcraft_doc::config::ConfigCloneMaps,
    pub joints: BTreeMap<u64, u64>,
    /// Why the parameters only the configuration table names were left behind, and with them
    /// the table ([`Source::with_configs`]).
    pub table_refused: Option<String>,
}

/// The rule a sheet metal feature names; `None` inside: the design's own default.
fn sheet_rule_pick(kind: &FeatureKind) -> Option<&Option<String>> {
    match kind {
        FeatureKind::SheetBase { rule, .. }
        | FeatureKind::SheetContour { rule, .. }
        | FeatureKind::SheetConvert { rule, .. }
        | FeatureKind::SheetSurfaceConvert { rule, .. }
        | FeatureKind::SheetRecognize { rule, .. } => Some(rule),
        _ => None,
    }
}

/// Another design's sheet metal features keep their rule: where this design would give them a
/// different one, the source's rule comes along and the copied feature names it. This design's
/// rules and default stay as they are.
fn bring_sheet_rules(
    scratch: &mut Session,
    source: &Document,
    feats: &[Feature],
    features: &BTreeMap<u64, u64>,
    parameters: &BTreeMap<String, String>,
    generated: &BTreeSet<&str>,
) -> Result<()> {
    // A rule name the target's own features hold is taken, though its rule may be gone: they
    // read the default until a rule has that name again.
    let held: BTreeSet<String> = scratch
        .doc
        .features
        .iter()
        .filter(|f| !features.values().any(|id| *id == f.id))
        .filter_map(|f| sheet_rule_pick(&f.kind)?.clone())
        .chain(scratch.doc.sheet.active.clone())
        .collect();
    for old in feats {
        let Some(pick) = sheet_rule_pick(&old.kind) else { continue };
        let mut rule = source.sheet_rule(pick.as_deref());
        // The user parameters it reads have come along; another feature's parameter has not,
        // and a parameter of that name here is a different one.
        for (field, expr, _) in rule.fields() {
            let outside = solidcraft_doc::sheet::rule_references(field, expr)
                .into_iter()
                .find(|name| !parameters.contains_key(name) && generated.contains(name.as_str()));
            if let Some(name) = outside {
                return Err(bad(CMD, format!("the sheet metal rule {} reads {name}, a parameter of a feature that isn't copied", rule.name)));
            }
        }
        for (field, expr) in rule.fields_mut() {
            let mut map = parameters.clone();
            if field != "thickness" {
                // Outside the thickness itself, `Thickness` is the rule's own.
                map.remove("Thickness");
            }
            *expr = solidcraft_doc::clone_expression(expr, &map);
        }
        if scratch.doc.sheet_rule(pick.as_deref()) == rule {
            continue;
        }
        // `name (2)` as `copy_name` spells it: no space after a name ending in `)`.
        let numbered = format!("{}{}(", rule.name, if rule.name.ends_with(')') { "" } else { " " });
        let is_numbered = |name: &str| {
            name.strip_prefix(&numbered)
                .and_then(|rest| rest.strip_suffix(')'))
                .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        };
        let same = scratch.doc.sheet.rules.iter().find(|r| {
            let mut renamed = (*r).clone();
            renamed.name.clone_from(&rule.name);
            (r.name == rule.name || is_numbered(&r.name)) && renamed == rule
        });
        let name = match same {
            Some(same) => same.name.clone(),
            None => {
                let doc = scratch.doc_mut();
                // The first rule is the default of a design with no active one: keep it so.
                if doc.sheet.rules.is_empty() {
                    doc.sheet.rules.push(solidcraft_doc::sheet::SheetRule::steel());
                }
                let taken = |name: &str| held.contains(name) || doc.sheet.rules.iter().any(|r| r.name == name);
                if taken(&rule.name) {
                    rule.name = solidcraft_doc::copy_name(&rule.name, taken);
                }
                let name = rule.name.clone();
                doc.sheet.rules.push(rule);
                name
            }
        };
        let id = features.get(&old.id).copied().ok_or_else(|| bad(CMD, "missing feature mapping"))?;
        if let Some(
            FeatureKind::SheetBase { rule, .. }
            | FeatureKind::SheetContour { rule, .. }
            | FeatureKind::SheetConvert { rule, .. }
            | FeatureKind::SheetSurfaceConvert { rule, .. }
            | FeatureKind::SheetRecognize { rule, .. },
        ) = scratch.doc_mut().feature_mut(id).map(|f| &mut f.kind)
        {
            *rule = Some(name);
        }
    }
    Ok(())
}

/// The physical materials the source design defines come with the copied bodies that use them:
/// this design's of that name where its values are the same, else a copy, numbered where the
/// name is taken. Each brings its contact properties (`material.contact`), and one that differs in
/// them is another material. `assigned`: each copy's name with the material its body is made of in
/// `source`. `steps`: the copied features, which may give their bodies one.
pub(super) fn bring_materials(scratch: &mut Session, source: &Document, assigned: &[(String, String)], steps: &[u64]) -> Result<()> {
    let mut brought: BTreeMap<&str, String> = BTreeMap::new();
    let steps: Vec<(u64, String)> =
        steps.iter().filter_map(|id| Some((*id, scratch.doc.feature(*id)?.material.as_ref()?.named()?.to_string()))).collect();
    let bodies = assigned.iter().map(|(new, used)| (Err(new), used));
    for (new, used) in bodies.chain(steps.iter().map(|(id, used)| (Ok(*id), used))) {
        let Some(definition) = source.user_materials.iter().find(|m| m.name.eq_ignore_ascii_case(used)) else { continue };
        let name = match brought.get(definition.name.as_str()) {
            Some(name) => name.clone(),
            None => {
                // Short enough that a number keeps it within a material name's 128 bytes.
                let stem = super::materials::cut_name(&definition.name, super::materials::NAME_BYTES - 8).trim_start().to_string();
                // `stem (2)` as `copy_name` spells it: no space after a name ending in `)`.
                let numbered = format!("{stem}{}(", if stem.ends_with(')') { "" } else { " " });
                let is_numbered = |name: &str| {
                    name.strip_prefix(&numbered)
                        .and_then(|rest| rest.strip_suffix(')'))
                        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                };
                let contact = source.material_contact(&definition.name);
                let same_values = |m: &&solidcraft_doc::UserMaterial| {
                    m.density == definition.density
                        && m.appearance == definition.appearance
                        && m.physical_card == definition.physical_card
                        && scratch.doc.material_contact(&m.name) == contact
                };
                let materials = &scratch.doc.user_materials;
                // Its own name first, then a numbered copy an earlier paste made.
                let same = materials
                    .iter()
                    .filter(same_values)
                    .find(|m| m.name.eq_ignore_ascii_case(&definition.name))
                    .or_else(|| materials.iter().filter(same_values).find(|m| is_numbered(&m.name)));
                let name = match same {
                    Some(material) => material.name.clone(),
                    None => {
                        if scratch.doc.user_materials.len() >= solidcraft_doc::MAX_USER_MATERIALS {
                            return Err(bad(CMD, format!("a design defines at most {} materials", solidcraft_doc::MAX_USER_MATERIALS)));
                        }
                        let mut material = definition.clone();
                        if scratch.doc.material_name(&material.name).is_some() {
                            material.name = solidcraft_doc::copy_name(&stem, |name| scratch.doc.material_name(name).is_some());
                        }
                        let name = material.name.clone();
                        scratch.doc_mut().user_materials.push(material);
                        scratch.doc_mut().set_material_contact(&name, contact);
                        name
                    }
                };
                brought.insert(definition.name.as_str(), name.clone());
                name
            }
        };
        match new {
            Err(body) => {
                scratch.doc_mut().materials.insert(body.clone(), name);
            }
            Ok(id) => {
                if let Some(f) = scratch.doc_mut().feature_mut(id) {
                    f.material = Some(solidcraft_doc::FeatureMaterial::Named(name));
                }
            }
        }
    }
    Ok(())
}

/// The contact properties (`material.contact`) `source` gives the built-in materials its `bodies`
/// are made of, for each this design has none of its own for.
pub(super) fn bring_built_in_contacts<'a>(scratch: &mut Session, source: &Document, bodies: impl IntoIterator<Item = &'a String>) {
    if source.material_contacts.is_empty() {
        return;
    }
    let used: std::collections::BTreeSet<String> = bodies.into_iter().map(|body| source.body_material(body)).collect();
    for material in used {
        scratch.doc_mut().take_built_in_contact(source, &material);
    }
}

/// The visual style and edge settings of the body `old` and its plastic
/// rule, for its copy `new`. A rule the source design made or edited comes along where this
/// design has none of its name, naming the parameters by their names here.
fn copy_body_settings(scratch: &mut Session, source: &Document, old: &str, new: &str, parameters: &BTreeMap<String, String>) {
    if let Some(&style) = source.body_visual_styles.get(old) {
        scratch.doc_mut().body_visual_styles.insert(new.to_string(), style);
    }
    if source.edgeless_bodies.contains(old) {
        scratch.doc_mut().edgeless_bodies.insert(new.to_string());
    }
    if source.triangle_edge_bodies.contains(old) {
        scratch.doc_mut().triangle_edge_bodies.insert(new.to_string());
    }
    if let Some(name) = source.plastic.assigned.get(old) {
        if scratch.doc.plastic_rule(name).is_none()
            && let Some(mut rule) = source.plastic_rule(name)
        {
            for (field, expr) in rule.fields_mut() {
                let mut map = parameters.clone();
                if field != "thickness" {
                    // Outside the thickness itself, `Thickness` is the rule's own.
                    map.remove("Thickness");
                }
                *expr = solidcraft_doc::clone_expression(expr, &map);
            }
            scratch.doc_mut().plastic.rules.push(rule);
        }
        scratch.doc_mut().plastic.assigned.insert(new.to_string(), name.clone());
    }
}

/// The print face of `old`, held on its copy `new` by the same face of the copied features.
fn copy_print_face(scratch: &mut Session, source: &Document, old: &str, new: &str, features: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>) {
    let Some(mut face) = source.print_faces.get(old).cloned() else { return };
    face.body = new.to_string();
    face.name = solidcraft_doc::remap_topology(&face.name, features, bodies);
    face.origin_feature = features.get(&face.origin_feature).copied().unwrap_or(face.origin_feature);
    if let Some(certificate) = &mut face.certificate {
        certificate.remap_features(features);
    }
    scratch.doc_mut().print_faces.insert(new.to_string(), face);
}

/// What to say of the weld-on parts among `components` (each with its copy) that come without their weld: those that
/// stand on a part that is not copied, and all of another design.
fn welds_left(source: &Document, state: &solidcraft_doc::ModelState, components: &BTreeMap<u64, u64>, other_design: bool) -> Vec<String> {
    let held = components.keys().filter_map(|c| source.weld_parts.get(c)?.weld);
    let welds: Vec<_> = held.filter_map(|id| source.welds.iter().find(|w| w.id == id)).collect();
    if welds.is_empty() {
        return Vec::new();
    }
    let owners: BTreeMap<String, u64> = source.body_frames_with_source(state).into_iter().map(|(name, _, owner, ..)| (name, owner)).collect();
    let copied = |body: &String| owners.get(body).is_some_and(|owner| components.contains_key(owner));
    let left = welds.into_iter().filter(|w| other_design || !w.settings.picks.values().flatten().filter_map(|p| p.body.as_ref()).all(copied));
    left.map(|w| format!("weld {} stays with the original: weld the copied part again with Weld-on Parts", w.name())).collect()
}

/// An independent copy of `component` (and what it holds), from the session's own design, into
/// `parent`.
pub(super) fn paste(
    s: &mut Session,
    component: u64,
    source_occurrence: Option<Occurrence>,
    transform: Mat,
    parent: u64,
    params: &Value,
) -> Result<Value> {
    // An edited Combine needs the part as it was just before the Combine. Only the
    // source ends there. Keep the full destination for names, folders and later features.
    let mut origin = Source::of(s);
    let mut before;
    // Only Combine runs its input copies with the marker immediately before the
    // edited feature. A Move that copies a component still needs the whole history.
    if let Some(at) = s.doc.marker
        && let Some(id) = s.redefining
        && s.doc.features.get(at).is_some_and(|f| f.id == id && f.suppressed)
    {
        before = (*s.doc).clone();
        before.features.truncate(at);
        before.marker = None;
        origin.doc = &before;
    }
    let (scratch, out) = build(s, &origin, component, source_occurrence, transform, parent, None, params)?;
    s.accept_computed(scratch)?;
    Ok(out)
}

/// [`paste`] from `origin` into `s`: the computed session to accept, and what the paste made.
/// `parent_path`: the placement of `parent` the copy is placed by (default: the source
/// placement's parent's).
#[allow(clippy::too_many_arguments)]
pub(super) fn build(
    s: &Session,
    origin: &Source<'_>,
    component: u64,
    source_occurrence: Option<Occurrence>,
    transform: Mat,
    parent: u64,
    parent_path: Option<Vec<u64>>,
    params: &Value,
) -> Result<(Session, Value)> {
    build_to_retried(s, origin, component, source_occurrence, transform, Destination::New { parent, parent_path }, params).map(|(s, out, _)| (s, out))
}

/// [`build`] of the contents of `component` of another design (0: the whole design) into
/// `into`, a component of `s` placed at `path`: its features, sketches, subcomponents, joints,
/// looks and the user parameters they use become `into`'s, in its own coordinates. `into` keeps
/// its name, part properties, placements and looks. For Break Link, which brings a linked
/// design's history in.
pub(super) fn build_into(s: &Session, origin: &Source<'_>, component: u64, into: u64, path: Vec<u64>) -> Result<(Session, Value, Copied)> {
    build_to_retried(s, origin, component, None, solidcraft_doc::IDENTITY, Destination::Into { component: into, path }, &Value::Null)
}

/// The body of a feature that edits one body at its picked faces, where it names none: it edits the
/// body nearest its first pick.
fn picked_face_body(kind: &mut FeatureKind) -> Option<&mut Option<BodyName>> {
    match kind {
        FeatureKind::Shell { body, .. }
        | FeatureKind::Dome { body, .. }
        | FeatureKind::Draft { body, .. }
        | FeatureKind::Dogbone { body, .. }
        | FeatureKind::OffsetFace { body, .. }
        | FeatureKind::DeleteFace { body, .. }
        | FeatureKind::ReplaceFace { body, .. }
        | FeatureKind::Boss { body, .. }
        | FeatureKind::Lip { body, .. }
        | FeatureKind::SnapFit { body, .. }
        | FeatureKind::Rest { body, .. } => Some(body).filter(|body| body.is_none()),
        FeatureKind::SplitFace { body, face_bodies, .. } if face_bodies.is_empty() && body.is_none() => Some(body),
        _ => None,
    }
}

/// The one body feature `id` changed, from the model just before it and just after it.
pub(crate) fn edited_body_live(model: &solidcraft_doc::Model, id: u64) -> Option<String> {
    let after = &model.result(id)?.state;
    let before = model.state_before(id);
    let mut changed = before.bodies.iter().filter(|b| after.body(&b.name).is_some_and(|a| !a.body.same(&b.body)));
    let name = changed.next()?.name.clone();
    changed.next().is_none().then_some(name)
}

/// The body a fillet, chamfer or dogbone that names none rounded, where it changed only that one.
fn edited_blend_body(origin: &Source<'_>, f: &Feature) -> Option<String> {
    matches!(f.kind, FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. } | FeatureKind::Dogbone { .. })
        .then(|| origin.model.edited_body(f.id))
        .flatten()
}

/// The body each edge of a fillet or chamfer that rounds several bodies was picked on, one for
/// one. Empty for any other feature, and where the body of an edge isn't known.
fn blend_edge_bodies(origin: &Source<'_>, f: &Feature) -> Vec<String> {
    let (FeatureKind::Fillet { edges, body: None, .. } | FeatureKind::Chamfer { edges, body: None, .. }) = &f.kind else {
        return Vec::new();
    };
    let picks = solidcraft_doc::blend_picks(&origin.model.state_before(f.id), &None, &solidcraft_doc::plain(edges));
    if picks.len() == edges.len() { picks.into_iter().map(|pick| pick.body).collect() } else { Vec::new() }
}

#[derive(Clone)]
enum ExternalBodyChange {
    Freeze { body: Box<solidcraft_doc::ModelBody>, src_idx: usize, feat_name: String },
    Remove(u64),
}

#[derive(Clone)]
struct FrozenBodyInfo {
    import_id: u64,
    /// The feature that made the body in the source.
    maker: u64,
    source_cut_idx: usize,
    face_map: BTreeMap<String, Option<String>>,
}

/// What the copy of a feature records of the piece that keeps the name of the body `maker` made
/// ([`Feature::name_kept_by`]). A body that came in from outside is made by the import that stands in
/// for it in the copy, and has that import's faces: `bases` are the ones the feature may be on.
fn copied_piece<'a>(
    maker: u64,
    piece: &str,
    bases: impl Iterator<Item = &'a FrozenBodyInfo>,
    features: &BTreeMap<u64, u64>,
    bodies: &BTreeMap<String, String>,
) -> Vec<(u64, String)> {
    use solidcraft_doc::naming::strip_piece;
    let bases: Vec<&FrozenBodyInfo> = bases.filter(|base| base.maker == maker).collect();
    if bases.is_empty() {
        return features.get(&maker).map(|id| (*id, solidcraft_doc::remap_topology(piece, features, bodies))).into_iter().collect();
    }
    let on_base = |base: &&FrozenBodyInfo| {
        // A split, a join, and a cut beside the face it made (#43524), record a face of the body
        // without the number of its piece. Only the piece that keeps the name has faces of that name,
        // so any one of them tells it.
        let of_import = base.face_map.iter().filter(|(name, _)| strip_piece(name) == piece).find_map(|(_, now)| now.clone());
        // A cut records a face it made, which may be told from others by faces of the body.
        let remap = |piece: &str| solidcraft_doc::remap_topology_faces(piece, features, bodies, &base.face_map).ok();
        Some((base.import_id, of_import.or_else(|| remap(piece)).or_else(|| remap(strip_piece(piece)))?))
    };
    bases.iter().filter_map(on_base).collect()
}

/// The pieces that each transfer of `feats` took along with the bodies it names (`pieces_left`), by
/// the transfer's id.
fn pieces_taken<'a>(
    feats: impl IntoIterator<Item = &'a Feature>,
    origin: &Source<'_>,
    body_comp: &dyn Fn(&solidcraft_doc::ModelBody) -> u64,
) -> BTreeMap<u64, Vec<String>> {
    let mut taken = BTreeMap::new();
    for f in feats {
        if f.suppressed || !matches!(f.kind, FeatureKind::BodyTransfer { pieces_left: Some(_), .. }) || !origin.model.result_is_active(f.id) {
            continue;
        }
        let Some(after) = origin.model.result_state(f.id) else { continue };
        let pieces = pieces_moved(&f.kind, &origin.model.state_before(f.id), &after, body_comp);
        if !pieces.is_empty() {
            taken.insert(f.id, pieces);
        }
    }
    taken
}

/// The bodies that transfer `kind` moved without naming them, from the states `before` and `after` it.
pub(crate) fn pieces_moved(
    kind: &FeatureKind,
    before: &solidcraft_doc::ModelState,
    after: &solidcraft_doc::ModelState,
    body_comp: &dyn Fn(&solidcraft_doc::ModelBody) -> u64,
) -> Vec<String> {
    let FeatureKind::BodyTransfer { bodies, from, to, pieces_left: Some(_), .. } = kind else { return Vec::new() };
    if from == to {
        return Vec::new();
    }
    let was = before.bodies_by_name();
    let named: BTreeSet<&str> = bodies.iter().map(|b| b.0.as_str()).collect();
    let came = |b: &&solidcraft_doc::ModelBody| {
        b.transferred
            && b.component == *to
            && !named.contains(b.name.as_str())
            && was.get(b.name.as_str()).copied().is_some_and(|was| body_comp(was) == *from)
    };
    after.bodies.iter().filter(came).map(|b| b.name.clone()).collect()
}

fn is_external_entry(
    f: &Feature,
    selected: &BTreeSet<u64>,
    body_name: &str,
    taken: &BTreeMap<u64, Vec<String>>,
    origin: &Source<'_>,
    source: &Document,
) -> bool {
    !f.suppressed
        && matches!(
            &f.kind,
            FeatureKind::BodyTransfer { bodies, from, to, .. }
                if !selected.contains(from)
                    && selected.contains(to)
                    && (bodies.iter().any(|b| *b == body_name) || taken.get(&f.id).is_some_and(|names| names.iter().any(|n| n == body_name)))
                    && origin.model.result_is_active(f.id)
                    && origin
                        .model
                        .result_state(f.id)
                        .is_some_and(|st| st.body(body_name).is_some_and(|entered| source.model_body_component(entered) == *to))
        )
}

fn flatten_frozen_faces(by_body: &BTreeMap<String, FrozenBodyInfo>) -> BTreeMap<String, Option<String>> {
    let mut flat = BTreeMap::new();
    for info in by_body.values() {
        for (name, mapped) in &info.face_map {
            flat.entry(name.clone())
                .and_modify(|previous| {
                    if *previous != *mapped {
                        *previous = None;
                    }
                })
                .or_insert_with(|| mapped.clone());
        }
    }
    flat
}

/// The note that `body` needs repair, when the kernel refuses it or its check fails it: the copy
/// is the same geometry, so it is marked as the original is.
fn needs_repair(name: &str, body: &solidcraft_kernel::Body) -> Vec<solidcraft_kernel::ImportIssue> {
    let (faces, why) = if let Some(refusal) = body.smlib_refusal() {
        let at = refusal.face.map(|f| format!(" (face {})", f + 1)).unwrap_or_default();
        (usize::from(refusal.face.is_some()), format!("{}{at}", refusal.why))
    } else if let Ok(solidcraft_kernel::Checked::Failed(check)) = solidcraft_kernel::failing_check(body) {
        (0, format!("SMLib's check fails it: {check}"))
    } else {
        return Vec::new();
    };
    let kind = if body.is_surface() { "surface" } else { "solid" };
    vec![solidcraft_kernel::ImportIssue {
        kind: solidcraft_kernel::IssueKind::NeedsRepair,
        item: None,
        part: name.to_string(),
        paths: Vec::new(),
        faces,
        times: 1,
        detail: format!("{kind} '{name}': needs repair before it can be modelled: {why}"),
    }]
}

#[allow(clippy::too_many_arguments)]
fn freeze_body_snapshot(
    scratch: &mut Session,
    source: &Document,
    origin: &Source<'_>,
    base: &solidcraft_doc::ModelBody,
    new_name: String,
    into: u64,
    used_features: &mut BTreeSet<String>,
    new_ids: &mut Vec<u64>,
    frozen: &mut Vec<String>,
    mesh_error: &str,
) -> Result<(u64, BTreeMap<String, Option<String>>)> {
    if base.body.is_mesh() {
        return Err(bad(CMD, mesh_error));
    }
    let offset = source.model_body_offset(base).copied().unwrap_or(solidcraft_doc::IDENTITY);
    let geometry = solidcraft_kernel::transform_matrix(&base.body, offset)?;
    // Kept as the kernel's own record, face for face: written to STEP and read back, an imported
    // body that needs repair came back as another shape, and a large component took minutes
    // (#35940, #27695).
    let body = solidcraft_kernel::NativeRecordBody { name: base.name.clone(), body: &geometry, issues: needs_repair(&base.name, &base.body) };
    let (records, _) = solidcraft_kernel::records_from_bodies(&base.name, &[body])?;
    // From another design it is named as what it is there, an imported body, numbered as
    // the timeline numbers its features ("BodyImport1").
    let feature_name = if origin.other_design {
        let name = (1..=MAX_WORK + 1).map(|n| format!("BodyImport{n}")).find(|n| !used_features.contains(n)).unwrap_or_else(|| "BodyImport".into());
        used_features.insert(name.clone());
        name
    } else {
        unique(&format!("{} Base", base.name), used_features, false)
    };
    let id = scratch.doc_mut().add_feature_in(
        FeatureKind::Import {
            file: format!("{} independent base", base.name),
            step: "".into(),
            components: Vec::new(),
            skip: Vec::new(),
            records: Some(records),
            body_index: None,
        },
        Some(&feature_name),
        into,
    )?;
    if let Some(f) = scratch.doc_mut().feature_mut(id) {
        f.body_names = vec![new_name];
    }
    let mut destinations = BTreeMap::new();
    for (index, history) in geometry.history().into_iter().flat_map(|h| &h.faces).enumerate() {
        if let [solidcraft_kernel::history::FaceOrigin::Face { operand: 0, face }] = history.origins.as_slice() {
            let mapped = Some(format!("F{id}:face:{index}"));
            destinations.entry(*face).and_modify(|previous| *previous = None).or_insert(mapped);
        }
    }
    let mut face_map = BTreeMap::new();
    for (index, name) in solidcraft_doc::naming::face_names(base).iter().enumerate() {
        if name.is_empty() {
            continue;
        }
        let mapped = if solidcraft_doc::naming::face_name_exact(base, index) { destinations.get(&index).cloned().flatten() } else { None };
        face_map
            .entry(name.clone())
            .and_modify(|previous| {
                if *previous != mapped {
                    *previous = None;
                }
            })
            .or_insert(mapped);
    }
    new_ids.push(id);
    if !frozen.contains(&base.name) {
        frozen.push(base.name.clone());
    }
    Ok((id, face_map))
}

fn build_to_retried(
    s: &Session,
    origin: &Source<'_>,
    component: u64,
    source_occurrence: Option<Occurrence>,
    transform: Mat,
    destination: Destination,
    params: &Value,
) -> Result<(Session, Value, Copied)> {
    let demoted = BTreeSet::new();
    let (attempt, brought_ids) = build_to_attempt(s, origin, component, source_occurrence.clone(), transform, &destination, params, &demoted);
    match attempt {
        Ok(res) => Ok(res),
        Err(_) if !brought_ids.is_empty() => {
            let demoted: BTreeSet<u64> = brought_ids.into_iter().collect();
            let (fallback, _) = build_to_attempt(s, origin, component, source_occurrence, transform, &destination, params, &demoted);
            fallback
        }
        Err(err) => Err(err),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_to_attempt(
    s: &Session,
    origin: &Source<'_>,
    component: u64,
    source_occurrence: Option<Occurrence>,
    transform: Mat,
    destination: &Destination,
    params: &Value,
    demoted_external: &BTreeSet<u64>,
) -> (Result<(Session, Value, Copied)>, Vec<u64>) {
    let mut brought_ids = Vec::new();
    let res = build_to(s, origin, component, source_occurrence, transform, destination, params, demoted_external, &mut brought_ids);
    (res, brought_ids)
}

#[allow(clippy::too_many_arguments)]
fn build_to(
    s: &Session,
    origin: &Source<'_>,
    component: u64,
    source_occurrence: Option<Occurrence>,
    transform: Mat,
    destination: &Destination,
    params: &Value,
    demoted_external: &BTreeSet<u64>,
    brought_ids_out: &mut Vec<u64>,
) -> Result<(Session, Value, Copied)> {
    let (parent, into) = match destination {
        Destination::New { parent, .. } => (*parent, None),
        Destination::Into { component, .. } => (0, Some(*component)),
    };
    if component == 0 && into.is_none() {
        return Err(bad(CMD, "component graph has a missing definition"));
    }
    let source = origin.doc;
    let source_parameters: BTreeMap<_, _> = source.params.iter().map(|p| (p.name.as_str(), p)).collect();
    let generated_parameters: BTreeSet<_> = source
        .params
        .iter()
        .filter(|p| p.model)
        .map(|p| p.name.as_str())
        .chain(source.features.iter().flat_map(|f| f.param_names.iter().map(String::as_str)))
        .chain(source.features.iter().flat_map(|f| match &f.kind {
            FeatureKind::Sketch { sketch, .. } => sketch.driven_dimension_params().into_iter().map(String::as_str).collect::<Vec<_>>(),
            _ => Vec::new(),
        }))
        .collect();
    let definitions = graph(source, component)?;
    let definition_records: BTreeMap<_, _> = source.components.iter().map(|c| (c.id, c)).collect();
    let selected: BTreeSet<_> = definitions.iter().copied().collect();
    if source.marker.is_some_and(|m| m < source.features.len()) {
        return Err(bad(CMD, "move the timeline marker to the end before Paste New"));
    }
    if origin.other_design && s.doc.marker.is_some_and(|m| m < s.doc.features.len()) {
        return Err(bad(CMD, "move the timeline marker to the end in this design before pasting"));
    }
    // Break Link leaves the design's configurations behind, and a placement the active one
    // suppresses would show without them.
    let staying = if into.is_some() { LeftOut::of(source) } else { LeftOut::default() };
    let owned_feats: Vec<Feature> =
        source.features.iter().filter(|f| selected.contains(&f.component) && !staying.patterns.contains(&f.id)).cloned().collect();
    if owned_feats.len() + source.features.len() > MAX_WORK {
        return Err(bad(CMD, "too many features to copy"));
    }
    for f in &owned_feats {
        if origin.model.feature_has_error(f.id) {
            return Err(bad(CMD, format!("source feature {} has an evaluation error", f.name)));
        }
    }
    let state = origin.model.state();
    if origin.model.body_count(&state) > MAX_WORK {
        return Err(bad(CMD, "body set exceeds copy work limit"));
    }
    if source.next_id.checked_add(100_000).is_none() {
        return Err(bad(CMD, "copy id allocation exceeds supported range"));
    }
    let owned_features: BTreeSet<_> = owned_feats.iter().map(|f| f.id).collect();
    let external::ExternalPlan { plan_feats: feats, brought, mut interval_changes, first_external_creation_slot, fold_notices } =
        external::plan_external_features(source, origin, component, &selected, &owned_features, &generated_parameters, demoted_external);
    brought_ids_out.extend(brought.iter().filter(|(_, b)| !b.is_dependency).map(|(id, _)| *id));
    if feats.len() + source.features.len() > MAX_WORK {
        return Err(bad(CMD, "too many features to copy"));
    }
    let mut scratch = s.scratch();
    let mut components = BTreeMap::new();
    let mut occurrences = BTreeMap::new();
    let mut features = BTreeMap::new();
    let mut names = BTreeMap::new();
    let mut bodies = BTreeMap::new();
    let mut parameters = BTreeMap::new();
    // Names are numbered among their own kind, against the names the target has: a component
    // named after its body takes the same number as the body's copy, and neither skips one the
    // other took.
    let mut used_components: BTreeSet<String> = s.doc.components.iter().map(|c| c.name.clone()).collect();
    let mut used_features: BTreeSet<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
    let mut used_bodies: BTreeSet<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    // Bodies made later are absent from the rolled-back model but still own their names.
    if let Some(at) = s.doc.marker {
        for f in s.doc.features.iter().skip(at) {
            used_bodies.extend(f.body_names.iter().chain(&f.kept_names).chain(&f.split_names).cloned());
        }
    }
    let mut new_ids = Vec::new();
    let mut frozen = Vec::new();
    // Allocate definitions, discarding their automatic placeholder occurrence except root.
    for old in &definitions {
        if *old == component
            && let Some(into) = into
        {
            components.insert(*old, into);
            continue;
        }
        let c = definition_records.get(old).ok_or_else(|| bad(CMD, "missing definition"))?;
        let mapped_parent = if *old == component {
            parent
        } else {
            components.get(&c.parent).copied().unwrap_or(*components.get(&component).ok_or_else(|| bad(CMD, "missing clone root"))?)
        };
        let name = unique(&c.name, &mut used_components, origin.other_design);
        let new = scratch.doc_mut().add_component(Some(&name), mapped_parent)?;
        // A copy keeps the definition's part properties.
        if let Some(added) = scratch.doc_mut().components.iter_mut().find(|x| x.id == new) {
            added.metadata = c.metadata.clone();
            added.properties = c.properties.clone();
            added.name_split = c.name_split.clone();
            added.identification_color = c.identification_color;
            added.physical_override = c.physical_override;
            added.history_hidden = c.history_hidden;
        }
        if let Some(&uniform) = source.identification.assemblies.get(old) {
            scratch.doc_mut().identification.assemblies.insert(new, uniform);
        }
        components.insert(*old, new);
        if *old != component {
            scratch.doc_mut().occurrences.retain(|o| o.component != new);
        }
    }
    let root = *components.get(&component).ok_or_else(|| bad(CMD, "missing clone root"))?;
    let (root_occurrence, clone_path) = match destination {
        Destination::Into { path, .. } => (*path.last().ok_or_else(|| bad(CMD, "missing cloned placement"))?, path.clone()),
        Destination::New { parent_path, .. } => {
            let root_occurrence = scratch.doc.occurrence_of(root).map(|o| o.id).ok_or_else(|| bad(CMD, "missing cloned placement"))?;
            let mut clone_path = if let Some(path) = parent_path {
                path.clone()
            } else if let Some(o) = source_occurrence.as_ref().filter(|o| o.parent == parent) {
                // Into the source placement's own parent: through the parent placement it was picked in.
                // Into another parent, that path leads elsewhere, so the parent's own path is used.
                let mut path = super::component::occurrence_path(s, params, o.id, CMD)?;
                path.pop();
                path
            } else {
                s.doc.first_path(parent)
            };
            clone_path.push(root_occurrence);
            if let Some(o) = scratch.doc_mut().occurrences.iter_mut().find(|o| o.id == root_occurrence) {
                o.transform = transform;
                // A copy starts free, even of a grounded part (#2804); the parts inside it keep theirs.
                o.grounded = false;
                o.bom_type = source_occurrence.as_ref().and_then(|o| o.bom_type);
            }
            (root_occurrence, clone_path)
        }
    };
    if let Some(o) = &source_occurrence {
        occurrences.insert(o.id, root_occurrence);
    }
    // A whole design copied into a component: what its joints hold to the design itself (its
    // root, placement 0) they hold to the component's placement.
    if component == 0 && into.is_some() {
        occurrences.insert(0, root_occurrence);
    }
    let comes = |o: &&Occurrence| selected.contains(&o.parent) && !staying.placements.contains(&o.id) && !staying.unseen.contains(&o.id);
    for old in source.occurrences.iter().filter(comes) {
        let child = *components.get(&old.component).ok_or_else(|| bad(CMD, "missing child definition"))?;
        let owner = *components.get(&old.parent).ok_or_else(|| bad(CMD, "missing parent definition"))?;
        let pose = origin.pending_moves.get(&old.id).copied().unwrap_or(old.transform);
        if !super::component::valid_position(&pose) {
            return Err(bad(CMD, "invalid internal pending occurrence transform"));
        }
        let id = scratch.doc_mut().add_occurrence(child, owner, pose)?;
        if let Some(o) = scratch.doc_mut().occurrences.iter_mut().find(|o| o.id == id) {
            o.grounded = old.grounded;
            o.bom_type = old.bom_type;
        }
        occurrences.insert(old.id, id);
    }
    // A placement a copied Pattern of components made that is not copied (placed outside the
    // copy, or gone) keeps its place in the copied pattern's list, under an id of the copy that
    // names no placement, as a gone one does in the original. The list is read in blocks of one
    // length for each component, so the pattern's other copies stay in their own blocks with
    // their joints; the copied pattern places that one again where it is next placed.
    let mut not_copied = BTreeMap::new();
    for f in &feats {
        let FeatureKind::Pattern { occurrences: copies, .. } = &f.kind else { continue };
        for copy in copies.iter().filter(|copy| !occurrences.contains_key(copy)) {
            if let std::collections::btree_map::Entry::Vacant(slot) = not_copied.entry(*copy) {
                slot.insert(scratch.doc_mut().allocate_model_id()?);
            }
        }
    }
    // Collect historical outputs too: a later Combine may have consumed a named tool body.
    let mut outputs: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    // The names the bodies of a feature have in the model, where they are its stored names, numbered.
    let mut shown: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    // The material a cut that keeps what it removes kept, named apart from the bodies it makes.
    let mut kept: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    // The pieces a join split off, which count as made by the feature that made its target.
    let mut split: BTreeMap<u64, Vec<(String, String)>> = BTreeMap::new();
    for f in &feats {
        // Its names as the material has them, and the names stored past them for more pieces.
        let made = origin.model.created_body_names(f.id, true).unwrap_or_default();
        let names = f.kept_names_pinned(&made).unwrap_or_else(|| f.kept_names.clone());
        for name in names.iter().filter(|name| !name.is_empty()) {
            bodies.entry(name.clone()).or_insert_with(|| unique(name, &mut used_bodies, origin.other_design));
        }
        if !names.is_empty() {
            kept.insert(f.id, names);
        }
        if let Some(created) = origin.model.created_body_names(f.id, false) {
            for name in &created {
                bodies.entry(name.clone()).or_insert_with(|| unique(name, &mut used_bodies, origin.other_design));
            }
            if named_by(&f.body_names, &created) {
                shown.insert(f.id, created.clone());
            }
            outputs.insert(f.id, created);
        }
        let pieces = origin.model.split_off(f.id);
        for (name, _) in &pieces {
            bodies.entry(name.clone()).or_insert_with(|| unique(name, &mut used_bodies, origin.other_design));
        }
        if !pieces.is_empty() {
            split.insert(f.id, pieces);
        }
        // Later features name a body as the model shows it. Where that differs from the stored name,
        // the stored name is only a label (the first body of another import may be called so).
        if !shown.contains_key(&f.id) {
            for name in &f.body_names {
                if !name.is_empty() {
                    bodies.entry(name.clone()).or_insert_with(|| unique(name, &mut used_bodies, origin.other_design));
                }
            }
        }
        if bodies.len() > MAX_WORK {
            return Err(bad(CMD, "historical body set exceeds copy work limit"));
        }
    }
    let source_feature_components: std::collections::HashMap<u64, u64> = source.features.iter().map(|f| (f.id, f.component)).collect();
    let source_body_comp = |b: &solidcraft_doc::ModelBody| source.model_body_component_with(b, |id| source_feature_components.get(&id).copied());
    let mut frozen_info_by_body: BTreeMap<String, FrozenBodyInfo> = BTreeMap::new();
    let mut live_in_scratch: BTreeSet<String> = BTreeSet::new();
    let mut externally_removed: BTreeSet<String> = BTreeSet::new();
    let mut initial_entry_feature: BTreeMap<String, u64> = BTreeMap::new();
    // A piece a copied join splits off a body from outside is made again by the join's copy.
    let split_here: BTreeSet<&str> = split.values().flatten().map(|(name, _)| name.as_str()).collect();
    let from_outside = |b: &solidcraft_doc::ModelBody| !owned_features.contains(&b.feature) && !split_here.contains(b.name.as_str());
    let taken = pieces_taken(&feats, origin, &source_body_comp);
    for body in state.bodies.iter().filter(|b| selected.contains(&source_body_comp(b)) && from_outside(b)) {
        // An external transfer establishes the local baseline in this graph.
        // Freeze AFTER that boundary, then replay it as an identity ownership event.
        let entry = feats.iter().find(|f| is_external_entry(f, &selected, &body.name, &taken, origin, source));
        if entry.is_none() && first_external_creation_slot.get(&body.name).is_some_and(|&slot| slot > 0) {
            continue;
        }
        let before = feats.iter().find_map(|f| {
            let before = origin.model.state_before(f.id);
            let prior = before.body(&body.name)?;
            let after_state = origin.model.result_state(f.id)?;
            let after = after_state.body(&body.name);
            if after.is_none_or(|after| !prior.body.same(&after.body)) { Some(before) } else { None }
        });
        let entered = entry.and_then(|f| origin.model.result_state(f.id));
        let default_base =
            entered.as_ref().and_then(|st| st.body(&body.name)).or_else(|| before.as_ref().and_then(|st| st.body(&body.name))).unwrap_or(body);
        let entry_id = entry.map(|f| f.id);
        let first_substantive_slot = feats.iter().position(|f| origin.model.result_is_active(f.id) && Some(f.id) != entry_id).unwrap_or(feats.len());
        let hoisted = interval_changes
            .get(..=first_substantive_slot)
            .and_then(|slice| slice.iter().rev().find_map(|map| map.get(&body.name)))
            .and_then(|ev| match ev {
                ExternalBodyChange::Freeze { body: snap, src_idx, .. }
                    if entry.is_none_or(|e| matches!(&e.kind, FeatureKind::BodyTransfer { to, .. } if source_body_comp(snap) == *to)) =>
                {
                    Some(((**snap).clone(), *src_idx))
                }
                _ => None,
            });
        let (base, cut_idx) = if let Some((snap, src_idx)) = hoisted {
            for map in interval_changes.iter_mut().take(first_substantive_slot + 1) {
                map.remove(&body.name);
            }
            (snap, src_idx)
        } else {
            let idx = entry_id.and_then(|id| source.feature_index(id)).unwrap_or(source.features.len());
            (default_base.clone(), idx)
        };
        let baseline_component = source_body_comp(&base);
        let into_comp = *components.get(&baseline_component).ok_or_else(|| bad(CMD, "reassigned baseline is outside copied component graph"))?;
        let new_name = bodies.entry(body.name.clone()).or_insert_with(|| unique(&body.name, &mut used_bodies, origin.other_design)).clone();
        let (import_id, face_map) = freeze_body_snapshot(
            &mut scratch,
            source,
            origin,
            &base,
            new_name,
            into_comp,
            &mut used_features,
            &mut new_ids,
            &mut frozen,
            "Paste New of a reassigned mesh body is not supported yet",
        )?;
        frozen_info_by_body.insert(body.name.clone(), FrozenBodyInfo { import_id, maker: base.feature, source_cut_idx: cut_idx, face_map });
        live_in_scratch.insert(body.name.clone());
        if let Some(id) = entry_id {
            initial_entry_feature.insert(body.name.clone(), id);
        }
    }
    // Allocate all history IDs before rewriting any forward reference, interleaved with any
    // external body updates or removals at their timeline intervals.
    let mut frozen_faces_at_feat: Vec<BTreeMap<String, Option<String>>> = Vec::with_capacity(feats.len());
    let mut frozen_info_at_feat: Vec<BTreeMap<String, FrozenBodyInfo>> = Vec::with_capacity(feats.len());
    for slot in 0..=feats.len() {
        let changes = interval_changes.get_mut(slot).map(std::mem::take).unwrap_or_default();
        for (body_name, change) in changes {
            match change {
                ExternalBodyChange::Freeze { body: snap, src_idx, .. } => {
                    let new_name =
                        bodies.entry(body_name.clone()).or_insert_with(|| unique(&body_name, &mut used_bodies, origin.other_design)).clone();
                    if bodies.len() > MAX_WORK {
                        return Err(bad(CMD, "historical body set exceeds copy work limit"));
                    }
                    let into_comp = *components
                        .get(&source_body_comp(&snap))
                        .ok_or_else(|| bad(CMD, "externally modified body is outside copied component graph"))?;
                    if live_in_scratch.contains(&body_name) {
                        let rem_name = unique(&format!("{body_name} External Update"), &mut used_features, false);
                        let rem_id = scratch.doc_mut().add_feature_in(
                            FeatureKind::Remove { bodies: vec![BodyName(new_name.clone())], body_features: Vec::new() },
                            Some(&rem_name),
                            into_comp,
                        )?;
                        new_ids.push(rem_id);
                    }
                    let (import_id, face_map) = freeze_body_snapshot(
                        &mut scratch,
                        source,
                        origin,
                        &snap,
                        new_name,
                        into_comp,
                        &mut used_features,
                        &mut new_ids,
                        &mut frozen,
                        "Paste New of a mesh body modified outside the component is not supported yet",
                    )?;
                    frozen_info_by_body
                        .insert(body_name.clone(), FrozenBodyInfo { import_id, maker: snap.feature, source_cut_idx: src_idx, face_map });
                    externally_removed.remove(&body_name);
                    live_in_scratch.insert(body_name);
                }
                ExternalBodyChange::Remove(comp_id) => {
                    if live_in_scratch.remove(&body_name) {
                        externally_removed.insert(body_name.clone());
                        if let Some(new_name) = bodies.get(&body_name).cloned() {
                            let into_comp = components.get(&comp_id).copied().unwrap_or(root);
                            let rem_name = unique(&format!("{body_name} External Remove"), &mut used_features, false);
                            let rem_id = scratch.doc_mut().add_feature_in(
                                FeatureKind::Remove { bodies: vec![BodyName(new_name)], body_features: Vec::new() },
                                Some(&rem_name),
                                into_comp,
                            )?;
                            new_ids.push(rem_id);
                        }
                    }
                    frozen_info_by_body.remove(&body_name);
                }
            }
        }
        let Some(f) = feats.get(slot) else {
            continue;
        };
        // Any external-entry BodyTransfer other than the initial baseline entry freezes its entry
        // snapshot right before the transfer (covering both bodies later removed externally and
        // bodies re-entering after departing the component).
        if !f.suppressed
            && let FeatureKind::BodyTransfer { bodies: moved, from, to, .. } = &f.kind
            && !selected.contains(from)
            && selected.contains(to)
            && origin.model.result_is_active(f.id)
        {
            let cut_idx = source.feature_index(f.id).unwrap_or(source.features.len());
            for b_key in moved.iter().map(|b| b.0.as_str()).chain(taken.get(&f.id).into_iter().flatten().map(String::as_str)) {
                if initial_entry_feature.get(b_key) == Some(&f.id) {
                    continue;
                }
                if let Some(entered_body) =
                    origin.model.result_state(f.id).and_then(|st| st.body(b_key).cloned()).filter(|b| source_body_comp(b) == *to)
                {
                    let new_name = bodies.entry(b_key.to_string()).or_insert_with(|| unique(b_key, &mut used_bodies, origin.other_design)).clone();
                    if bodies.len() > MAX_WORK {
                        return Err(bad(CMD, "historical body set exceeds copy work limit"));
                    }
                    let into_comp = *components.get(to).ok_or_else(|| bad(CMD, "reassigned baseline is outside copied component graph"))?;
                    if live_in_scratch.contains(b_key) {
                        let rem_name = unique(&format!("{b_key} External Update"), &mut used_features, false);
                        let rem_id = scratch.doc_mut().add_feature_in(
                            FeatureKind::Remove { bodies: vec![BodyName(new_name.clone())], body_features: Vec::new() },
                            Some(&rem_name),
                            into_comp,
                        )?;
                        new_ids.push(rem_id);
                    }
                    let (import_id, face_map) = freeze_body_snapshot(
                        &mut scratch,
                        source,
                        origin,
                        &entered_body,
                        new_name,
                        into_comp,
                        &mut used_features,
                        &mut new_ids,
                        &mut frozen,
                        "Paste New of a mesh body modified outside the component is not supported yet",
                    )?;
                    frozen_info_by_body
                        .insert(b_key.to_string(), FrozenBodyInfo { import_id, maker: entered_body.feature, source_cut_idx: cut_idx, face_map });
                    externally_removed.remove(b_key);
                    live_in_scratch.insert(b_key.to_string());
                }
            }
        }
        frozen_info_at_feat.push(frozen_info_by_body.clone());
        frozen_faces_at_feat.push(flatten_frozen_faces(&frozen_info_by_body));
        let name = unique(&f.name, &mut used_features, origin.other_design);
        // A transfer is checked as it is added: it names the copy's components (another design
        // has none of the original ones).
        let mut kind = f.kind.clone();
        if let Some(info) = brought.get(&f.id) {
            external::prepare_brought_kind(&mut kind, info, None);
        }
        transfer_into_copy(&mut kind, &components, &occurrences, &not_copied)?;
        let src_comp = brought.get(&f.id).map_or(f.component, |b| b.target_comp);
        let into = *components.get(&src_comp).ok_or_else(|| bad(CMD, "missing component mapping"))?;
        let id = scratch.doc_mut().add_feature_in(kind, Some(&name), into)?;
        if let Some(new) = scratch.doc.feature(id) {
            for (old, pn) in f.param_names.iter().zip(&new.param_names) {
                parameters.insert(old.clone(), pn.clone());
            }
        }
        features.insert(f.id, id);
        names.insert(f.name.clone(), name);
        new_ids.push(id);
        if origin.model.result_is_active(f.id) {
            for name in origin.model.all_created_body_names(f.id).into_iter().flatten() {
                externally_removed.remove(&name);
                live_in_scratch.insert(name);
            }
            if let Some(after) = origin.model.result_state(f.id) {
                for b in &after.bodies {
                    if b.feature == f.id || (selected.contains(&source_body_comp(b)) && bodies.contains_key(&b.name)) {
                        externally_removed.remove(&b.name);
                        live_in_scratch.insert(b.name.clone());
                    }
                }
                if matches!(origin.model, SourceModel::Live(_)) {
                    live_in_scratch.retain(|n| after.body(n).is_some());
                }
            }
        }
    }
    // Constraint dimensions own independent generated parameters; public user parameters stay shared.
    let mut used_driven: BTreeSet<String> = scratch.doc.driven_params().into_iter().map(|d| d.name).collect();
    for f in &feats {
        if let FeatureKind::Sketch { sketch, .. } = &f.kind {
            for name in sketch.dimension_params() {
                if !parameters.contains_key(name)
                    && let Some(p) = source_parameters.get(name.as_str())
                    && p.model
                {
                    if scratch.doc.params.len() >= solidcraft_doc::MAX_PARAMS {
                        return Err(bad(CMD, "too many copied parameters"));
                    }
                    let new = scratch.doc_mut().new_model_param(&p.expr, &p.unit)?;
                    parameters.insert(name.clone(), new);
                }
            }
            for name in sketch.driven_dimension_params() {
                if !parameters.contains_key(name) {
                    let is_taken = |cand: &str, used: &BTreeSet<String>| {
                        scratch.doc.user_parameter_groups.groups().iter().any(|g| g.namespace && g.parent.is_none() && g.name == cand)
                            || scratch.doc.param(cand).is_some()
                            || scratch.doc.text_param(cand).is_some()
                            || scratch.doc.features.iter().any(|x| x.param_names.iter().any(|y| y == cand))
                            || used.contains(cand)
                    };
                    let new = if origin.other_design && !is_taken(name, &used_driven) {
                        name.clone()
                    } else {
                        let mut n = 2usize;
                        loop {
                            let cand = format!("{name}_{n}");
                            if !is_taken(&cand, &used_driven) {
                                break cand;
                            }
                            n += 1;
                        }
                    };
                    used_driven.insert(new.clone());
                    parameters.insert(name.clone(), new);
                }
            }
        }
    }
    // From another design, the user parameters the copy uses come along (and the ones they use),
    // renamed `w_2` where this design has a `w` already.
    let mut table_refused = None;
    if origin.other_design {
        // The plastic rules that come along with the bodies use parameters too.
        let rules: Vec<_> = bodies
            .keys()
            .filter_map(|old| source.plastic.assigned.get(old))
            .filter(|name| scratch.doc.plastic_rule(name).is_none())
            .filter_map(|name| source.plastic_rule(name))
            .collect();
        let rule_expressions = rules.iter().flat_map(|rule| rule.fields().map(|(_, e, _)| e.clone()));
        // So do the planes of the images that come along.
        let image_expressions =
            source.canvases.iter().filter(|c| components.contains_key(&c.component)).flat_map(|c| solidcraft_doc::plane_expressions(&c.plane));
        // So do the planes of the mirrored placements that come along.
        let mirror_expressions = source
            .assembly
            .mirrors
            .iter()
            .filter(|m| occurrences.contains_key(&m.occurrence) && occurrences.contains_key(&m.source) && components.contains_key(&m.frame))
            .flat_map(|m| solidcraft_doc::plane_expressions(&m.plane));
        // The parameters the copied parts' moves were typed with (their units are another design's, so
        // those with a length typed in them are not brought: see where the moves are copied).
        let same_units = source.units == scratch.doc.units;
        let user_names: BTreeSet<&str> = source.params.iter().filter(|p| !p.model).map(|p| p.name.as_str()).collect();
        // A move that names a parameter that cannot come (a generated one of a part left behind) is left out
        // below, so the user parameters it names are not brought for it either.
        let move_expressions: Vec<String> = source
            .occurrences
            .iter()
            .filter(|o| selected.contains(&o.parent))
            .flat_map(|o| &o.expressed_moves)
            .filter(|m| !m.world && (same_units || m.exprs().is_empty()))
            .filter(|m| moves_params_come(m, |name| user_names.contains(name) || parameters.contains_key(name)))
            .flat_map(|m| m.exprs().into_iter().map(|(_, e)| e.to_string()))
            .collect();
        // So do the quantities and built part numbers of the components that come along.
        // A component copied into keeps its own, so the source root's are not read (Break Link).
        let copied_records = definitions.iter().filter(|old| into.is_none() || **old != component).filter_map(|old| definition_records.get(old));
        let part_expressions = copied_records.flat_map(|c| {
            let quantity = c.metadata.bom_quantity().map(solidcraft_doc::expr::references).unwrap_or_default();
            let number =
                c.metadata.text(solidcraft_doc::metadata::PART_NUMBER_EXPRESSION).map(solidcraft_doc::text_params::references).unwrap_or_default();
            quantity.into_iter().chain(number)
        });
        // So does the configuration table, where it comes too.
        let table_parameters = if origin.with_configs { source.configs.parameter_names() } else { Vec::new() };
        // A design copied into a component (Break Link) brings its joints and motion studies, which
        // follow its parameters, not this design's parameters of the same names.
        let part_expressions = part_expressions.chain(into.map(|_| motion_expressions(source)).unwrap_or_default());
        let others: Vec<String> =
            rule_expressions.chain(image_expressions).chain(mirror_expressions).chain(part_expressions).chain(move_expressions).collect();
        table_refused = copy_parameters_with_table(&mut scratch, source, &feats, others, table_parameters, &mut parameters)?;
        for new in components.values() {
            if into == Some(*new) {
                continue;
            }
            let Some(c) = scratch.doc_mut().components.iter_mut().find(|c| c.id == *new) else { continue };
            let (quantity, number) = (
                c.metadata.bom_quantity().map(|q| solidcraft_doc::clone_expression(q, &parameters)),
                c.metadata.text(solidcraft_doc::metadata::PART_NUMBER_EXPRESSION).map(|e| renamed_words(e, &parameters)),
            );
            use solidcraft_doc::metadata::{BOM_QUANTITY, Owner, PART_NUMBER_EXPRESSION};
            for (key, text) in [(BOM_QUANTITY, quantity), (PART_NUMBER_EXPRESSION, number)] {
                if let Some(text) = text {
                    c.metadata.set(Owner::Component, key, Value::String(text)).map_err(|e| bad(CMD, e.to_string()))?;
                }
            }
        }
    }
    for (old, new) in &parameters {
        if let Some(comment) = source.param_comments.get(old) {
            scratch.doc_mut().param_comments.insert(new.clone(), comment.clone());
        }
        if let Some(p) = source_parameters.get(old.as_str())
            && p.model
        {
            let expr = solidcraft_doc::clone_expression(&p.expr, &parameters);
            if let Some(p) = scratch.doc_mut().params.iter_mut().find(|p| p.name == *new) {
                p.expr = expr;
                p.comment = source_parameters.get(old.as_str()).map(|p| p.comment.clone()).unwrap_or_default();
            }
        }
    }
    let source_roots = source.occurrences.iter().filter(|o| o.component == component).map(|o| o.id).collect();
    let left_out = scratch.doc_mut().ids_for_left_out_sources(&feats, !origin.other_design)?;
    // From a design with other units, lengths typed without a unit keep that design's unit.
    let other_units = (origin.other_design && source.units != scratch.doc.units).then(|| (source.units.clone(), source.param_values().0));
    let empty_frozen_faces = BTreeMap::new();
    let empty_frozen_info = BTreeMap::new();
    let mut pending_anchor_rebinds: Vec<(u64, usize)> = Vec::new();
    let copy_state = scratch.model.state();
    let mut splits: Vec<(u64, Vec<(String, String)>)> = Vec::new();
    let source_names = std::cell::OnceCell::new();
    // By sketch, the further placements its links read, as `bodies`.
    let mut placed_links: BTreeMap<u64, BTreeMap<String, String>> = BTreeMap::new();
    let mut scoped_feats: Vec<Feature> = Vec::with_capacity(feats.len());
    for (feat_index, old) in feats.iter().enumerate() {
        let frozen_faces = frozen_faces_at_feat.get(feat_index).unwrap_or(&empty_frozen_faces);
        let frozen_info = frozen_info_at_feat.get(feat_index).unwrap_or(&empty_frozen_info);
        let frozen_body_imports: BTreeMap<String, u64> = frozen_info.iter().map(|(body, info)| (body.clone(), info.import_id)).collect();
        let mut f = old.clone();
        if origin.other_design {
            super::clipboard_foreign::freeze_bolt(source, &mut f);
            // The cloud stays in the source design. Keep the measured rows and settings
            // without looking up its local id in the destination.
            if let Some(scan) = &mut f.scan_mesh_source {
                std::sync::Arc::make_mut(scan).cloud = solidcraft_doc::ids::ObjectId::NIL;
            }
        }
        if let Some((units, values)) = &other_units {
            super::clipboard_foreign::keep_foreign_units(&mut f.kind, units, values);
        }
        if let Some(info) = brought.get(&old.id) {
            external::prepare_brought_feature(&mut f, old, info, source, &origin.model.state_before(old.id), &features, &brought)?;
        } else {
            external::rebase_owned_profile_frame(&mut f, old, source, &origin.model.state_before(old.id), &brought);
        }
        scoped_feats.push(f.clone());
        f.id = *features.get(&old.id).ok_or_else(|| bad(CMD, "missing feature mapping"))?;
        f.name = names.get(&old.name).cloned().ok_or_else(|| bad(CMD, "missing feature name"))?;
        let src_comp = brought.get(&old.id).map_or(old.component, |b| b.target_comp);
        f.component = *components.get(&src_comp).ok_or_else(|| bad(CMD, "missing component mapping"))?;
        // A copied insert made the copy of the component its original made, or nothing copied.
        f.made_component = old.made_component.and_then(|made| components.get(&made).copied());
        // The copy of a record of which piece keeps a body's name (a cut's, #29302, a join's, #37253,
        // a split's, #39553) names the copies of its features and faces, so its pieces are named as
        // the original's, also where an edit has made another the largest since.
        f.name_kept_by = old.name_kept_by.as_ref().map(|record| {
            let split = match &old.kind {
                FeatureKind::Split { body, .. } => Some(body.as_ref()),
                _ => None,
            };
            // The maker now of the body a split cuts, which the record names too unless the body's
            // history was removed since. Of a component copied from another design only the record
            // tells it.
            let now = split.and_then(|body| origin.model.state_before(old.id).body(body).map(|b| b.feature));
            let copied = |(id, piece): &(u64, String)| {
                let bases = frozen_info.iter().filter(|(name, _)| split.is_none_or(|body| body == name.as_str())).map(|(_, info)| info);
                copied_piece(now.unwrap_or(*id), piece, bases, &features, &bodies)
            };
            record.iter().flat_map(copied).collect()
        });
        // The list names the original's faces: the copy's pieces get one of their own.
        f.pieces_by_face.clear();
        if let Some(names) = shown.get(&old.id) {
            // Stored as `X`, `X`, `X` and built as `X`, `X (2)`, `X (3)`: the copy is stored under the
            // names of the bodies, so that it builds the names the copied features after it use.
            f.body_names = names.clone();
        } else if f.body_names.is_empty() {
            f.body_names = outputs.get(&old.id).cloned().unwrap_or_default();
        }
        let placements = solidcraft_doc::ClonePlacements {
            occurrences: &occurrences,
            source_roots: &source_roots,
            root_path: &clone_path,
            doc: &scratch.doc,
            same_document: !origin.other_design,
        };
        // The copy starts where its source is: without a name, its picks would take the source's body.
        if let Some(body) = picked_face_body(&mut f.kind)
            && let Some(name) = origin.model.edited_body(old.id).filter(|name| bodies.contains_key(name))
        {
            *body = Some(BodyName(name));
        }
        let frozen_by_body: BTreeMap<&str, &solidcraft_doc::FaceMap> =
            frozen_info.iter().map(|(body, info)| (body.as_str(), &info.face_map)).collect();
        let picked = solidcraft_doc::FrozenFaces::of_bodies(frozen_faces, &frozen_by_body);
        // A split's or replacement's plane may lie on another body than the one it changes.
        let edited = external::feature_body_field(&f.kind)
            .filter(|_| !matches!(f.kind, FeatureKind::Split { .. } | FeatureKind::ReplaceFace { .. }))
            .map(ToString::to_string)
            .or_else(|| edited_blend_body(origin, old));
        let edge_bodies = if edited.is_none() && frozen_info.len() > 1 { blend_edge_bodies(origin, old) } else { Vec::new() };
        let picked = match &edited {
            Some(body) => picked.on(body),
            None => picked.edges_on(&edge_bodies),
        };
        // The scan is not copied: the copy's planes stay where theirs are now.
        origin.doc.fix_scan_points(old.component, &mut f.kind);
        let tree = CopiedTree {
            source,
            root: component,
            source_roots: &source_roots,
            source_state: &state,
            source_names: &source_names,
            pending_moves: &origin.pending_moves,
            copy: &scratch.doc,
            copy_state: &copy_state,
            clone_path: &clone_path,
            components: &components,
            occurrences: &occurrences,
            bodies: &bodies,
        };
        // One brought from outside reads nothing at a further placement.
        let linked = if brought.contains_key(&old.id) { None } else { tree.linked_bodies(old) };
        f.remap_clone_with_frozen(
            &features,
            &names,
            linked.as_ref().map_or(&bodies, |(all, _)| all),
            &parameters,
            Some(&placements),
            &frozen_body_imports,
            picked,
        )
        .map_err(|e| bad(CMD, format!("{}: {e}", old.name)))?;
        if let FeatureKind::Sketch { sketch, .. } = &mut f.kind {
            for placement in sketch.links.iter_mut().filter_map(|link| link.placement.as_mut()) {
                tree.place_link(placement);
            }
        }
        if let Some((_, placed)) = linked {
            placed_links.insert(old.id, placed);
        }
        // The copies a copied Pattern or Mirror makes are numbered as its original's are (#39109).
        f.copy_places = old.copy_places_with(&features, &left_out);
        if f.suppressed && solidcraft_doc::names_follow_copies(&f) {
            if let Some(pieces) = &mut f.inactive_pattern_pieces {
                std::sync::Arc::make_mut(pieces).remap_bodies(&bodies);
            }
        } else {
            f.inactive_pattern_pieces = None;
        }
        // The copy's kept material takes the names the copied features after it use (#29393).
        if let Some(names) = kept.get(&old.id) {
            f.kept_names = names.iter().map(|name| bodies.get(name).cloned().unwrap_or_else(|| name.clone())).collect();
        }
        // So do the pieces its join splits off.
        if let Some(pieces) = split.get(&old.id) {
            let copied = |name: &String| bodies.get(name).unwrap_or(name).clone();
            let pieces: Vec<(String, String)> = pieces.iter().map(|(piece, target)| (copied(piece), copied(target))).collect();
            f.split_names = pieces.iter().map(|(name, _)| name.clone()).collect();
            splits.push((f.id, pieces));
        }
        // The copy asks for its own bodies' names: asking for its source's, it took them from the
        // source wherever a configuration suppresses the source and not the copy.
        for name in f.requested_body_names.iter_mut().chain(&mut f.requested_kept_names) {
            if let Some(copy) = bodies.get(name.as_str()) {
                name.clone_from(copy);
            }
        }
        if f.profile_frame.is_some()
            && let Some(read) = solidcraft_doc::frame_source(source, &origin.model.state_before(old.id), old.component, &old.kind)
            && read.feature.is_some_and(|id| features.contains_key(&id))
            && components.get(&read.component).copied() == Some(f.component)
        {
            f.profile_frame = None;
        }
        if solidcraft_doc::feature_face_anchor_targets(old).into_iter().any(|(body, origin_feat)| {
            frozen_info.get(&body).is_some_and(|info| source.feature_index(origin_feat).is_none_or(|idx| idx <= info.source_cut_idx))
        }) {
            pending_anchor_rebinds.push((f.id, feat_index));
        }
        transfer_into_copy(&mut f.kind, &components, &occurrences, &not_copied)?;
        picked_placements_into_copy(&mut f.kind, &old.kind, &bodies, |path| cloned_path(source, path, component, &clone_path, &occurrences).ok());
        if let FeatureKind::Emboss { face: Some(face), .. } = &mut f.kind
            && !face.path.is_empty()
            && let FeatureKind::Emboss { face: Some(old_face), .. } = &old.kind
            && bodies.contains_key(old_face.body.as_ref())
        {
            face.path = cloned_path(source, &old_face.path, component, &clone_path, &occurrences)?;
        }
        if let FeatureKind::Emboss { face: Some(face), .. } = &mut f.kind
            && !face.author_path.is_empty()
        {
            face.author_path = cloned_path(source, &face.author_path, component, &clone_path, &occurrences)?;
        }
        let remap_anchor_author = |anchor: &mut solidcraft_doc::FaceAnchor, original: &solidcraft_doc::FaceAnchor, feature_comp: u64| -> Result<()> {
            if let Some(info) = brought.get(&old.id) {
                let cloned_author = *components.get(&info.target_comp).ok_or_else(|| bad(CMD, "missing target component"))?;
                anchor.author_path = if cloned_author == root { clone_path.clone() } else { scratch.doc.first_path(cloned_author) };
                if let Some(delta) = info.frame_delta {
                    anchor.reframe_placement(&delta, &solidcraft_doc::IDENTITY)?;
                }
                if anchor.component == feature_comp && anchor.placement.is_some_and(|m| solidcraft_doc::is_identity(&m)) {
                    anchor.placement = None;
                }
            } else {
                anchor.author_path = cloned_path(source, &original.author_path, component, &clone_path, &occurrences)?;
            }
            Ok(())
        };
        let feature_comp = f.component;
        if let (
            FeatureKind::Sketch { plane, .. }
            | FeatureKind::ConstructionPlane { plane }
            | FeatureKind::Mirror { plane, .. }
            | FeatureKind::FramePlate { plane, .. },
            FeatureKind::Sketch { plane: old_plane, .. }
            | FeatureKind::ConstructionPlane { plane: old_plane }
            | FeatureKind::Mirror { plane: old_plane, .. }
            | FeatureKind::FramePlate { plane: old_plane, .. },
        ) = (&mut f.kind, &old.kind)
            && let (Some(anchor), Some(original)) = (super::sketch::face::anchor_mut(plane), super::sketch::face::anchor(old_plane))
        {
            if bodies.contains_key(&original.target.body) {
                anchor.component =
                    *components.get(&original.component).ok_or_else(|| bad(CMD, "anchored source component is outside copied graph"))?;
                anchor.path = cloned_path(source, &original.path, component, &clone_path, &occurrences)?;
            }
            remap_anchor_author(anchor, original, feature_comp)?;
        }
        // A revolve To a planar face: the face's anchor moves to the copy with its body, as a
        // sketch's on that face does; a face the copy does not take stays where it is.
        if let (
            FeatureKind::Revolve { to_ref: Some(solidcraft_doc::ObjectRef(solidcraft_doc::construct::GeoRef::Plane { plane })), .. },
            FeatureKind::Revolve { to_ref: Some(solidcraft_doc::ObjectRef(solidcraft_doc::construct::GeoRef::Plane { plane: old_plane })), .. },
        ) = (&mut f.kind, &old.kind)
            && let (Some(anchor), Some(original)) = (super::sketch::face::anchor_mut(plane), super::sketch::face::anchor(old_plane))
        {
            if bodies.contains_key(&original.target.body) {
                anchor.component =
                    *components.get(&original.component).ok_or_else(|| bad(CMD, "revolve's target face is outside the copied graph"))?;
                anchor.path = cloned_path(source, &original.path, component, &clone_path, &occurrences)?;
            }
            remap_anchor_author(anchor, original, feature_comp)?;
        }
        {
            let end_planes: Vec<(&mut solidcraft_doc::PlaneRef, &solidcraft_doc::PlaneRef)> = match (&mut f.kind, &old.kind) {
                (FeatureKind::FrameEndCap { ends, .. }, FeatureKind::FrameEndCap { ends: originals, .. }) => {
                    ends.iter_mut().zip(originals).map(|(e, o)| (&mut e.plane, &o.plane)).collect()
                }
                (FeatureKind::FrameEndPlate { ends, .. }, FeatureKind::FrameEndPlate { ends: originals, .. }) => {
                    ends.iter_mut().zip(originals).map(|(e, o)| (&mut e.plane, &o.plane)).collect()
                }
                _ => Vec::new(),
            };
            for (plane, original) in end_planes {
                if let (Some(anchor), Some(original)) = (super::sketch::face::anchor_mut(plane), super::sketch::face::anchor(original)) {
                    if bodies.contains_key(&original.target.body) {
                        anchor.component =
                            *components.get(&original.component).ok_or_else(|| bad(CMD, "an end's member is outside the copied graph"))?;
                        anchor.path = cloned_path(source, &original.path, component, &clone_path, &occurrences)?;
                    }
                    remap_anchor_author(anchor, original, feature_comp)?;
                }
            }
        }
        if let (FeatureKind::FrameTrim { to, .. }, FeatureKind::FrameTrim { to: originals, .. }) = (&mut f.kind, &old.kind) {
            for (target, original) in to.iter_mut().zip(originals) {
                if let (solidcraft_doc::frame::TrimTarget::Plane { plane }, solidcraft_doc::frame::TrimTarget::Plane { plane: original }) =
                    (target, original)
                    && let (Some(anchor), Some(original)) = (super::sketch::face::anchor_mut(plane), super::sketch::face::anchor(original))
                {
                    if bodies.contains_key(&original.target.body) {
                        anchor.component =
                            *components.get(&original.component).ok_or_else(|| bad(CMD, "trim's target face is outside the copied graph"))?;
                        anchor.path = cloned_path(source, &original.path, component, &clone_path, &occurrences)?;
                    }
                    remap_anchor_author(anchor, original, feature_comp)?;
                }
            }
        }
        if let (FeatureKind::FrameGusset { supports, .. }, FeatureKind::FrameGusset { supports: originals, .. }) = (&mut f.kind, &old.kind) {
            for (support, original) in supports.iter_mut().zip(originals) {
                if let (Some(anchor), Some(original)) =
                    (super::sketch::face::anchor_mut(&mut support.plane), super::sketch::face::anchor(&original.plane))
                {
                    if bodies.contains_key(&original.target.body) {
                        anchor.component = *components.get(&original.component).ok_or_else(|| bad(CMD, "gusset source outside copied graph"))?;
                        anchor.path = cloned_path(source, &original.path, component, &clone_path, &occurrences)?;
                    }
                    remap_anchor_author(anchor, original, feature_comp)?;
                }
            }
        }
        if let (FeatureKind::CapturePosition { moves, .. }, FeatureKind::CapturePosition { moves: old_moves, .. }) = (&mut f.kind, &old.kind) {
            for (m, old_m) in moves.iter_mut().zip(old_moves.iter().filter(|om| occurrences.contains_key(&om.occurrence))) {
                if let Some(old_path) = &old_m.path {
                    m.path = Some(
                        cloned_path(source, old_path, component, &clone_path, &occurrences)
                            .map_err(|_| bad(CMD, "copied Capture Position placement is outside the copied component tree"))?,
                    );
                }
            }
        }
        if let (FeatureKind::FrameJointPlate { joints, .. }, FeatureKind::FrameJointPlate { joints: originals, .. }) = (&mut f.kind, &old.kind) {
            for (joint, original) in joints.iter_mut().zip(originals) {
                if let (Some(anchor), Some(original)) =
                    (super::sketch::face::anchor_mut(&mut joint.plane), super::sketch::face::anchor(&original.plane))
                {
                    if bodies.contains_key(&original.target.body) {
                        anchor.component = *components.get(&original.component).ok_or_else(|| bad(CMD, "joint plate face outside copied graph"))?;
                        anchor.path = cloned_path(source, &original.path, component, &clone_path, &occurrences)?;
                    }
                    anchor.author_path = cloned_path(source, &original.author_path, component, &clone_path, &occurrences)?;
                }
            }
        }
        if let Some(slot) = scratch.doc_mut().feature_mut(f.id) {
            *slot = f;
        }
    }
    // A cloned Endplate Connector is a type of its own: a mark another has goes to the next free one.
    solidcraft_doc::end_plate::fresh_marks(scratch.doc_mut(), &features.values().copied().collect::<Vec<_>>());
    for (old, new) in &features {
        if let Some(&color) = source.identification.features.get(old) {
            scratch.doc_mut().identification.features.insert(*new, color);
        }
    }
    // A body frozen without its history has the material that history gave it as its own.
    let made_of = |old: &String| {
        let from_history = || source.resolved_body_material(old).filter(|m| frozen.contains(old) && *m != solidcraft_doc::DEFAULT_MATERIAL);
        source.materials.get(old).map(String::as_str).or_else(from_history).map(str::to_string)
    };
    for (old, new) in &bodies {
        if let Some(tint) = source.identification_body(old) {
            scratch.doc_mut().identification.bodies.insert(new.clone(), tint);
        }
        if let Some(mat) = made_of(old) {
            scratch.doc_mut().materials.insert(new.clone(), mat);
        }
        // A material a file gave the body is the file's on its clone too (#25169).
        if let Some(mat) = source.file_materials.get(old) {
            scratch.doc_mut().file_materials.insert(new.clone(), mat.clone());
        }
        if let Some(shape) = source.collision_shapes.get(old) {
            scratch.doc_mut().collision_shapes.insert(new.clone(), *shape);
        }
        if !source.adds_mass(old) {
            scratch.doc_mut().massless_bodies.insert(new.clone());
        }
        if let Some(mass) = source.body_masses.get(old) {
            scratch.doc_mut().body_masses.insert(new.clone(), *mass);
        }
        if let Some(look) = source.appearances.bodies.get(old) {
            scratch.doc_mut().appearances.bodies.insert(new.clone(), look.clone());
        }
        copy_body_settings(&mut scratch, source, old, new, &parameters);
        if !frozen.contains(old) {
            copy_print_face(&mut scratch, source, old, new, &features, &bodies);
            if let Some(comp) = source.body_components.get(old).and_then(|c| components.get(c)) {
                scratch.doc_mut().body_components.insert(new.clone(), *comp);
            }
            if let Some(offset) = source.body_offsets.get(old) {
                scratch.doc_mut().body_offsets.insert(new.clone(), *offset);
            }
        }
    }
    if origin.other_design {
        bring_sheet_rules(&mut scratch, source, &feats, &features, &parameters, &generated_parameters)?;
        let assigned: Vec<(String, String)> = bodies.iter().filter_map(|(old, new)| made_of(old).map(|used| (new.clone(), used))).collect();
        bring_materials(&mut scratch, source, &assigned, &features.values().copied().collect::<Vec<_>>())?;
        bring_built_in_contacts(&mut scratch, source, bodies.keys());
    }
    for (old, new) in &components {
        // A component copied into keeps its own part record and look.
        if into == Some(*new) {
            continue;
        }
        if let Some(part) = source.parts.get(old) {
            scratch.doc_mut().parts.insert(*new, part.clone());
        }
        // Without its weld: that comes along afterwards where what the part stands on is copied too.
        if let Some(part) = source.weld_parts.get(old) {
            scratch.doc_mut().weld_parts.insert(*new, solidcraft_doc::weld_on::WeldPart { weld: None, ..part.clone() });
        }
        if let Some(gear) = source.gears.get(old) {
            scratch.doc_mut().gears.insert(*new, gear.clone());
        }
        if let Some(look) = source.appearances.components.get(old) {
            scratch.doc_mut().appearances.components.insert(*new, look.clone());
        }
    }
    // A creator's history can belong here while its final body was reassigned outside.
    // Retain the independent history, but reproduce the current ownership at its end.
    let moved_out: Vec<_> = state
        .bodies
        .iter()
        .filter(|b| {
            owned_features.contains(&b.feature) && !selected.contains(&source.model_body_component(b)) && !externally_removed.contains(&b.name)
        })
        .filter_map(|b| bodies.get(&b.name).cloned())
        .collect();
    if !moved_out.is_empty() {
        let name = unique("Assigned-out bodies", &mut used_features, origin.other_design);
        let id = scratch.doc_mut().add_feature_in(
            FeatureKind::Remove { bodies: moved_out.into_iter().map(BodyName).collect(), body_features: Vec::new() },
            Some(&name),
            root,
        )?;
        new_ids.push(id);
    }
    let mut left_out_face_appearances = BTreeSet::new();
    for face in &source.appearances.faces {
        if let Some(new) = bodies.get(&face.body) {
            if frozen.contains(&face.body) && state.body(&face.body).is_none() {
                continue;
            }
            let mut face = face.clone();
            if frozen.contains(&face.body) {
                if face.strict_name {
                    return Err(bad(CMD, "cannot copy strict face paint through uncertified foreign re-export"));
                }
                let Some(source_body) = state.body(&face.body) else {
                    continue;
                };
                if let Some(name) = &face.name {
                    let Some(hit) = solidcraft_doc::naming::locate_face_on_body(&state, Some(&face.body), name, face.point)
                        .filter(|hit| state.bodies.get(hit.body).is_some_and(|body| body.name == face.body))
                    else {
                        left_out_face_appearances.insert(face.body.clone());
                        continue;
                    };
                    face.point = hit.point;
                } else if solidcraft_doc::appearance::face_index_at(source_body, face.point).is_none() {
                    left_out_face_appearances.insert(face.body.clone());
                    continue;
                }
                face.point = solidcraft_doc::apply_point(source.model_body_offset(source_body).unwrap_or(&solidcraft_doc::IDENTITY), face.point);
                face.name = None;
            } else if let Some(name) = &mut face.name {
                *name = solidcraft_doc::remap_topology(name, &features, &bodies);
            }
            face.body = new.clone();
            if let Some(certificate) = &mut face.certificate {
                certificate.remap_features(&features);
            }
            scratch.doc_mut().appearances.faces.push(face);
        }
    }
    // A copied component's canvases and decals come with it, on the copied faces and sketches, as its
    // looks do: a part's decal is part of how it looks. One that cannot follow its plane into the
    // copy is left out, and said so.
    let maps = annotations::CopyMaps {
        source,
        component,
        clone_path: &clone_path,
        into,
        other_design: origin.other_design,
        other_units: other_units.as_ref(),
        source_roots: &source_roots,
        components: &components,
        occurrences: &occurrences,
        features: &features,
        bodies: &bodies,
        parameters: &parameters,
        frozen: &frozen_info_by_body,
        state: &state,
    };
    let mut left_out_images = Vec::new();
    let mut used_images: BTreeSet<String> = scratch.doc.canvases.iter().map(|c| c.name.clone()).collect();
    for image in &source.canvases {
        let Some(new_component) = maps.new_component(image.component) else { continue };
        let copy = (|| -> Result<_> {
            let mut copy = image.clone();
            copy.component = new_component;
            copy.plane = maps.plane(&scratch.doc, &image.plane)?;
            if let Some(follows) = &mut copy.anchor {
                follows.sketch = *features.get(&follows.sketch).ok_or_else(|| bad(CMD, "followed sketch is outside the copy"))?;
            }
            Ok(copy)
        })();
        match copy {
            Ok(mut copy) => {
                copy.id = scratch.doc_mut().new_object_id()?;
                copy.name = unique(&image.name, &mut used_images, origin.other_design);
                scratch.doc_mut().canvases.push(copy);
            }
            Err(_) => left_out_images.push(image.name.clone()),
        }
    }
    let annotation_planes_before = scratch.doc.annotations.planes.len();
    let left_out_annotations = annotations::copy(&mut scratch, &maps)?;
    // Typed configuration and assembly helpers preserve original targets (another design's
    // configurations stay with it: this design's table has its own targets; Break Link gives a
    // design without a table the linked one's afterwards, `with_configs`).
    let config_columns_before = scratch.doc.configs.columns.len();
    let cloned_config_sources: Vec<(usize, solidcraft_doc::config::ConfigFaceTarget)> = if !origin.other_design {
        let mut expected_targets: BTreeMap<(String, u64, String), solidcraft_doc::config::ConfigFaceTarget> = BTreeMap::new();
        for col in &source.configs.columns {
            if let solidcraft_doc::config::Column::FaceAppearance(target) = col
                && frozen_info_by_body.contains_key(&target.body)
                && let Some(cloned_body) = bodies.get(&target.body)
                && let Some(&cloned_origin) = features.get(&target.origin_feature)
            {
                let cloned_name = solidcraft_doc::persistent_name::map_features(&target.name, &features).unwrap_or_else(|| target.name.clone());
                expected_targets.insert((cloned_body.clone(), cloned_origin, cloned_name), target.clone());
            }
        }
        scratch.doc_mut().configs.clone_targets(&solidcraft_doc::config::ConfigCloneMaps {
            features: features.clone(),
            components: components.clone(),
            bodies: bodies.clone(),
            parameters: parameters.clone(),
        })?;
        let mut sources = Vec::new();
        if !expected_targets.is_empty() {
            for (column_index, col) in scratch.doc.configs.columns.iter().enumerate().skip(config_columns_before) {
                if let solidcraft_doc::config::Column::FaceAppearance(cloned_target) = col
                    && let Some(old_target) =
                        expected_targets.get(&(cloned_target.body.clone(), cloned_target.origin_feature, cloned_target.name.clone()))
                {
                    sources.push((column_index, old_target.clone()));
                }
            }
        }
        sources
    } else {
        Vec::new()
    };
    let a = &scratch.doc.assembly;
    let (joints_before, links_before, studies_before) = (a.joints.len(), a.links.len(), a.studies.len());
    let (mut notices, joint_map) =
        super::component_clone_assembly::clone_assembly_with_joint_ids(scratch.doc_mut(), source, &occurrences, &features, &bodies)?;
    if into.is_some() {
        rename_motion_parameters(scratch.doc_mut(), (joints_before, links_before, studies_before), &parameters);
    }
    if !origin.other_design {
        // The top placement is a new one, which no row has suppressed; what is inside it is copied.
        let mut inside = occurrences.clone();
        if let Some(o) = &source_occurrence {
            inside.remove(&o.id);
        }
        inside.remove(&0);
        scratch.doc_mut().clone_suppression_configs(&features, &inside, &joint_map)?;
    } else {
        // A motion link's offset expression names the other design's parameters, so the copy
        // keeps the offset as a number, as a linked design's carried links do (#34095).
        for link in scratch.doc_mut().assembly.links.iter_mut().skip(links_before) {
            link.offset_expr = None;
        }
        // A component copied into (Break Link) is left as it is.
        if into.is_none() {
            bring_motion_parameters(
                &mut scratch,
                source,
                (links_before, studies_before),
                &mut parameters,
                other_units.as_ref().map(|(_, values)| values),
            )?;
        }
    }
    notices.extend(source.occurrences.iter().filter(|o| staying.placements.contains(&o.id)).map(|o| {
        format!("placement {} was left out: the linked design's configuration suppresses it, and its configurations don't come in", o.name)
    }));
    notices.extend(source.features.iter().filter(|f| staying.patterns.contains(&f.id)).map(|f| {
        format!(
            "pattern {} was left out: it can't place its copies without a placement that was left out, so those shown are placed on their own",
            f.name
        )
    }));
    // A mirrored placement inside the copy goes on following: its source, its plane and the frame
    // the plane is in are the copy's. The copy's own placement is a free one.
    for mirror in source.assembly.mirrors.iter().take(solidcraft_doc::occurrence_mirror::MAX_MIRRORS) {
        let Some(&occurrence) = occurrences.get(&mirror.occurrence).filter(|new| **new != root_occurrence) else { continue };
        let copy = (|| -> Result<_> {
            let placements = solidcraft_doc::ClonePlacements {
                occurrences: &occurrences,
                source_roots: &source_roots,
                root_path: &clone_path,
                doc: &scratch.doc,
                same_document: !origin.other_design,
            };
            let outside = || bad(CMD, "the mirror is outside the copy");
            let mut copy = mirror.clone();
            copy.occurrence = occurrence;
            copy.source = *occurrences.get(&mirror.source).ok_or_else(outside)?;
            copy.frame = *components.get(&mirror.frame).ok_or_else(outside)?;
            // A plane may name a placement, or a generated parameter, that the copy does not have:
            // either would leave the copy's mirror following the original.
            if super::component::reparent::reads_placements(&mirror.plane, |path| {
                !path.is_empty() && !path.iter().any(|id| source_roots.contains(id) || occurrences.contains_key(id))
            }) || solidcraft_doc::plane_expressions(&mirror.plane)
                .iter()
                .flat_map(|e| solidcraft_doc::expr::references(e))
                .any(|name| generated_parameters.contains(name.as_str()) && !parameters.contains_key(&name))
            {
                return Err(outside());
            }
            // Offsets typed in another design's units keep them.
            if let Some((units, values)) = &other_units {
                let mut kind = FeatureKind::Sketch { plane: copy.plane, sketch: Default::default() };
                super::clipboard_foreign::keep_length_units(&mut kind, units, values);
                let FeatureKind::Sketch { plane, .. } = kind else { return Err(bad(CMD, "mirror plane")) };
                copy.plane = plane;
            }
            solidcraft_doc::remap_plane_clone(&mut copy.plane, &features, &bodies, &parameters, Some(&placements))
                .map_err(|e| bad(CMD, e.to_string()))?;
            if let (Some(anchor), Some(original)) = (super::sketch::face::anchor_mut(&mut copy.plane), super::sketch::face::anchor(&mirror.plane)) {
                anchor.component = *components.get(&original.component).ok_or_else(outside)?;
                anchor.path = cloned_path(source, &original.path, component, &clone_path, &occurrences)?;
                anchor.author_path = cloned_path(source, &original.author_path, component, &clone_path, &occurrences)?;
            }
            Ok(copy)
        })();
        match copy {
            Ok(copy) => {
                if scratch.doc.assembly.mirrors.len() >= solidcraft_doc::occurrence_mirror::MAX_MIRRORS {
                    return Err(bad(CMD, "the design has too many mirrored occurrences"));
                }
                scratch.doc_mut().assembly.mirrors.push(copy);
            }
            Err(_) => {
                let name = scratch.doc.occurrences.iter().find(|o| o.id == occurrence).map_or("", |o| o.name.as_str());
                notices.push(format!("{name} no longer follows its mirror: the mirror plane or the mirrored part is outside the copy"));
            }
        }
    }
    notices.extend(left_out_annotations);
    // (Break Link brings the welds along itself: `weld_along::bring`)
    if into.is_none() {
        notices.extend(welds_left(source, &state, &components, origin.other_design));
    }
    notices.extend(left_out_images.into_iter().map(|name| format!("image {name} stays with the original: what it is placed on could not be copied")));
    notices.extend(
        left_out_face_appearances
            .into_iter()
            .map(|body| format!("a face appearance on {body} was left out because its face is no longer on the body")),
    );
    // A pasted joint follows a parameter of another design only when that parameter came along,
    // under the name it has here; a name alone would read this design's parameter of that name. A
    // length typed in other units keeps its number too. (Break Link copies into a component.)
    let foreign = (origin.other_design && into.is_none()).then(|| source.evaluation_values());
    // What the source shows where an expression stands.
    let shown = |captured: &solidcraft_doc::CapturedJoint| {
        foreign.as_ref().and_then(|values| solidcraft_doc::eval_captured_joint(source, values, captured).ok()).map(|c| c.values)
    };
    // Whether a copied expression may stay, judged on the source's text (its names): every
    // parameter it reads came along.
    let follows = |e: Option<&str>| {
        other_units.is_none() && e.is_some_and(|e| solidcraft_doc::expr::references(e).iter().all(|name| parameters.contains_key(name)))
    };
    // Rename `e`, copied as the source's `from`, or drop it for the number the source shows.
    let settle = |e: &mut Option<String>, from: Option<&str>, number: Option<&mut f64>, shown: Option<&f64>| {
        if follows(from) {
            *e = from.map(|from| solidcraft_doc::clone_expression(from, &parameters));
        } else if e.take().is_some()
            && let (Some(number), Some(shown)) = (number, shown)
        {
            *number = *shown;
        }
    };
    if foreign.is_some() {
        for (old, new) in &joint_map {
            let Some(original) = source.assembly.joints.iter().find(|j| j.id == *old) else { continue };
            let base = original
                .base_values
                .clone()
                .and_then(|values| shown(&solidcraft_doc::CapturedJoint { joint: *old, values, exprs: original.base_exprs.clone() }));
            let Some(joint) = scratch.doc_mut().assembly.joints.iter_mut().find(|j| j.id == *new) else { continue };
            let x = &mut joint.exprs;
            let own = [&mut x.offset_x, &mut x.offset_y, &mut x.offset, &mut x.angle];
            for e in own.into_iter().chain(x.values.iter_mut()).chain(x.limits.iter_mut().flatten()) {
                let from = e.clone();
                // Their numbers are already the ones the source shows.
                settle(e, from.as_deref(), None, None);
            }
            for (i, e) in joint.base_exprs.iter_mut().enumerate() {
                let from = e.clone();
                let number = joint.base_values.as_mut().and_then(|v| v.get_mut(i));
                settle(e, from.as_deref(), number, base.as_ref().and_then(|v| v.get(i)));
            }
        }
    }
    let made_from: BTreeMap<u64, u64> = features.iter().map(|(old, new)| (*new, *old)).collect();
    let cloned_feature_ids: BTreeSet<u64> = features.values().copied().collect();
    for feature in &mut scratch.doc_mut().features {
        if cloned_feature_ids.contains(&feature.id)
            && let FeatureKind::CapturePosition { joints, .. } = &mut feature.kind
        {
            let originals = made_from.get(&feature.id).and_then(|old| source.feature(*old)).map(|f| &f.kind);
            joints.retain_mut(|cj| {
                let Some(&mapped) = joint_map.get(&cj.joint) else { return false };
                if foreign.is_some()
                    && let Some(FeatureKind::CapturePosition { joints, .. }) = originals
                    && let Some(original) = joints.iter().find(|o| o.joint == cj.joint)
                {
                    let values = shown(original);
                    for (i, e) in cj.exprs.iter_mut().enumerate() {
                        let from = original.exprs.get(i).and_then(Option::as_deref);
                        settle(e, from, cj.values.get_mut(i), values.as_ref().and_then(|v| v.get(i)));
                    }
                }
                cj.joint = mapped;
                true
            });
        }
    }
    // Joints and motion to the outside are left behind (those notices); what follows is what
    // the copied features point at outside it.
    let assembly_notices = notices.len();
    let mut reference_work = 0usize;
    for feature in &scoped_feats {
        if let FeatureKind::Emboss { face: Some(face), .. } = &feature.kind
            && !face.path.is_empty()
            && !bodies.contains_key(face.body.as_ref())
        {
            notices.push(format!("{} retains external selected occurrence path {:?}", feature.name, face.path));
        }
        if let FeatureKind::Sketch { sketch, .. } = &feature.kind {
            use solidcraft_sketch::LinkSource as L;
            let with_placed = placed_links.get(&feature.id).map(|placed| joined(&bodies, placed));
            let bodies = with_placed.as_ref().unwrap_or(&bodies);
            let mut pending: Vec<_> = sketch.links.iter().map(|l| &l.source).collect();
            let mut work = 0;
            while let Some(link) = pending.pop() {
                work += 1;
                reference_work += 1;
                if work > MAX_WORK || reference_work > 100_000 {
                    return Err(bad(CMD, "linked references exceed copy work limit"));
                }
                match link {
                    L::Edge { body, .. }
                    | L::Face { body, .. }
                    | L::Body { body }
                    | L::Vertex { body, .. }
                    | L::Iso { body, .. }
                    | L::Helix { body, .. }
                    | L::Spun { body, .. } => {
                        if !bodies.contains_key(body) {
                            notices.push(format!("{} retains external linked body {body}", feature.name));
                        }
                    }
                    L::SketchCurve { sketch, .. } | L::SketchPoint { sketch, .. } => {
                        if !features.contains_key(sketch) {
                            notices.push(format!("{} retains external linked sketch {sketch}", feature.name));
                        }
                    }
                    L::OnSurface { sketch, body, .. } => {
                        if !features.contains_key(sketch) || !bodies.contains_key(body) {
                            notices.push(format!("{} retains external surface link", feature.name));
                        }
                    }
                    L::Intersection { a, b } => {
                        pending.push(a);
                        pending.push(b);
                    }
                    L::FaceOffset { body, from, .. } => {
                        if !bodies.contains_key(body) {
                            notices.push(format!("{} retains external linked body {body}", feature.name));
                        }
                        pending.push(from);
                    }
                    L::ConstructionPlane { feature: plane } if source.feature(*plane).is_some() && !features.contains_key(plane) => {
                        notices.push(format!("{} retains external linked plane {}", feature.name, source.feature_label(*plane)));
                    }
                    // An axis or point the copy does not take keeps its id, which the destination
                    // may give to another feature (#28953).
                    L::ConstructionAxis { feature: axis } if !features.contains_key(axis) => {
                        notices.push(format!("{} retains external linked axis {}", feature.name, source.feature_label(*axis)));
                    }
                    L::ConstructionPoint { feature: point } if !features.contains_key(point) => {
                        notices.push(format!("{} retains external linked point {}", feature.name, source.feature_label(*point)));
                    }
                    _ => {}
                }
            }
        }
        let (sketch_plane, attached): (_, Vec<&solidcraft_doc::PlaneRef>) = match &feature.kind {
            FeatureKind::Sketch { plane, .. }
            | FeatureKind::ConstructionPlane { plane }
            | FeatureKind::Mirror { plane, .. }
            | FeatureKind::FramePlate { plane, .. } => (Some(plane), Vec::new()),
            FeatureKind::Revolve { to_ref: Some(solidcraft_doc::ObjectRef(solidcraft_doc::construct::GeoRef::Plane { plane })), .. } => {
                (Some(plane), Vec::new())
            }
            FeatureKind::FrameGusset { supports, .. } => (None, supports.iter().map(|support| &support.plane).collect()),
            FeatureKind::FrameJointPlate { joints, .. } => (None, joints.iter().map(|joint| &joint.plane).collect()),
            _ => (None, Vec::new()),
        };
        for plane in sketch_plane.into_iter().chain(attached) {
            if let Some(anchor) = super::sketch::face::anchor(plane)
                && !bodies.contains_key(&anchor.target.body)
            {
                notices.push(format!(
                    "{} retains external exact face attachment to {} (producer {})",
                    feature.name, anchor.target.body, anchor.target.origin_feature
                ));
            }
        }
        // A cap closes the end of a member it does not copy: that member, and the face it was
        // picked on, stay outside.
        {
            let ends: Vec<(&solidcraft_doc::end_cap::Member, &solidcraft_doc::PlaneRef)> = match &feature.kind {
                FeatureKind::FrameEndCap { ends, .. } => ends.iter().map(|e| (&e.member, &e.plane)).collect(),
                FeatureKind::FrameEndPlate { ends, .. } => ends.iter().map(|e| (&e.member, &e.plane)).collect(),
                _ => Vec::new(),
            };
            for (member, plane) in ends {
                if !features.contains_key(&member.feature.0) {
                    notices.push(format!("{} retains external feature reference {}", feature.name, member.feature));
                }
                if let Some(anchor) = super::sketch::face::anchor(plane)
                    && !bodies.contains_key(&anchor.target.body)
                {
                    notices.push(format!(
                        "{} retains external exact face attachment to {} (producer {})",
                        feature.name, anchor.target.body, anchor.target.origin_feature
                    ));
                }
            }
        }
        // A turn rotates a member it does not copy.
        if let FeatureKind::FrameMemberTurn { member, .. } = &feature.kind
            && !features.contains_key(&member.feature.0)
        {
            notices.push(format!("{} retains external feature reference {}", feature.name, member.feature));
        }
        // A trim of members it does not copy, or to a face it does not copy, keeps them outside.
        if let FeatureKind::FrameTrim { members, to, .. } = &feature.kind {
            let targets = to.iter().filter_map(|t| match t {
                solidcraft_doc::frame::TrimTarget::Member { member, .. } => Some(member),
                solidcraft_doc::frame::TrimTarget::Plane { .. }
                | solidcraft_doc::frame::TrimTarget::Point { .. }
                | solidcraft_doc::frame::TrimTarget::Line { .. }
                | solidcraft_doc::frame::TrimTarget::Surface { .. }
                | solidcraft_doc::frame::TrimTarget::Body { .. } => None,
            });
            for member in members.iter().chain(targets) {
                if source.feature(member.feature.0).is_some() && !features.contains_key(&member.feature.0) {
                    notices.push(format!("{} retains external feature reference {}", feature.name, member.feature));
                }
            }
            for target in to {
                if let solidcraft_doc::frame::TrimTarget::Plane { plane } = target
                    && let Some(anchor) = super::sketch::face::anchor(plane)
                    && !bodies.contains_key(&anchor.target.body)
                {
                    notices.push(format!(
                        "{} retains external exact face attachment to {} (producer {})",
                        feature.name, anchor.target.body, anchor.target.origin_feature
                    ));
                }
            }
        }
        for id in feature.kind.input_sketches() {
            if !features.contains_key(&id) {
                notices.push(format!("{} retains an external sketch reference to {id}", feature.name));
            }
        }
        if let FeatureKind::Pattern { features: references, .. } | FeatureKind::Mirror { features: references, .. } = &feature.kind {
            for id in references {
                if !features.contains_key(&id.0) {
                    notices.push(format!("{} retains external feature reference {id}", feature.name));
                }
            }
        }
        for id in feature.feature_body_ids() {
            if !features.contains_key(&id.0) {
                notices.push(format!("{} retains external feature reference {id}", feature.name));
            }
        }
        for expression in feature.kind.expressions() {
            for name in solidcraft_doc::expr::references(expression) {
                reference_work += 1;
                if reference_work > 100_000 {
                    return Err(bad(CMD, "expression references exceed copy work limit"));
                }
                if !parameters.contains_key(&name) && generated_parameters.contains(name.as_str()) {
                    notices.push(format!("{} retains external model parameter {name}", feature.name));
                }
            }
        }
    }
    if origin.other_design {
        // What the copy points at outside itself isn't in this design.
        let mut outside = outside_references(notices.get(assembly_notices..).unwrap_or_default(), &scoped_feats, &bodies);
        if !outside.is_empty() {
            outside.sort();
            outside.dedup();
            let name = definition_records.get(&component).map_or_else(|| source.name.clone(), |c| c.name.clone());
            return Err(bad(CMD, format!("{name} uses what isn't in it, so it can't be pasted into another design: {}", outside.join("; "))));
        }
    }
    notices.extend(fold_notices);
    notices.sort();
    notices.dedup();
    seed_cloned_capture_bases(&mut scratch, source, &occurrences, &cloned_feature_ids, into.map(|_| root_occurrence))?;
    scratch.refresh();
    super::clipboard::name_pieces_by_target(&mut scratch, &splits);
    if !pending_anchor_rebinds.is_empty() || !cloned_config_sources.is_empty() {
        let mut dirty_since_refresh = false;
        for (cloned_feat_id, feat_index) in &pending_anchor_rebinds {
            let Some(old) = feats.get(*feat_index) else {
                continue;
            };
            let Some(frozen_info) = frozen_info_at_feat.get(*feat_index) else {
                continue;
            };
            if dirty_since_refresh {
                scratch.refresh();
                dirty_since_refresh = false;
            }
            let anchored = solidcraft_doc::feature_face_anchor_bodies(old);
            let before_source = origin.model.state_before(old.id);
            let before_cloned = scratch.model.state_before(*cloned_feat_id);
            for (old_body, info) in frozen_info {
                if !anchored.iter().any(|b| b == old_body) {
                    continue;
                }
                let Some(new_body) = bodies.get(old_body) else {
                    continue;
                };
                let after_import =
                    scratch.model.result(info.import_id).map(|r| r.state.clone()).ok_or_else(|| bad(CMD, "missing frozen import evaluation"))?;
                if scratch.doc_mut().rebind_cloned_face_anchors(
                    *cloned_feat_id,
                    source,
                    old,
                    old_body,
                    new_body,
                    info.import_id,
                    info.source_cut_idx,
                    &info.face_map,
                    &before_source,
                    &after_import,
                    &before_cloned,
                )? {
                    dirty_since_refresh = true;
                }
            }
        }
        let mut updated_config = false;
        if !cloned_config_sources.is_empty() {
            let mut updates: Vec<(usize, solidcraft_doc::config::ConfigFaceTarget)> = Vec::new();
            for (column_index, old_target) in &cloned_config_sources {
                let Some(info) = frozen_info_by_body.get(&old_target.body) else {
                    continue;
                };
                let Some(after_import) = scratch.model.result(info.import_id).map(|r| r.state.clone()) else {
                    continue;
                };
                if let Some(updated) = scratch.doc.rebind_cloned_config_face_column(
                    *column_index,
                    source,
                    old_target,
                    info.import_id,
                    info.source_cut_idx,
                    &info.face_map,
                    &after_import,
                )? {
                    updates.push((*column_index, updated));
                }
            }
            updated_config = !updates.is_empty();
            for (column_index, updated) in updates {
                if let Some(solidcraft_doc::config::Column::FaceAppearance(slot)) = scratch.doc_mut().configs.columns.get_mut(column_index) {
                    *slot = updated;
                }
            }
        }
        if dirty_since_refresh || updated_config {
            scratch.refresh();
        }
    }
    let original_errors: BTreeMap<_, _> = s.model.results.iter().map(|result| (result.id, result.error.as_ref())).collect();
    let refreshed_errors: BTreeMap<_, _> = scratch.model.results.iter().map(|result| (result.id, result.error.as_ref())).collect();
    if s.doc.features.iter().any(|feature| original_errors.get(&feature.id) != refreshed_errors.get(&feature.id)) {
        return Err(bad(CMD, "copy would change an original feature's error state"));
    }
    // Base imports acquire new face identities. Resolve copied face overrides against the
    // verified new geometry once, rather than weakening strict persistent-name semantics.
    let resolved = scratch.model.state();
    let mut face_updates = Vec::new();
    let mut dropped_faces = Vec::new();
    for (index, face) in scratch.doc.appearances.faces.iter().enumerate() {
        if let Some((old, _)) = bodies.iter().find(|&(old, new)| frozen.contains(old) && *new == face.body) {
            let body = resolved.body(&face.body).ok_or_else(|| bad(CMD, "missing frozen face body"))?;
            let Some(face_index) = solidcraft_doc::appearance::face_index_at(body, face.point) else {
                dropped_faces.push((index, old.clone()));
                continue;
            };
            let Some(name) = solidcraft_doc::naming::face_names(body).get(face_index).cloned() else {
                dropped_faces.push((index, old.clone()));
                continue;
            };
            face_updates.push((index, name));
        }
    }
    for (index, name) in face_updates {
        if let Some(face) = scratch.doc_mut().appearances.faces.get_mut(index) {
            face.name = Some(name);
        }
    }
    if !dropped_faces.is_empty() {
        for (index, old) in dropped_faces.into_iter().rev() {
            if index < scratch.doc.appearances.faces.len() {
                scratch.doc_mut().appearances.faces.remove(index);
            }
            notices.push(format!("a face appearance on {old} was left out because its face is no longer on the body"));
        }
        notices.sort();
        notices.dedup();
    }
    for id in &new_ids {
        if let Some(error) = scratch.model.result(*id).and_then(|r| r.error.as_ref()) {
            return Err(bad(CMD, format!("copied feature failed: {error}")));
        }
    }
    notices.extend(annotations::drop_lost(&mut scratch, annotation_planes_before, source, &components));
    let copied = scratch.model.state();
    let copied_bodies: BTreeMap<_, _> = copied.bodies.iter().map(|body| (body.name.as_str(), body)).collect();
    // Adding placements can invalidate cached source evaluation. Compare clone effects
    // against that same evaluation's source prefix, not older shared B-rep pointers.
    // A copy normally goes at the end. When inserted at a Combine, check the original
    // history on both sides of the inserted features.
    let at = s.doc.marker.unwrap_or(s.doc.features.len()).min(s.doc.features.len());
    let original = scratch.doc.features.iter().take(at).chain(scratch.doc.features.iter().skip(at + new_ids.len()));
    if original.ne(&s.doc.features) || scratch.doc.params.get(..s.doc.params.len()) != Some(s.doc.params.as_slice()) {
        return Err(bad(CMD, "copy would change original feature history or parameters"));
    }
    let original_state = new_ids.first().map(|id| scratch.model.state_before(*id)).unwrap_or_else(|| copied.clone());
    let all_columns = std::mem::take(&mut scratch.doc_mut().configs.columns);
    scratch.doc_mut().configs.columns = all_columns.iter().skip(s.doc.configs.columns.len()).cloned().collect();
    let style_validation = scratch.doc.configuration_style_status(&copied);
    scratch.doc_mut().configs.columns = all_columns;
    style_validation?;
    let expected_count = state.bodies.iter().filter(|b| selected.contains(&source.model_body_component(b))).count();
    let copied_components: BTreeSet<_> = components.values().copied().collect();
    // A component copied into may have features of its own: only what the copy built counts.
    let own_features: BTreeSet<u64> = if into.is_some() { s.doc.features.iter().map(|f| f.id).collect() } else { BTreeSet::new() };
    let actual_count = copied
        .bodies
        .iter()
        .filter(|b| {
            let c = scratch.doc.model_body_component(b);
            copied_components.contains(&c) && (into != Some(c) || !own_features.contains(&b.feature))
        })
        .count();
    if actual_count != expected_count {
        return Err(bad(CMD, "copy produced an incomplete or unexpected set of bodies"));
    }
    for original in &original_state.bodies {
        let Some(after) = copied_bodies.get(original.name.as_str()) else {
            return Err(bad(CMD, "copy would remove a source body outside its independent history"));
        };
        if !original.body.same(&after.body) {
            return Err(bad(CMD, "copy would modify a source body; external destructive dependencies are not supported"));
        }
    }
    let mut pairs = Vec::with_capacity(expected_count);
    for body in state.bodies.iter().filter(|b| selected.contains(&source.model_body_component(b))) {
        let new = bodies.get(&body.name).ok_or_else(|| bad(CMD, format!("body {} has no clone identity", body.name)))?;
        let cloned = copied_bodies.get(new.as_str()).ok_or_else(|| bad(CMD, format!("copy did not reproduce body {}", body.name)))?;
        pairs.push((body, *cloned));
    }
    check_copies(source, &scratch.doc, &pairs)?;
    // What marks the source placement's bodies (hidden, locked, see-through), marks its copy's
    // (#25107), and the parts and folders hidden inside it are hidden in the copy (#37526).
    if let Some(o) = source_occurrence.as_ref().filter(|_| !origin.other_design && into.is_none()) {
        let from = super::component::occurrence_path(s, params, o.id, CMD).unwrap_or_else(|_| [s.doc.first_path(o.parent), vec![o.id]].concat());
        // (the copy's components have no browser groups)
        scratch.hide_copied_placements((&from, &clone_path), false, |o| occurrences.get(&o).copied());
        let marks = crate::occurrences::BodyMarks::of(&s.visibility);
        if !marks.is_empty() {
            let before = s.placed_body_names();
            scratch.mark_copied_bodies(&before, &marks, (&from, &clone_path), |b| bodies.get(b).cloned(), |o| occurrences.get(&o).copied());
        }
        // Only the copied placement contributes exceptions, even when siblings share a sketch.
        for (id, paths) in &s.visibility.hidden_sketch_copies {
            let Some(&new) = features.get(id) else { continue };
            for path in paths {
                let Some(tail) = path.strip_prefix(from.as_slice()) else { continue };
                let Some(rest) = tail.iter().map(|o| occurrences.get(o).copied()).collect::<Option<Vec<_>>>() else { continue };
                scratch.visibility.hidden_sketch_copies.entry(new).or_default().insert([clone_path.as_slice(), rest.as_slice()].concat());
            }
        }
    }
    // A sketch the browser hides or shows in a particular way, and a plane dragged to a size of its own,
    // are so in the copy too.
    if !origin.other_design && into.is_none() {
        let v = &mut scratch.visibility;
        for list in [&mut v.hidden_sketches, &mut v.shown_sketches, &mut v.hidden_profiles, &mut v.shown_dimensions] {
            let copied: Vec<u64> = list.iter().filter_map(|id| features.get(id).copied()).collect();
            list.extend(copied);
        }
    }
    for (old, new) in &features {
        if let Some(extent) = source.plane_extents.get(old).copied() {
            scratch.doc_mut().plane_extents.insert(*new, extent);
        }
    }
    // The parts inside the copy follow the parameters their moves were typed with, as those inside
    // the source do. A move typed in world axes keeps its source frame, so it is left out.
    for old in source.occurrences.iter().filter(|o| selected.contains(&o.parent) && !o.expressed_moves.is_empty()) {
        let originals: Vec<_> = old.expressed_moves.iter().filter(|m| !m.world).collect();
        let mut moves: Vec<_> = originals.iter().map(|m| (*m).clone()).collect();
        for e in moves.iter_mut().flat_map(|m| m.exprs_mut()) {
            *e = solidcraft_doc::clone_expression(e, &parameters);
        }
        if origin.other_design {
            // From another design the parameters came along, renamed where this design had the name. A move
            // that can't be read here (a length typed in that design's units, a name that didn't come) is
            // said to be left out, not dropped without a word.
            let before = moves.len();
            let values = solidcraft_doc::joints::Params::new(&scratch.doc);
            // Evaluating the move here is not enough: a name this design has of its own is not the source's
            // parameter, which has to have come (`parameters`) for the move to follow it.
            let mut came = originals.iter().map(|m| moves_params_come(m, |name| parameters.contains_key(name)));
            moves.retain(|m| came.next() == Some(true) && (source.units == scratch.doc.units || m.exprs().is_empty()) && m.eval(&values).is_ok());
            if moves.len() < before {
                let part = source.components.iter().find(|c| c.id == old.component).map_or("a part", |c| c.name.as_str());
                notices.push(format!("{part} keeps its place but not the move it was typed with, which this design can't read"));
            }
        }
        let Some(new) = occurrences.get(&old.id).and_then(|id| scratch.doc_mut().occurrences.iter_mut().find(|o| o.id == *id)) else { continue };
        new.expressed_moves = moves;
    }
    scratch.selection = vec![Sel::Occurrence { path: clone_path }];
    let out = super::component::reply(PasteNewResult {
        component: root,
        occurrence: root_occurrence,
        features: new_ids,
        components: components.len(),
        bodies: expected_count,
        frozen_bodies: frozen,
        notices,
        // (made once the copy is in the design: `component::paste_new`)
        welds: Vec::new(),
        weld_notes: Vec::new(),
        param_warnings: Vec::new(),
    })?;
    let config_maps = solidcraft_doc::config::ConfigCloneMaps { features, components, bodies, parameters: parameters.clone() };
    let parameters = parameters.into_iter().filter(|(old, _)| source_parameters.get(old.as_str()).is_some_and(|p| !p.model)).collect();
    Ok((scratch, out, Copied { parameters, config_maps, joints: joint_map, table_refused }))
}

/// Give each cloned occurrence moved by a cloned `CapturePosition` feature a `base_transform`
/// such that replaying the active cloned `CapturePosition` steps arrives at its copied pose.
fn seed_cloned_capture_bases(
    scratch: &mut Session,
    source: &Document,
    occurrences: &BTreeMap<u64, u64>,
    cloned_feature_ids: &BTreeSet<u64>,
    skip_occurrence: Option<u64>,
) -> Result<()> {
    let reverse: BTreeMap<u64, u64> = occurrences.iter().map(|(&old_id, &new_id)| (new_id, old_id)).collect();
    let mut touched = BTreeSet::new();
    for f in &scratch.doc.features {
        if cloned_feature_ids.contains(&f.id)
            && let FeatureKind::CapturePosition { moves, .. } = &f.kind
        {
            for m in moves {
                if Some(m.occurrence) != skip_occurrence && reverse.contains_key(&m.occurrence) {
                    touched.insert(m.occurrence);
                }
            }
        }
    }
    if touched.is_empty() {
        return Ok(());
    }
    let mut targets = BTreeMap::new();
    let mut bases = BTreeMap::new();
    for &new_id in &touched {
        let Some(target) = scratch.doc.occurrences.iter().find(|o| o.id == new_id).map(|o| o.transform) else {
            continue;
        };
        let seed = reverse
            .get(&new_id)
            .and_then(|&old_id| source.occurrences.iter().find(|o| o.id == old_id))
            .and_then(|o| o.base_transform)
            .unwrap_or(target);
        targets.insert(new_id, target);
        bases.insert(new_id, seed);
    }
    let vals = scratch.doc.evaluation_values();
    let marker = scratch.doc.marker.unwrap_or(usize::MAX);
    let mat_close = |a: &Mat, b: &Mat| a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-10);
    let max_passes = (touched.len() + 1).clamp(8, solidcraft_doc::MAX_PLACEMENT_DEPTH);
    let mut converged = false;
    for _ in 0..max_passes {
        let mut sim = (*scratch.doc).clone();
        for o in &mut sim.occurrences {
            if let Some(&base) = bases.get(&o.id) {
                o.transform = base;
            } else if let Some(base) = o.base_transform {
                o.transform = base;
            }
        }
        for (i, f) in scratch.doc.features.iter().enumerate() {
            if i >= marker || f.suppressed {
                continue;
            }
            if let FeatureKind::CapturePosition { moves, .. } = &f.kind {
                sim.apply_capture_position_step(&vals, moves)
                    .map_err(|e| bad(CMD, format!("copied Capture Position could not evaluate placement: {e}")))?;
            }
        }
        converged = true;
        for &id in &touched {
            let (Some(&base), Some(&target)) = (bases.get(&id), targets.get(&id)) else {
                continue;
            };
            let after = sim.occurrences.iter().find(|o| o.id == id).map_or(base, |o| o.transform);
            if !mat_close(&after, &target) {
                converged = false;
                let next_base = solidcraft_doc::mat_inverse(&after)
                    .map(|inv| solidcraft_doc::mat_mul(&base, &solidcraft_doc::mat_mul(&inv, &target)))
                    .filter(solidcraft_doc::is_placement)
                    .ok_or_else(|| bad(CMD, "copied Capture Position produced an invalid base placement"))?;
                bases.insert(id, next_base);
            }
        }
        if converged {
            break;
        }
    }
    if !converged {
        return Err(bad(CMD, "copied Capture Position failed to reproduce source placement"));
    }
    for o in &mut scratch.doc_mut().occurrences {
        if let Some(&base) = bases.get(&o.id) {
            o.base_transform = Some(base);
        }
    }
    Ok(())
}

/// What Break Link leaves out of a linked design's history.
#[derive(Default)]
struct LeftOut {
    /// The placements the active configuration suppresses, of components placed elsewhere too.
    placements: BTreeSet<u64>,
    /// The patterns of components that copy or made one of those, and the patterns of these. A
    /// pattern places all its copies again, from the placement it copies: it would show the one
    /// left out, or move the others. Without it the copies stay where they are.
    patterns: BTreeSet<u64>,
    /// The copies of those patterns that are suppressed as features, which show none.
    unseen: BTreeSet<u64>,
}

impl LeftOut {
    fn of(doc: &Document) -> LeftOut {
        let suppressed = &doc.configs.suppressed_occurrences;
        if suppressed.is_empty() {
            return LeftOut::default();
        }
        let placed: BTreeSet<u64> = doc.active_occurrences().map(|o| o.component).collect();
        // A value the table has no column for suppresses nothing.
        let columns: BTreeSet<u64> = doc
            .configs
            .columns
            .iter()
            .filter_map(|c| match c {
                solidcraft_doc::config::Column::SuppressOccurrence(id) => Some(*id),
                _ => None,
            })
            .collect();
        // Each pattern of components with its copies, and with the placements it copies.
        let mut patterns: Vec<(&Feature, &[u64], Vec<u64>)> = Vec::new();
        for f in &doc.features {
            if let FeatureKind::Pattern { components, occurrences, seeds, .. } = &f.kind
                && doc.is_component_pattern(f.id)
            {
                let copied = (0..components.len()).filter_map(|i| doc.pattern_seed_at(components, seeds, i)).map(|o| o.id).collect();
                patterns.push((f, occurrences.as_slice(), copied));
            }
        }
        // The copies of a suppressed pattern don't show whatever the configuration says.
        let idle: BTreeSet<u64> = patterns.iter().filter(|(f, ..)| f.suppressed).flat_map(|(_, copies, _)| copies.iter().copied()).collect();
        let out = |id: &u64| suppressed.contains(id) && columns.contains(id) && !idle.contains(id);
        let mut left = LeftOut {
            placements: doc.occurrences.iter().filter(|o| out(&o.id) && placed.contains(&o.component)).map(|o| o.id).collect(),
            ..LeftOut::default()
        };
        let mut inputs: BTreeSet<&str> = BTreeSet::new();
        for (f, copies, copied) in &patterns {
            let of_one = matches!(&f.kind, FeatureKind::Pattern { features, .. } if features.iter().any(|id| left.patterns.contains(&id.0)));
            if of_one || copies.iter().chain(copied).any(|id| left.placements.contains(id)) {
                left.patterns.insert(f.id);
                inputs.extend(f.param_names.iter().map(String::as_str));
                if f.suppressed {
                    left.unseen.extend(copies.iter().copied());
                }
            }
        }
        // One whose count or spacing something else reads has to come, with every placement it needs.
        let reads = |e: &str| solidcraft_doc::expr::references(e).iter().any(|name| inputs.contains(name.as_str()));
        let read = !inputs.is_empty()
            && (doc.params.iter().any(|p| reads(&p.expr))
                || doc.features.iter().any(|f| !left.patterns.contains(&f.id) && f.kind.expressions().into_iter().any(reads)));
        if read {
            let needed: BTreeSet<u64> = patterns.iter().flat_map(|(_, copies, copied)| copies.iter().chain(copied)).copied().collect();
            left.placements.retain(|id| !needed.contains(id));
            left.patterns.clear();
            left.unseen.clear();
        }
        left
    }
}

/// A copied body transfer moves its bodies between the copies of its components; one from
/// outside the copy is where the copy starts (it stays in place, in its destination). A copied
/// Pattern of components names the copies of its placements, and `not_copied`'s id for each one
/// that was not copied.
fn transfer_into_copy(
    kind: &mut FeatureKind,
    components: &BTreeMap<u64, u64>,
    occurrences: &BTreeMap<u64, u64>,
    not_copied: &BTreeMap<u64, u64>,
) -> Result<()> {
    if let FeatureKind::BodyTransfer { from, to, transform, .. } = kind {
        *to = *components.get(to).ok_or_else(|| bad(CMD, "transfer destination is outside the copied graph"))?;
        if let Some(mapped) = components.get(from) {
            *from = *mapped;
        } else {
            *from = *to;
            *transform = solidcraft_doc::IDENTITY;
        }
    }
    if let FeatureKind::Pattern { components: patterned, occurrences: copies, seeds, .. } = kind {
        for id in patterned.iter_mut() {
            *id = *components.get(id).ok_or_else(|| bad(CMD, "patterned component is outside the copied graph"))?;
        }
        // The copies the pattern placed are copied like every other placement, and are its copies
        // here too: with none, the copy's reconcile would place them a second time, and one of a
        // suppressed pattern would show. One that is not copied keeps its place in the list under
        // its `not_copied` id, and the pattern places it again.
        *copies = copies.iter().map(|id| occurrences.get(id).or_else(|| not_copied.get(id)).copied()).collect::<Option<_>>().unwrap_or_default();
        for seed in seeds.iter_mut() {
            *seed = *occurrences.get(seed).ok_or_else(|| bad(CMD, "a patterned placement is outside the copied graph"))?;
        }
    }
    Ok(())
}

/// A Mirror or Pattern copies each body where the placement it was picked at shows it: the copied
/// feature names the same placement inside the copy (`copied`), and so do a pattern's left-out
/// copies, which name their body by it, also a body the pattern doesn't pick: one another pattern it
/// copies picks, or one it picked before. A body that isn't copied (not in `bodies`) stays at its
/// placement. So does a body picked at a placement outside the copy, which then no longer shows it: the
/// copied feature says so when it is built.
fn picked_placements_into_copy(
    kind: &mut FeatureKind,
    old: &FeatureKind,
    bodies: &BTreeMap<String, String>,
    copied: impl Fn(&[u64]) -> Option<Vec<u64>>,
) {
    let (FeatureKind::Mirror { bodies: picked, .. } | FeatureKind::Pattern { bodies: picked, .. }) = old else { return };
    let (FeatureKind::Mirror { placements, .. } | FeatureKind::Pattern { placements, .. }) = &mut *kind else { return };
    // A left-out copy with no path may be of a body picked at the design's own root or without a placement.
    let mut at_root: BTreeSet<&str> = BTreeSet::new();
    for (body, path) in picked.iter().zip(placements.iter_mut()) {
        if bodies.contains_key(body.0.as_str())
            && let Some(new) = copied(path)
        {
            if path.is_empty() {
                at_root.insert(body.0.as_str());
            }
            *path = new;
        }
    }
    let (FeatureKind::Pattern { pattern: old, .. }, FeatureKind::Pattern { pattern, .. }) = (old, kind) else { return };
    let (solidcraft_doc::PatternKind::Rectangular { skip_members: originals, .. }
    | solidcraft_doc::PatternKind::Circular { skip_members: originals, .. }
    | solidcraft_doc::PatternKind::Path { skip_members: originals, .. }) = old;
    let (solidcraft_doc::PatternKind::Rectangular { skip_members, .. }
    | solidcraft_doc::PatternKind::Circular { skip_members, .. }
    | solidcraft_doc::PatternKind::Path { skip_members, .. }) = pattern;
    for (member, original) in skip_members.iter_mut().zip(originals) {
        // The body by its old name: a copied one may have taken the new name of one that is gone.
        if let solidcraft_doc::PatternMemberKey::Stable(solidcraft_doc::PatternMemberIdentity::Body { body, .. }) = &original.2
            && let solidcraft_doc::PatternMemberKey::Stable(solidcraft_doc::PatternMemberIdentity::Body { path, .. }) = &mut member.2
            && bodies.contains_key(body.0.as_str())
            && (!path.is_empty() || at_root.contains(body.0.as_str()))
            && let Some(new) = copied(path)
        {
            *path = new;
        }
    }
}

/// Component, occurrence path and frame of each placement.
type SourcePlacements = Vec<(u64, Vec<u64>, Mat)>;

fn joined(bodies: &BTreeMap<String, String>, placed: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    bodies.iter().chain(placed).map(|(old, new)| (old.clone(), new.clone())).collect()
}

/// A copied component's placements and those of its copy, for what a sketch reads at a further placement of
/// another part in it.
struct CopiedTree<'a, 's> {
    source: &'s Document,
    /// The component copied, and its placements in `source`.
    root: u64,
    source_roots: &'a BTreeSet<u64>,
    /// The model of `source`: of one copied in another design, only what was copied.
    source_state: &'s solidcraft_doc::ModelState,
    /// The placements of `source` and what names their bodies, worked out for the first sketch that needs them.
    source_names: &'a std::cell::OnceCell<(SourcePlacements, solidcraft_doc::WorldNames<'s>)>,
    /// The placements of `source` moved but not captured yet. The copy has them where they were moved to, while
    /// the original's sketches are still built where they were.
    pending_moves: &'a BTreeMap<u64, Mat>,
    /// The design the copy is made in, with the copy's placements, and its model without the copy.
    copy: &'a Document,
    copy_state: &'a solidcraft_doc::ModelState,
    /// The placement of the copy.
    clone_path: &'a [u64],
    components: &'a BTreeMap<u64, u64>,
    occurrences: &'a BTreeMap<u64, u64>,
    bodies: &'a BTreeMap<String, String>,
}

impl CopiedTree<'_, '_> {
    /// Whether a move not captured yet stands between the placement of the copied component and what `path` places in it.
    fn moved_inside(&self, path: &[u64]) -> bool {
        self.above(path).and_then(|above| path.get(above.len()..)).is_some_and(|inside| inside.iter().any(|id| self.pending_moves.contains_key(id)))
    }

    /// The part of `path` down to the placement of the copied component it goes through.
    fn above<'p>(&self, path: &'p [u64]) -> Option<&'p [u64]> {
        if self.root == 0 {
            return path.get(..0);
        }
        path.iter().position(|id| self.source_roots.contains(id)).and_then(|i| path.get(..=i))
    }

    /// The bodies that the links and 3D constraints of the sketch `f` read at a further placement of their part, which
    /// they name as the world does (`Body1 (Asm:1/Part:2)`), and what the world calls the same placement in the copy:
    /// `bodies` with them, and they alone. `None` when it reads none. One outside the copy is left out: also one in
    /// another placement of the copied component than the sketch is read in, as the copy has one placement. So is one
    /// moved but not captured: the copy's curve would no longer be the original's.
    fn linked_bodies(&self, f: &Feature) -> Option<(BTreeMap<String, String>, BTreeMap<String, String>)> {
        let FeatureKind::Sketch { plane, sketch } = &f.kind else { return None };
        let mut wanted: BTreeSet<&str> =
            sketch.linked_bodies().into_iter().filter(|name| !name.is_empty() && !self.bodies.contains_key(*name)).collect();
        if wanted.is_empty() {
            return None;
        }
        // A body outside the copy may itself be called as a placement would be.
        for name in self.source.features.iter().flat_map(|feature| &feature.body_names) {
            wanted.remove(name.as_str());
        }
        // The name of a further placement starts with its body's, or with that in quotes where the plain one is no sure name.
        let named = |body: &str| wanted.iter().any(|name| name.starts_with(body) || name.starts_with(&Value::from(body).to_string()));
        let candidates: Vec<(&String, &String)> = self.bodies.iter().filter(|(old, _)| named(old)).collect();
        if candidates.is_empty() {
            return None;
        }
        // The placement the sketch is read in: its face's, else its component's first.
        let author = super::sketch::face::anchor(plane).map(|anchor| &anchor.author_path).filter(|path| !path.is_empty());
        let first = self.source.first_path(f.component);
        let author_path = author.unwrap_or(&first);
        let above = self.above(author_path)?;
        if self.moved_inside(author_path) {
            return None;
        }
        let destination = if author.is_some() { self.clone_path.to_vec() } else { self.copy.first_path(*self.components.get(&self.root)?) };
        let (places, shown) =
            self.source_names.get_or_init(|| (self.source.placements_as_designed(), solidcraft_doc::WorldNames::new(self.source, self.source_state)));
        let copied = solidcraft_doc::WorldNames::new(self.copy, self.copy_state);
        let taken: BTreeSet<&str> = self.bodies.values().map(String::as_str).collect();
        let keys_taken = taken.iter().any(|name| name.contains("@occ["));
        let mut linked = BTreeMap::new();
        for (component, path, _) in places {
            if self.above(path) != Some(above) || self.moved_inside(path) {
                continue;
            }
            let Some(&copy) = self.components.get(component) else { continue };
            for &(old, new) in &candidates {
                let world = shown.name(old, *component, path);
                if !wanted.contains(world.as_str()) {
                    continue;
                }
                let Ok(path) = cloned_path(self.source, path, self.root, &destination, self.occurrences) else { continue };
                let placed = copied.name(new, copy, &path);
                // The world gives a placement another name where a body has this one or is named like a key.
                if placed != *new && (keys_taken || taken.contains(placed.as_str())) {
                    continue;
                }
                linked.insert(world, placed);
            }
        }
        if linked.is_empty() {
            return None;
        }
        Some((joined(self.bodies, &linked), linked))
    }

    /// Point a link that was made between two placements in the copied component at the same two in the copy. One made
    /// to something outside it, to another placement of the component or across a move not captured yet stays as it is.
    fn place_link(&self, placement: &mut solidcraft_sketch::LinkPlacement) {
        if self.above(&placement.source).is_none() || self.above(&placement.source) != self.above(&placement.author) {
            return;
        }
        if self.moved_inside(&placement.source) || self.moved_inside(&placement.author) {
            return;
        }
        let copied = |path: &[u64]| cloned_path(self.source, path, self.root, self.clone_path, self.occurrences);
        if let (Ok(source), Ok(author)) = (copied(&placement.source), copied(&placement.author)) {
            (placement.source, placement.author) = (source, author);
        }
    }
}

/// What copied features point at outside the copy, in words: the external references Paste New
/// keeps within one design (`notices`), and the bodies they work on that aren't copied.
fn outside_references(notices: &[String], feats: &[Feature], bodies: &BTreeMap<String, String>) -> Vec<String> {
    let mut out: Vec<String> =
        notices.iter().map(|n| n.replace(" retains an external ", " uses a ").replace(" retains external ", " uses ")).collect();
    for f in feats {
        for body in f.kind.input_bodies() {
            if !bodies.contains_key(&body) {
                out.push(format!("{} uses body {body}", f.name));
            }
        }
    }
    out
}

/// A words expression with each parameter renamed as `parameters` says, all at once.
fn renamed_words(source: &str, parameters: &BTreeMap<String, String>) -> String {
    let used = solidcraft_doc::text_params::references(source);
    let used: Vec<_> = parameters.iter().filter(|(old, _)| used.contains(old)).collect();
    let mut out = source.to_string();
    let mut temporary = Vec::with_capacity(used.len());
    for (i, (old, new)) in used.iter().enumerate() {
        // A stand-in no parameter of either design has, so the second pass renames only these.
        let mut token = format!("__clone_reference_{i}");
        while source.contains(&token) || used.iter().any(|(_, n)| **n == token) {
            token.push('_');
        }
        out = solidcraft_doc::text_params::rename_reference(&out, old, &token);
        temporary.push((token, new));
    }
    for (token, new) in temporary {
        out = solidcraft_doc::text_params::rename_reference(&out, &token, new);
    }
    out
}

/// Whether every parameter the source move `m` names is one `come` accepts (it came, or can come, with the copy).
fn moves_params_come(m: &solidcraft_doc::ExpressedMove, come: impl Fn(&str) -> bool) -> bool {
    m.exprs().into_iter().all(|(_, e)| solidcraft_doc::expr::references(e).iter().all(|name| come(name)))
}

/// The expressions a design's joints, couplings, motion studies and Capture Position features read
/// parameters with. Traces, motion link offsets and studies that key no joint are left out: a copy
/// keeps none of them.
fn motion_expressions(source: &Document) -> Vec<String> {
    let mut a = source.assembly.clone();
    a.traces.clear();
    a.studies.retain(|study| !study.keys.is_empty());
    a.links.iter_mut().for_each(|l| l.offset_expr = None);
    let mut out: Vec<String> = a.exprs().into_iter().map(|(_, _, e)| e.to_string()).collect();
    let curves = a.study_curve_exprs().into_iter().flat_map(solidcraft_doc::expr::references);
    out.extend(curves.filter(|name| name != "step" && name != "t"));
    for key in a.studies.iter().flat_map(|study| &study.params) {
        out.push(key.name.clone());
        if solidcraft_doc::text_params::is_built(&key.value) {
            out.extend(solidcraft_doc::text_params::references(&key.value));
        } else {
            out.push(key.value.clone());
        }
    }
    for f in &source.features {
        if let FeatureKind::CapturePosition { joints, .. } = &f.kind {
            out.extend(joints.iter().flat_map(|j| j.exprs.iter().flatten()).cloned());
        }
    }
    out
}

/// Give the joints, motion links and motion studies just copied into `doc` (those after the counts
/// in `before`) the names their parameters have here. Capture Position features are renamed with
/// the other features.
fn rename_motion_parameters(doc: &mut Document, before: (usize, usize, usize), parameters: &BTreeMap<String, String>) {
    let a = &mut doc.assembly;
    let mut copied = solidcraft_doc::joints::Assembly {
        joints: a.joints.split_off(before.0.min(a.joints.len())),
        links: a.links.split_off(before.1.min(a.links.len())),
        studies: a.studies.split_off(before.2.min(a.studies.len())),
        ..Default::default()
    };
    let rename = |e: &mut String| *e = solidcraft_doc::clone_expression(e, parameters);
    copied.exprs_mut().into_iter().for_each(rename);
    // `step` and `t` in a curve are its own variables.
    let mut others = parameters.clone();
    others.retain(|old, _| old != "step" && old != "t");
    for e in copied.study_curve_exprs_mut() {
        *e = solidcraft_doc::clone_expression(e, &others);
    }
    for key in copied.studies.iter_mut().flat_map(|study| &mut study.params) {
        if let Some(new) = parameters.get(&key.name) {
            key.name = new.clone();
        }
        if solidcraft_doc::text_params::is_built(&key.value) {
            key.value = renamed_words(&key.value, parameters);
        } else {
            rename(&mut key.value);
        }
    }
    a.joints.append(&mut copied.joints);
    a.links.append(&mut copied.links);
    a.studies.append(&mut copied.studies);
}

/// [`copy_user_parameters`] with those a configuration table names (`table`) too. Where only the
/// table's don't fit, the others are copied without them and the reply says why.
fn copy_parameters_with_table(
    scratch: &mut Session,
    source: &Document,
    feats: &[Feature],
    others: Vec<String>,
    table: Vec<String>,
    parameters: &mut BTreeMap<String, String>,
) -> Result<Option<String>> {
    if table.is_empty() {
        return copy_user_parameters(scratch, source, feats, others, parameters).map(|()| None);
    }
    let before = parameters.clone();
    let all = others.iter().cloned().chain(table).collect();
    // It refuses before it changes `scratch`.
    let Err(why) = copy_user_parameters(scratch, source, feats, all, parameters) else { return Ok(None) };
    *parameters = before;
    copy_user_parameters(scratch, source, feats, others, parameters)?;
    Ok(Some(match why {
        crate::EngineError::BadParams { msg, .. } => msg,
        other => other.to_string(),
    }))
}

/// The user parameters copied features use (their expressions, their dimensions' and those placing
/// 3D sketch points), and the ones those use, copied from `source` into `scratch`: named as they
/// were where that name is free, else `w_2`, `w_3`…; `parameters` maps each to its copy.
fn copy_user_parameters(
    scratch: &mut Session,
    source: &Document,
    feats: &[Feature],
    others: Vec<String>,
    parameters: &mut BTreeMap<String, String>,
) -> Result<()> {
    let user: BTreeMap<&str, &solidcraft_doc::Param> = source.params.iter().filter(|p| !p.model).map(|p| (p.name.as_str(), p)).collect();
    let mut pending: Vec<String> = feats.iter().flat_map(|f| f.kind.expressions()).map(str::to_string).collect();
    // The expressions a sketch keeps outside its dimensions: those placing its points (#33452), in
    // 3D too (#10608), and its texts' and equation curves', which `remap_clone` renames with the
    // rest. An equation curve's own variable hides a parameter of its name in x, y and z.
    for sketch in feats.iter().filter_map(|f| match &f.kind {
        FeatureKind::Sketch { sketch, .. } => Some(sketch),
        _ => None,
    }) {
        let formulas: Vec<&String> = sketch.equations.iter().flat_map(|eq| eq.list().into_iter().map(|(_, e)| e)).collect();
        let others = sketch.text_exprs().into_iter().map(|(_, e)| e).filter(|e| !formulas.iter().any(|f| std::ptr::eq(*f, *e)));
        pending.extend(others.cloned());
        for eq in &sketch.equations {
            // A name alone is an expression that refers to it.
            for (what, e) in eq.list() {
                pending.extend(solidcraft_doc::expr::references(e).into_iter().filter(|name| !eq.hides(what, name)));
            }
        }
    }
    pending.extend(parameters.keys().filter_map(|old| source.params.iter().find(|p| p.model && p.name == *old)).map(|p| p.expr.clone()));
    // The parameters read by the sheet metal rules that come along.
    for pick in feats.iter().filter_map(|f| sheet_rule_pick(&f.kind)) {
        let rule = source.sheet_rule(pick.as_deref());
        pending.extend(rule.fields().into_iter().flat_map(|(field, e, _)| solidcraft_doc::sheet::rule_references(field, e)));
    }
    pending.extend(others);
    let mut used: BTreeSet<&str> = BTreeSet::new();
    let mut work = 0usize;
    while let Some(expr) = pending.pop() {
        for name in solidcraft_doc::expr::references(&expr) {
            work += 1;
            if work > 100_000 {
                return Err(bad(CMD, "parameter references exceed copy work limit"));
            }
            if let Some((key, p)) = user.get_key_value(name.as_str())
                && used.insert(key)
            {
                pending.push(p.expr.clone());
            }
        }
    }
    // One `parameters` names already has come along.
    let copied: Vec<&solidcraft_doc::Param> =
        source.params.iter().filter(|p| used.contains(p.name.as_str()) && !parameters.contains_key(&p.name)).collect();
    if scratch.doc.params.len() + copied.len() > solidcraft_doc::MAX_PARAMS {
        return Err(bad(CMD, "too many copied parameters"));
    }
    let mut taken = super::clipboard_foreign::copy_parameter_names(&scratch.doc);
    taken.extend(parameters.values().cloned());
    for p in &copied {
        let name = super::clipboard_foreign::free_parameter_name(&p.name, &mut taken)?;
        parameters.insert(p.name.clone(), name);
    }
    for p in copied {
        let name = parameters.get(&p.name).cloned().unwrap_or_default();
        let expr = solidcraft_doc::clone_expression(&p.expr, parameters);
        scratch.doc_mut().params.push(solidcraft_doc::Param { name, expr, unit: p.unit.clone(), comment: p.comment.clone(), model: false });
    }
    Ok(())
}

/// The couplings and motion studies just pasted from another design (those after the counts in
/// `before`) name its parameters. The ones they read come along, and are read under the names
/// they have here. A gear size or key value that reads what is not copied, even through another
/// parameter, is kept as the number the source shows. So is one typed for other units, unless it
/// is only the name of a parameter that has a unit. `other_units` is the source's parameter values
/// where its units differ from this design's.
fn bring_motion_parameters(
    scratch: &mut Session,
    source: &Document,
    before: (usize, usize),
    parameters: &mut BTreeMap<String, String>,
    other_units: Option<&BTreeMap<String, solidcraft_doc::expr::Value>>,
) -> Result<()> {
    use solidcraft_doc::expr::{Kind, references};
    use solidcraft_doc::joints::Size;
    use solidcraft_doc::text_params;
    // The parameters that read, directly or through others, something that is not copied.
    let user: BTreeSet<&str> = source.params.iter().filter(|p| !p.model).map(|p| p.name.as_str()).collect();
    let mut readers: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut broken: Vec<&str> = Vec::new();
    for p in source.params.iter().filter(|p| !p.model) {
        for name in references(&p.expr) {
            if user.contains(name.as_str()) {
                readers.entry(name).or_default().push(&p.name);
            } else if !parameters.contains_key(&name) {
                broken.push(&p.name);
            }
        }
    }
    let mut unsound: BTreeSet<&str> = BTreeSet::new();
    while let Some(name) = broken.pop() {
        if unsound.insert(name) {
            broken.extend(readers.get(name).into_iter().flatten());
        }
    }
    let comes = |e: &str, parameters: &BTreeMap<String, String>| {
        references(e).iter().all(|n| if user.contains(n.as_str()) { !unsound.contains(n.as_str()) } else { parameters.contains_key(n) })
    };
    let assembly = &scratch.doc.assembly;
    let links = assembly.links.get(before.0..).unwrap_or_default();
    let studies = assembly.studies.get(before.1..).unwrap_or_default();
    let sizes = links.iter().filter_map(|l| l.coupling.as_ref()).flat_map(|c| c.sizes());
    let mut read: Vec<String> = sizes.filter_map(|s| if let Size::Expr(e) = s { Some(e.clone()) } else { None }).collect();
    read.extend(studies.iter().flat_map(|s| &s.keys).flat_map(|k| k.exprs.iter().flatten().cloned()));
    read.retain(|e| comes(e, parameters));
    for key in studies.iter().flat_map(|s| &s.keys) {
        // `step` and `t` in a curve are its own variables.
        let curves = key.curves.iter().flatten().flat_map(|c| references(c));
        read.extend(curves.filter(|name| name != "step" && name != "t"));
    }
    for key in studies.iter().flat_map(|s| &s.params) {
        read.push(key.name.clone());
        if text_params::is_built(&key.value) {
            read.extend(text_params::references(&key.value));
        } else if source.text_param(&key.name).is_none() {
            // A text parameter's plain value is words, whatever they say.
            read.push(key.value.clone());
        }
    }
    let known: BTreeSet<String> = parameters.keys().cloned().collect();
    copy_user_parameters(scratch, source, &[], read, parameters)?;
    for (old, new) in parameters.iter().filter(|(old, _)| !known.contains(*old)) {
        if let Some(comment) = source.param_comments.get(old) {
            scratch.doc_mut().param_comments.insert(new.clone(), comment.clone());
        }
    }
    // A parameter's own unit goes with it, so its name alone reads the same in any units.
    let follows = |e: &str| comes(e, parameters) && other_units.is_none_or(|values| values.get(e.trim()).is_some_and(|v| !v.unitless()));
    let rename = |e: &str| solidcraft_doc::clone_expression(e, parameters);
    let mut curve_names = parameters.clone();
    curve_names.retain(|old, _| old != "step" && old != "t");
    let assembly = &mut scratch.doc_mut().assembly;
    for coupling in assembly.links.iter_mut().skip(before.0).filter_map(|l| l.coupling.as_mut()) {
        for size in coupling.sizes_mut() {
            let Size::Expr(e) = size else { continue };
            if follows(e) {
                *e = rename(e);
            } else if let Ok(length) = source.eval(e, Kind::Length) {
                *size = Size::Length(length);
            }
        }
    }
    // The copied studies' joints have new ids, so the kind of value a key asks for is read off them.
    let angles: BTreeSet<(u64, usize)> =
        assembly.joints.iter().flat_map(|j| (0..j.kind.dofs().len()).filter(|i| j.kind.is_angle(*i)).map(|i| (j.id, i))).collect();
    for study in assembly.studies.iter_mut().skip(before.1) {
        for key in &mut study.keys {
            let kind = if angles.contains(&(key.joint, key.index)) { Kind::Angle } else { Kind::Length };
            for (e, point) in key.exprs.iter_mut().zip(&mut key.points) {
                let Some(text) = e.as_deref() else { continue };
                if follows(text) {
                    *e = Some(rename(text));
                } else if let Ok(value) = source.eval(text, kind) {
                    point.1 = value;
                    *e = None;
                }
            }
            if key.exprs.iter().all(Option::is_none) {
                key.exprs.clear();
            }
            for curve in key.curves.iter_mut().flatten() {
                *curve = solidcraft_doc::clone_expression(curve, &curve_names);
            }
        }
        for key in &mut study.params {
            if text_params::is_built(&key.value) {
                key.value = renamed_words(&key.value, parameters);
            } else if source.text_param(&key.name).is_none() {
                key.value = rename(&key.value);
            }
            if let Some(new) = parameters.get(&key.name) {
                key.name = new.clone();
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "component_clone_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "component_clone_annotations_tests.rs"]
mod annotations_tests;
