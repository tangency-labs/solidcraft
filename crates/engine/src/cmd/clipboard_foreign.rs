//! Independent sketch features pasted from the immutable clipboard of another design.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_doc::{Document, Feature, FeatureKind, Mat, PlaneRef};
use solidcraft_geom::prelude::*;

use crate::params::{bad, move3};
use crate::schema::timeline_clipboard::{PasteResult, Pasted};
use crate::{Result, Sel, Session};

const CMD: &str = "timeline.paste";

/// References to geometry outside the copied sketches must never resolve against coincident
/// IDs or names in the destination. Fixed and expression-placed planes are self-contained.
fn independent_plane(plane: &PlaneRef, depth: usize) -> Result<()> {
    if depth > 64 {
        return Err(bad(CMD, "copied plane nesting exceeds 64"));
    }
    match plane {
        PlaneRef::Origin { .. } | PlaneRef::Custom { .. } | PlaneRef::Placed { .. } => Ok(()),
        PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } | PlaneRef::AtAngle { base, line: None, pivot: None, .. } => {
            independent_plane(base, depth + 1)
        }
        _ => Err(bad(CMD, "the copied sketch's plane depends on model geometry; convert it to a fixed plane before pasting into another design")),
    }
}

fn independent_links(sketch: &solidcraft_sketch::Sketch, features: &BTreeSet<u64>, moved: bool) -> Result<()> {
    use solidcraft_sketch::LinkSource as L;
    for link in &sketch.links {
        let supported = match &link.source {
            L::Text { .. } | L::SketchAxis { .. } => true,
            L::SketchCurve { sketch, .. } | L::SketchPoint { sketch, .. } => features.contains(sketch),
            L::Origin | L::Axis { .. } => !moved,
            L::Plane { name } => !moved && cad_values::Plane::named(name).is_some(),
            _ => false,
        };
        if !supported {
            return Err(bad(
                CMD,
                "the copied sketch has external projected geometry; unlink it or copy its source sketches before pasting into another design",
            ));
        }
    }
    Ok(())
}

pub(super) fn copy_parameter_names(doc: &Document) -> BTreeSet<String> {
    doc.param_defs()
        .into_iter()
        .map(|p| p.name)
        .chain(doc.text_params.iter().map(|p| p.name.clone()))
        .chain(doc.driven_params().into_iter().map(|p| p.name))
        .chain(doc.user_parameter_groups.groups().iter().filter(|g| g.namespace && g.parent.is_none()).map(|g| g.name.clone()))
        .collect()
}

// A paste brings the dependency closure, not the source design's namespace tree.
// Map every reference to an independent flat key, including at the byte limit.
pub(super) fn free_parameter_name(base: &str, taken: &mut BTreeSet<String>) -> Result<String> {
    let stem = base.replace('.', "_");
    for index in 1..=taken.len() + 2 {
        let suffix = if index == 1 { String::new() } else { format!("_{index}") };
        let mut name = stem.clone();
        name.truncate(stem.floor_char_boundary(64 - suffix.len()));
        name.push_str(&suffix);
        if Document::param_name_problem(&name).is_none() && taken.insert(name.clone()) {
            return Ok(name);
        }
    }
    Err(bad(CMD, format!("no free name for copied parameter {base}")))
}

fn model_parameter_name(taken: &mut BTreeSet<String>) -> Result<String> {
    for index in 1..=taken.len() + 1 {
        let name = format!("d{index}");
        if taken.insert(name.clone()) {
            return Ok(name);
        }
    }
    Err(bad(CMD, "no free model parameter name"))
}

/// Bring the complete expression dependency graph, including dimensions driven by another
/// dimension. Use the source definitions' units, never a destination parameter with the same name.
fn parameters(target: &mut Document, source: &Document, features: &[Feature], mapped: &mut BTreeMap<String, String>) -> Result<()> {
    let definitions: BTreeMap<_, _> = source.param_defs().into_iter().map(|p| (p.name.clone(), p)).collect();
    let mut pending: Vec<String> = features.iter().flat_map(|f| f.kind.expressions()).flat_map(solidcraft_doc::expr::references).collect();
    let mut texts = BTreeSet::new();
    for feature in features {
        if let FeatureKind::Sketch { sketch, .. } = &feature.kind {
            pending.extend(sketch.dimension_params().into_iter().cloned());
            let text_and_points = sketch
                .links
                .iter()
                .filter_map(|l| match &l.source {
                    solidcraft_sketch::LinkSource::Text { exprs, .. } => Some(exprs.list()),
                    _ => None,
                })
                .flatten()
                .chain(sketch.points.iter().filter_map(|p| p.exprs.as_deref()).flat_map(solidcraft_sketch::PointExprs::list))
                // 3D points placed by expressions (#10608).
                .chain(sketch.wire_point_exprs());
            pending.extend(text_and_points.flat_map(|(_, e)| solidcraft_doc::expr::references(e)));
            for equation in &sketch.equations {
                for (what, e) in equation.list() {
                    pending.extend(solidcraft_doc::expr::references(e).into_iter().filter(|n| !equation.hides(what, n)));
                }
            }
            texts.extend(sketch.text_word_exprs().into_iter().flat_map(|e| solidcraft_doc::text_params::references(e)));
        }
    }
    let mut used = BTreeSet::new();
    let mut work = 0;
    while let Some(name) = pending.pop() {
        work += 1;
        if work > 100_000 {
            return Err(bad(CMD, "copied parameter references exceed work limit"));
        }
        // A point's coordinate (`p1.x`) comes with its sketch.
        if name.contains('.') && !definitions.contains_key(&name) && source.measured_param(&name).is_none() {
            continue;
        }
        if used.insert(name.clone()) {
            let p = definitions.get(&name).ok_or_else(|| bad(CMD, format!("copied sketch uses missing parameter {name}")))?;
            pending.extend(solidcraft_doc::expr::references(&p.expr));
        }
    }
    if target.params.len() + target.text_params.len() + used.len() + texts.len() > solidcraft_doc::MAX_PARAMS {
        return Err(bad(CMD, "too many copied parameters"));
    }
    let mut taken = copy_parameter_names(target);
    taken.extend(mapped.values().cloned());
    for name in &used {
        if mapped.contains_key(name) {
            continue;
        }
        let definition = definitions.get(name).ok_or_else(|| bad(CMD, "missing copied parameter definition"))?;
        let model = source.param(name).is_none_or(|p| p.model);
        let new = if model {
            let new = model_parameter_name(&mut taken)?;
            target.params.push(solidcraft_doc::Param {
                name: new.clone(),
                expr: definition.expr.clone(),
                unit: definition.unit.clone(),
                comment: String::new(),
                model: true,
            });
            new
        } else {
            let new = free_parameter_name(name, &mut taken)?;
            let mut p = source.param(name).cloned().ok_or_else(|| bad(CMD, "missing copied user parameter"))?;
            p.name = new.clone();
            target.params.push(p);
            new
        };
        mapped.insert(name.clone(), new);
    }
    for name in texts {
        let mut p = source.text_param(&name).cloned().ok_or_else(|| bad(CMD, format!("copied sketch uses missing text parameter {name}")))?;
        // A text built from parameters (#26038) arrives as the text it reads now: the names it
        // is built from mean other things, or nothing, in the target design.
        if p.built {
            p.text = source.text_value(&name, &source.param_values().0).map_err(|e| bad(CMD, format!("copied text parameter {name}: {e}")))?;
            p.built = false;
        }
        p.name = free_parameter_name(&name, &mut taken)?;
        mapped.insert(name, p.name.clone());
        target.text_params.push(p);
    }
    for (old, new) in mapped.iter() {
        if let Some(definition) = definitions.get(old)
            && let Some(p) = target.params.iter_mut().find(|p| p.name == *new)
        {
            p.expr = solidcraft_doc::clone_expression(&definition.expr, mapped);
            p.comment = source.param(old).map(|p| p.comment.clone()).or_else(|| source.param_comments.get(old).cloned()).unwrap_or_default();
        }
        if let Some(comment) = source.param_comments.get(old) {
            target.param_comments.insert(new.clone(), comment.clone());
        }
    }
    Ok(())
}

/// The number in `(20) / 2`, where it has no unit.
fn halved_number(e: &str) -> Option<&str> {
    e.trim().strip_prefix('(')?.strip_suffix(") / 2").filter(|whole| solidcraft_doc::expr::is_bare_number(whole))
}

/// Length expression `e` with the design's `units` (`scale` mm) written into what it reads in them:
/// a number added to a length, or a result with no unit. `values` are the parameters it reads.
/// `None` where nothing is to be written, or the unit can't be (`max(w, 1)`).
pub(crate) fn length_with_unit(e: &str, units: &str, scale: f64, values: &BTreeMap<String, solidcraft_doc::expr::Value>) -> Option<String> {
    use solidcraft_doc::expr;
    // A radius saved from a bare diameter before #779, `(20) / 2`, opens as that diameter in
    // the design's units, so it follows them as the bare number did.
    if halved_number(e).is_some() || expr::is_literal(e) {
        return None;
    }
    let look = |name: &str| values.get(name).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter {name}")));
    // One that doesn't read here is left for the rebuild to report.
    let value = expr::eval_with(e, &look).ok()?;
    // A length that adds a bare number (`w + 1`) reads the number in the design's units: it
    // keeps the old unit by naming it.
    if !value.unitless() {
        return expr::with_unit_on_added_numbers(e, units.trim(), scale, &look).filter(|written| written.len() <= 4096);
    }
    let written = format!("({}) * {scale} mm", e.trim_start().strip_prefix('=').unwrap_or(e));
    // As long and as deeply nested as an expression may be.
    (written.len() <= 4096 && expr::eval_with(&written, &look).is_ok()).then_some(written)
}

/// A clearance hole copied into another design whose bolt is a text parameter or words expression
/// of its own design (#36051) keeps the size it has there, written out: a parameter of that name
/// in the other design is none of its. One that followed the bolt keeps the diameter it has now,
/// without its allowance, as a hole that stops following does.
pub(crate) fn freeze_bolt(source: &solidcraft_doc::Document, feature: &mut solidcraft_doc::Feature) {
    let follows = solidcraft_doc::hole_bolt_follows(feature);
    let nominal = source.hole_nominal(feature).ok();
    let FeatureKind::Hole { clearance: Some(bolt), diameter, thread: None, .. } = &mut feature.kind else { return };
    if solidcraft_doc::hole_clearance::is_written_size(&bolt.size) {
        return;
    }
    let Some(size) =
        source.hole_bolt_size(&bolt.size, &source.param_values().0).ok().and_then(|now| solidcraft_doc::hole_clearance::clearance_size_name(&now))
    else {
        return;
    };
    bolt.size = size;
    bolt.table_diameter = None;
    if let Some(nominal) = nominal.filter(|_| follows) {
        *diameter = nominal;
    }
}

/// The configuration cell `cell`, a length typed in a design in `units`, written with that unit in
/// it, for [`Document::preserve_configuration_units`]; `values` are its row's parameter values.
/// None where the text stays: it reads the same in every unit, or has no place for the unit.
pub(super) fn cell_with_unit(cell: &str, units: &str, values: &BTreeMap<String, solidcraft_doc::expr::Value>) -> Option<String> {
    use solidcraft_doc::expr;
    let Some((expr::Kind::Length, scale)) = expr::unit_info(units.trim()) else { return None };
    // A cell keeps its size, also one that holds an old file's radius (`length_with_unit`).
    if let Some(whole) = halved_number(cell) {
        return Some(format!("({} {}) / 2", whole.trim(), units.trim()));
    }
    let look = |name: &str| values.get(name).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter {name}")));
    // `w / (n + 1)` with `n` a length: a unit after the whole would leave the 1 to the design's.
    // `w * (n + 1)` with `n` a count: right in every unit, also when `n` is 0 now and 1 later.
    let stays = if expr::eval_with(cell, &look).ok()?.unitless() {
        expr::differs_between_design_units(cell, &look)
    } else {
        expr::eval_with_units_given(cell, &look).is_some()
    };
    if stays { None } else { length_with_unit(cell, units, scale, values) }
}

/// A length typed as a sum or a parameter with no unit (`w`, `1+1`) is read in its design's
/// display units. Before such a feature meets other units, write the old `units` into it: its
/// lengths, the points that place it, and a sketch's typed point (2D and 3D) and text places.
/// `values` are the parameters it reads. A formula's `=` (`=w`, #4681) is read only at the start, so it stays
/// out of `(…)`. A bare number that is a length inside a function or a product gets the unit there: `max(w, 1)`
/// as `max(w, 1 in)`. Replies whether anything was written, and the lengths no unit could be written into, which read
/// otherwise in other units.
pub(super) fn keep_length_units(kind: &mut FeatureKind, units: &str, values: &BTreeMap<String, solidcraft_doc::expr::Value>) -> (bool, Vec<String>) {
    keep_lengths(kind, units, values, false)
}

/// [`keep_length_units`]; with `foreign`, a radius saved before #779 as `(20) / 2` keeps its size too, which in its own
/// design follows the units.
fn keep_lengths(kind: &mut FeatureKind, units: &str, values: &BTreeMap<String, solidcraft_doc::expr::Value>, foreign: bool) -> (bool, Vec<String>) {
    use solidcraft_doc::expr::{self, Kind};
    let mut left: Vec<String> = Vec::new();
    let Some((Kind::Length, scale)) = expr::unit_info(units.trim()) else { return (false, left) };
    let look = |name: &str| values.get(name).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter {name}")));
    let mut rewritten = |e: &str| {
        if let Some(written) = length_with_unit(e, units, scale, values) {
            return Some(written);
        }
        // One that doesn't read here is left for the rebuild to report.
        let value = expr::eval_with(e, &look).ok().filter(|_| !expr::is_literal(e) && (foreign || halved_number(e).is_none()))?;
        if !value.unitless() && expr::eval_with_units_given(e, &look).is_some() {
            return None;
        }
        let written = expr::with_unit_on_bare_lengths(e, units.trim(), scale, &look).filter(|written| written.len() <= 4096);
        if written.is_none() && !left.iter().any(|known| known == e) {
            left.push(e.to_string());
        }
        written
    };
    let mut changed = false;
    for (_, e, input) in kind.inputs_mut() {
        if input == Kind::Length
            && let Some(new) = rewritten(e)
        {
            *e = new.into();
            changed = true;
        }
    }
    for e in kind.placement_lengths_mut() {
        if let Some(new) = rewritten(e) {
            *e = new.into();
            changed = true;
        }
    }
    // A clearance hole's record of the texts its length fields were given (#36051), rewritten as
    // they are.
    for e in kind.hole_record_texts_mut() {
        if let Some(new) = rewritten(e) {
            *e = new;
            changed = true;
        }
    }
    let FeatureKind::Sketch { sketch, .. } = kind else { return (changed, left) };
    for e in sketch.wire_point_exprs_mut() {
        if let Some(new) = rewritten(e) {
            *e = new;
            changed = true;
        }
    }
    let points = sketch.points.iter_mut().filter_map(|p| p.exprs.as_deref_mut()).flat_map(|e| [&mut e.x, &mut e.y]);
    let texts = sketch.links.iter_mut().filter_map(|l| match &mut l.source {
        solidcraft_sketch::LinkSource::Text { exprs, .. } => Some([&mut exprs.x, &mut exprs.y, &mut exprs.height, &mut exprs.letter_spacing]),
        _ => None,
    });
    for slot in points.chain(texts.flatten()) {
        if let Some(new) = slot.as_deref().and_then(&mut rewritten) {
            *slot = Some(new);
            changed = true;
        }
    }
    (changed, left)
}

/// [`keep_length_units`] for a feature that moves into another design. Its equation curves keep
/// their size too: each is marked with the unit its plain numbers were typed in
/// (`EquationCurve::units`), since a formula such as `h + x` cannot have the unit written into it.
/// Changing a design's own units leaves its curves unmarked: there a plain number follows the
/// unit (#9333). Returns the lengths that no unit could be written into.
pub(super) fn keep_foreign_units(kind: &mut FeatureKind, units: &str, values: &BTreeMap<String, solidcraft_doc::expr::Value>) -> Vec<String> {
    let (_, left) = keep_lengths(kind, units, values, true);
    if let FeatureKind::Sketch { sketch, .. } = kind {
        for equation in &mut sketch.equations {
            equation.units.get_or_insert_with(|| units.trim().to_string());
        }
    }
    left
}

/// Rename the parameters (`mapped`, old to new) a sketch's patterns and text words name: their
/// expressions are outside FeatureKind's numeric inputs, and a text word has a language of its own.
pub(super) fn clone_sketch_word_and_pattern_expressions(sketch: &mut solidcraft_sketch::Sketch, mapped: &BTreeMap<String, String>) {
    for pattern in &mut sketch.patterns {
        for e in pattern.count_expression.iter_mut().chain(pattern.expressions.values_mut()).chain(pattern.kind.row_expressions_mut()) {
            *e = solidcraft_doc::clone_expression(e, mapped);
        }
    }
    for e in sketch.text_word_exprs_mut() {
        *e = text_expression(e, mapped);
    }
}

fn text_expression(source: &str, mapped: &BTreeMap<String, String>) -> String {
    let mut result = source.to_string();
    let mut temporary = Vec::new();
    for (i, (old, new)) in mapped.iter().enumerate() {
        let mut token = format!("__paste_text_{i}");
        while source.contains(&token) || mapped.keys().chain(mapped.values()).any(|name| name == &token) {
            token.push('_');
        }
        result = solidcraft_doc::text_params::rename_reference(&result, old, &token);
        temporary.push((token, new));
    }
    for (token, new) in temporary {
        result = solidcraft_doc::text_params::rename_reference(&result, &token, new);
    }
    result
}

pub(super) fn paste(s: &mut Session, p: &Value) -> Result<Value> {
    let copy = s.foreign_copy.clone().ok_or_else(|| bad(CMD, "nothing was copied in another design"))?;
    if copy.features.is_empty() || copy.features.len() > 1000 {
        return Err(bad(CMD, "copy 1…1000 sketches before pasting into another design"));
    }
    let component = match p.get("component") {
        None => s.active_component,
        Some(v) => {
            let key = match v {
                Value::String(name) => name.clone(),
                Value::Number(n) => n.to_string(),
                _ => return Err(bad(CMD, "`component` must be a component id or name")),
            };
            s.doc.resolve_component(&key).map_err(|error| bad(CMD, error.to_string()))?.ok_or_else(|| bad(CMD, format!("no component `{key}`")))?
        }
    };
    let path = match p.get("component_path") {
        Some(v) => super::clipboard::component_path_form(v).ok_or_else(|| bad(CMD, "`component_path` must list 0..64 occurrence ids"))?,
        None if component == s.active_component => s.active_occurrence_path.clone().unwrap_or_else(|| s.doc.first_path(component)),
        None => super::component::placing::placement_of(s, &s.design_document(), component, None, "component_path", CMD)?.0,
    };
    // The target as the design places it, without an exploded view shown.
    let placed = s.design_document();
    let frame = placed.path_transform(component, &path).ok_or_else(|| bad(CMD, "that path is not a placement of the target"))?;
    let into_target = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(CMD, "the target's frame is not invertible"))?;
    drop(placed);
    let mut shift = solidcraft_doc::IDENTITY;
    if let Some(t) = p.get("translate") {
        let t = move3(t).ok_or_else(|| bad(CMD, "`translate` must be [x, y, z]"))?;
        shift[3] = [t.x, t.y, t.z, 1.];
    }
    let world_shift = solidcraft_doc::mat_mul(&frame, &solidcraft_doc::mat_mul(&shift, &into_target));
    let mut placed_source = (*copy.doc).clone();
    for occurrence in &mut placed_source.occurrences {
        if let Some(m) = copy.pending_moves.get(&occurrence.id) {
            occurrence.transform = *m;
        }
    }
    let selected: BTreeSet<_> = copy.features.iter().map(|f| f.id).collect();
    let mut transforms: BTreeMap<u64, Mat> = BTreeMap::new();
    for feature in &copy.features {
        let FeatureKind::Sketch { plane, sketch } = &feature.kind else {
            return Err(bad(CMD, "only sketch features can be pasted between designs; copy a component to include other feature history"));
        };
        independent_plane(plane, 0)?;
        let source_frame = placed_source
            .path_transform(feature.component, &placed_source.first_path(feature.component))
            .ok_or_else(|| bad(CMD, "the copied sketch's component placement is missing"))?;
        let transform = solidcraft_doc::mat_mul(&shift, &solidcraft_doc::mat_mul(&into_target, &source_frame));
        independent_links(sketch, &selected, !solidcraft_doc::is_identity(&transform))?;
        transforms.insert(feature.id, transform);
    }
    let mut scratch = s.scratch();
    let mut mapped = BTreeMap::new();
    let mut ids = BTreeMap::new();
    let mut names = BTreeMap::new();
    let mut made = Vec::new();
    for feature in &copy.features {
        // A name that would clash is taken too: a sketch's in any letter case.
        let taken = |name: &str| {
            scratch.doc.features.iter().any(|f| f.name == name) || [0, component].iter().any(|c| scratch.doc.name_clash(&feature.kind, name, *c))
        };
        let name = if taken(&feature.name) { solidcraft_doc::copy_name(&feature.name, taken) } else { feature.name.clone() };
        let id = scratch.doc_mut().add_feature(feature.kind.clone(), Some(&name))?;
        let mut taken: BTreeSet<_> = copy_parameter_names(&scratch.doc);
        let text_names: BTreeSet<_> = scratch.doc.text_params.iter().map(|p| p.name.clone()).collect();
        if let Some(added) = scratch.doc_mut().feature_mut(id) {
            added.continuous_pipe_seat = feature.continuous_pipe_seat;
            // A copied Tab and Slot keeps its original's plate face history (#26957).
            added.plate_face_history = feature.plate_face_history;
            // A copied Boundary Surface through a curve network names its face as its original does.
            added.network_face_history = feature.network_face_history;
            // A copied Import keeps its original's closed-surface-model reading (#35269).
            added.closed_surface_models = feature.closed_surface_models;
            // And its reading of units (#33773).
            added.complex_unit_factors = feature.complex_unit_factors;
            // A pasted cut or join chooses anew which piece keeps a body's name (#29302).
            added.name_kept_by = solidcraft_doc::records_kept_piece(added).then(Vec::new);
            for name in &mut added.param_names {
                if text_names.contains(name) {
                    *name = model_parameter_name(&mut taken)?;
                }
            }
        }
        if let Some(added) = scratch.doc.feature(id) {
            mapped.extend(feature.param_names.iter().cloned().zip(added.param_names.iter().cloned()));
        }
        ids.insert(feature.id, id);
        names.insert(feature.name.clone(), name.clone());
        made.push(Pasted { id, name: name.clone(), from: feature.name.clone() });
    }
    let mut independent = copy.features.clone();
    for feature in &mut independent {
        if let FeatureKind::Sketch { sketch, .. } = &mut feature.kind {
            sketch.wire_constraints.retain(|c| c.kind.model_plane().is_none());
        }
    }
    parameters(scratch.doc_mut(), &copy.doc, &independent, &mut mapped)?;
    let source_values = copy.doc.param_values().0;
    let mut notices = Vec::new();
    for original in &copy.features {
        let mut feature = original.clone();
        let transform = transforms.get(&original.id).ok_or_else(|| bad(CMD, "missing copied sketch transform"))?;
        freeze_bolt(&copy.doc, &mut feature);
        if copy.doc.units != s.doc.units {
            keep_foreign_units(&mut feature.kind, &copy.doc.units, &source_values);
        }
        if let FeatureKind::Sketch { plane, sketch } = &mut feature.kind {
            let source = |id| transforms.get(&id).copied().unwrap_or(solidcraft_doc::IDENTITY);
            // A copy in the root reads its sources live, like any root sketch.
            if component == 0 {
                // Every source is copied with it, so no link names a placement of the other design.
                solidcraft_doc::project::release_link_sketch_placements(sketch, transform, |_| true);
            } else {
                solidcraft_doc::project::reframe_link_sketch_placements(sketch, transform, source)?;
            }
            solidcraft_doc::reframe_plane_placements(plane, transform, source)?;
        }
        feature.remap_clone(&ids, &names, &BTreeMap::new(), &mapped, None)?;
        if let FeatureKind::Sketch { plane, sketch } = &mut feature.kind {
            let dropped = reframe_wires(sketch, scratch.doc_mut(), transform, &world_shift, HeldPlanes::new())?;
            let pasted = names.get(&original.name).unwrap_or(&original.name);
            notices.extend(dropped_notice(pasted, &original.name, &dropped));
            clone_sketch_word_and_pattern_expressions(sketch, &mapped);
            if !solidcraft_doc::is_identity(transform) {
                super::clipboard::explicit_planes(plane);
            }
        }
        feature.kind.transform_geometry(transform);
        let id = *ids.get(&original.id).ok_or_else(|| bad(CMD, "missing copied sketch id"))?;
        let added = scratch.doc_mut().feature_mut(id).ok_or_else(|| bad(CMD, "missing pasted sketch"))?;
        added.kind = feature.kind;
        added.component = component;
        added.suppressed = original.suppressed;
    }
    scratch.refresh();
    for id in ids.values() {
        if let Some(error) = scratch.model.result(*id).and_then(|r| r.error.as_ref()) {
            return Err(bad(CMD, format!("the pasted sketch did not rebuild: {error}")));
        }
    }
    scratch.selection = ids.values().map(|id| Sel::Feature { id: *id }).collect();
    s.accept_computed(scratch)?;
    serde_json::to_value(PasteResult { pasted: made, errors: Vec::new(), notices, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}

/// The model planes the constraints of a pasted 3D sketch stay held to, by constraint: the plane, and
/// how far the paste moves the wires from it along its normal.
pub(super) type HeldPlanes = BTreeMap<String, (solidcraft_sketch::ModelPlane, f64)>;

/// Move pasted 3D wires and their constraints in their own coordinate spaces. A constraint to a
/// model plane stays when `held` has its plane. Returns the ids of the constraints it dropped.
pub(super) fn reframe_wires(
    sketch: &mut solidcraft_sketch::Sketch,
    doc: &mut Document,
    transform: &Mat,
    world_shift: &Mat,
    mut held: HeldPlanes,
) -> Result<Vec<String>> {
    // 3D wires carry their own coordinate space, independently of the sketch plane.
    for wire in &mut sketch.wires {
        let matrix = if wire.space == solidcraft_sketch::WireSpace::Component { transform } else { world_shift };
        solidcraft_doc::map_wire(wire, matrix);
    }
    // Their 3D constraints go with them (#10608): a fixed point where its curve now is,
    // an axis the one the copy now runs along. One whose axis the paste turns away from
    // every axis goes, and a point placed by expressions that the paste moves keeps
    // where it lands, not its expressions (they would put it back).
    let component: std::collections::HashSet<String> =
        sketch.wires.iter().filter(|w| w.space == solidcraft_sketch::WireSpace::Component).map(|w| w.id.clone()).collect();
    let matrix = |wire: &str| if component.contains(wire) { transform } else { world_shift };
    // Distances from a plane the paste shifts along its normal: their parameter's new
    // expression, and On Plane constraints turned into such distances, which need one.
    let mut shifted: Vec<(String, String)> = Vec::new();
    let mut to_param: Vec<(String, String)> = Vec::new();
    let mut onto = |id: &str, matrix: &Mat, plane: &solidcraft_sketch::PlaneOf| match plane {
        solidcraft_sketch::PlaneOf::Origin(o) => onto_plane(matrix, *o).map(|(to, flip, shift)| (solidcraft_sketch::PlaneOf::from(to), flip, shift)),
        solidcraft_sketch::PlaneOf::Model(_) => held.remove(id).map(|(to, shift)| (solidcraft_sketch::PlaneOf::Model(Box::new(to)), false, shift)),
    };
    let before: Vec<String> = sketch.wire_constraints.iter().map(|c| c.id.clone()).collect();
    sketch.wire_constraints.retain_mut(|c| match &mut c.kind {
        solidcraft_sketch::WireConstraintKind::Fix { p, at, exprs } => {
            let m = matrix(&p.wire);
            *at = solidcraft_doc::apply_point(m, *at);
            if !solidcraft_doc::is_identity(m) {
                *exprs = None;
            }
            true
        }
        solidcraft_sketch::WireConstraintKind::AlongAxis { line, axis } => {
            match solidcraft_sketch::Axis::along(solidcraft_doc::apply_vector(matrix(line), axis.unit())) {
                Some(a) => {
                    *axis = a;
                    true
                }
                None => false,
            }
        }
        // A distance along an axis: along the axis it now runs on, from the side it did.
        solidcraft_sketch::WireConstraintKind::AxisDistance { a, axis, reversed, .. } => {
            let d = solidcraft_doc::apply_vector(matrix(&a.wire), axis.unit());
            match solidcraft_sketch::Axis::along(d) {
                Some(to) => {
                    *reversed ^= d.dot(to.unit()) < 0.0;
                    *axis = to;
                    true
                }
                None => false,
            }
        }
        // To an origin plane: the plane the paste turns it onto, the side it was on, and
        // the paste's shift along it (a point on the plane is then that far from it).
        // One the paste turns onto no origin plane goes. One held to a construction plane or a
        // face (#10616) stays when that plane is there for the copy (`held`): not in another design.
        solidcraft_sketch::WireConstraintKind::ParallelToPlane { line, plane }
        | solidcraft_sketch::WireConstraintKind::PerpendicularToPlane { line, plane } => match onto(&c.id, matrix(line), plane) {
            Some((to, _, _)) => {
                *plane = to;
                true
            }
            None => false,
        },
        solidcraft_sketch::WireConstraintKind::Symmetric { a, b, plane } => {
            // One of them may be a 2D point, which is no wire: the plane goes with the 3D one.
            let wire = if component.contains(&a.wire) { &a.wire } else { &b.wire };
            match onto(&c.id, matrix(wire), plane) {
                Some((to, _, shift)) if shift.abs() <= 1e-9 => {
                    *plane = to;
                    true
                }
                _ => false,
            }
        }
        solidcraft_sketch::WireConstraintKind::TangentToPlane { curve, plane, .. } => match onto(&c.id, matrix(curve), plane) {
            Some((to, _, shift)) if shift.abs() <= 1e-9 => {
                *plane = to;
                true
            }
            _ => false,
        },
        solidcraft_sketch::WireConstraintKind::PlaneAngle { line, plane, reversed, .. } => match onto(&c.id, matrix(line), plane) {
            Some((to, flip, _)) => {
                *plane = to;
                *reversed ^= flip;
                true
            }
            None => false,
        },
        solidcraft_sketch::WireConstraintKind::PlaneDistance { p, plane, reversed, value } => {
            match onto(&c.id, matrix(&p.wire), plane) {
                // Turned only: the value (and the parameter that drives it) stays, the side turns.
                Some((to, flip, shift)) if shift.abs() <= 1e-9 => {
                    (*plane, *reversed) = (to, *reversed ^ flip);
                    true
                }
                // Shifted: the signed distance along the new normal is the shift and the old
                // distance, on its side; the parameter says so, so a solve keeps it.
                Some((to, flip, shift)) => {
                    let side = if *reversed != flip { -1.0 } else { 1.0 };
                    let w = shift + side * *value;
                    (*plane, *reversed, *value) = (to, false, w);
                    if let Some(name) = &c.param {
                        shifted.push((name.clone(), format!("{} mm {} ({{old}})", shift, if side < 0.0 { "-" } else { "+" })));
                    }
                    true
                }
                None => false,
            }
        }
        solidcraft_sketch::WireConstraintKind::OnPlane { p, plane } => match onto(&c.id, matrix(&p.wire), plane) {
            Some((to, _, shift)) if shift.abs() <= 1e-9 => {
                *plane = to;
                true
            }
            Some((to, _, shift)) => {
                c.kind = solidcraft_sketch::WireConstraintKind::PlaneDistance { p: p.clone(), plane: to, reversed: false, value: shift };
                to_param.push((c.id.clone(), format!("{shift} mm")));
                true
            }
            None => false,
        },
        _ => true,
    });
    let kept: BTreeSet<&str> = sketch.wire_constraints.iter().map(|c| c.id.as_str()).collect();
    let dropped = before.into_iter().filter(|id| !kept.contains(id.as_str())).collect();
    for (name, expr) in shifted {
        if let Some(param) = doc.params.iter_mut().find(|p| p.name == name) {
            param.expr = expr.replace("{old}", &param.expr);
        }
    }
    for (id, expr) in to_param {
        let name = doc.new_model_param(&expr, "mm")?;
        if let Some(c) = sketch.wire_constraints.iter_mut().find(|c| c.id == id) {
            c.param = Some(name);
        }
    }
    Ok(dropped)
}

/// What a paste says of the 3D constraints of `sketch` that its copy `copy` does not have.
pub(super) fn dropped_notice(copy: &str, sketch: &str, dropped: &[String]) -> Option<String> {
    (!dropped.is_empty()).then(|| {
        let list = super::clipboard::short_list(dropped);
        format!("{copy} is without these 3D constraints of {sketch}, which can't hold where it was pasted: {list}")
    })
}

/// The origin plane `matrix` turns `plane` onto, whether it turns the normal round (the plane's
/// back side to its front), and how far the matrix shifts points along the new normal; `None`
/// when it turns it onto no origin plane.
fn onto_plane(matrix: &solidcraft_doc::Mat, plane: solidcraft_sketch::OriginPlane) -> Option<(solidcraft_sketch::OriginPlane, bool, f64)> {
    use solidcraft_sketch::{Axis, OriginPlane};
    let n = solidcraft_doc::apply_vector(matrix, plane.normal());
    let axis = Axis::along(n)?;
    let to = match axis {
        Axis::X => OriginPlane::Yz,
        Axis::Y => OriginPlane::Xz,
        Axis::Z => OriginPlane::Xy,
    };
    let shift = solidcraft_doc::apply_point(matrix, cad_values::Vec3::ZERO).dot(to.normal());
    Some((to, n.dot(to.normal()) < 0.0, shift))
}

#[cfg(test)]
mod namespace_tests {
    use super::*;

    /// A point placed by another one's coordinate reads no parameter of the other design: the sketch
    /// comes whole, and only the parameters its other expressions read come with it.
    #[test]
    fn a_points_coordinate_is_no_missing_parameter() {
        let mut s = crate::Session::default();
        let steps = [
            ("parameters.change", serde_json::json!({"name": "gap", "expression": "5 mm"})),
            ("sketch.create", serde_json::json!({"plane": "XY"})),
            ("sketch.point", serde_json::json!({"point": [3, 4]})),
            ("sketch.point", serde_json::json!({"point": ["p1.x + gap", "p1.y"]})),
        ];
        for (command, params) in steps {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        let mut target = Document::new("target");
        let mut mapped = BTreeMap::new();
        parameters(&mut target, &s.doc, &s.doc.features, &mut mapped).unwrap();
        assert_eq!(mapped.keys().collect::<Vec<_>>(), ["gap"]);
    }

    #[test]
    fn namespace_copy_maps_the_dependency_closure_without_shadowing_a_root() {
        let mut source = Document::new("source");
        source.create_parameter_group("servo", None, true).unwrap();
        source.set_param("servo.width", "5 mm", None, None).unwrap();
        source.set_param("servo.span", "2 * servo.width", None, None).unwrap();
        let kind = serde_json::from_value(serde_json::json!({
            "type":"box","length":"servo.span","width":"10 mm","height":"10 mm","corner":[0,0,0]
        }))
        .unwrap();
        source.add_feature(kind, Some("Box")).unwrap();
        let mut target = Document::new("target");
        target.create_parameter_group("servo_width", None, true).unwrap();
        target.create_parameter_group("servo", None, true).unwrap();
        target.create_parameter_group("d1", None, true).unwrap();
        let mut reserved = copy_parameter_names(&target);
        assert_eq!(free_parameter_name("servo", &mut reserved).unwrap(), "servo_2");
        assert_eq!(model_parameter_name(&mut reserved).unwrap(), "d2");
        let mut mapped = BTreeMap::new();
        parameters(&mut target, &source, &source.features, &mut mapped).unwrap();
        assert_eq!(mapped["servo.width"], "servo_width_2");
        assert_eq!(target.param("servo_span").unwrap().expr, "2 * servo_width_2");
        assert_eq!(target.param_values().0["servo_span"].v, 10.0);
        let reopened = Document::from_json(&target.to_json()).unwrap();
        assert!(reopened.load_warnings.is_empty(), "{:?}", reopened.load_warnings);
        assert_eq!(reopened.user_parameter_groups, target.user_parameter_groups);
        let key = format!("a.{}", "界".repeat(20));
        let mut taken = BTreeSet::from([key.replace('.', "_")]);
        let copy = free_parameter_name(&key, &mut taken).unwrap();
        assert!(copy.len() <= 64 && copy.ends_with("_2"));
    }
}
