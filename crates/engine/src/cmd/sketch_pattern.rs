//! Associative sketch patterns. Editing retains ids at surviving instance indices; a changed
//! seed list rebuilds every copy.

use solidcraft_sketch::{PatternDistance, SketchPattern, SketchPatternKind, SketchPatternRow};

use super::*;
use crate::cmd::{alignment_param, pattern_distance_param, pattern_length_param, pattern_spacing_list_param, reversed_param};
use crate::schema::sketch_modify::{LostWithCopy, PatternResult};

pub(super) fn run(s: &mut Session, p: &Value, circular: bool) -> Result<Value> {
    let cmd = if circular { "sketch.pattern.circular" } else { "sketch.pattern.rectangular" };
    let sketch_id = super::sketch_store::target(s, p, cmd).ok();
    // What was on copies that an edited pattern no longer makes.
    let mut lost = Vec::new();
    let paper = s.sheet_sketching();
    let (out, info) = edit(s, p, cmd, true, |sk, doc| {
        let typed = if circular || paper { p.clone() } else { lengths_with_units(sk, doc, p, cmd)? };
        let p = &typed;
        if sk.patterns.len() >= solidcraft_sketch::limits::max_constraints() {
            return Err(bad(cmd, "too many sketch patterns"));
        }
        let old_index = str_(p, "pattern").and_then(|id| sk.patterns.iter().position(|x| x.id == id));
        let edited = old_index.map(|_| sk.clone());
        let mut old = if let Some(id) = str_(p, "pattern") {
            if let Some(group) = sk.group_carrying_pattern(id) {
                return Err(bad(
                    cmd,
                    format!("`{id}` is part of group {}, which keeps its shape: open it with Edit Group Contents to change it", group.label()),
                ));
            }
            let i = sk.patterns.iter().position(|x| x.id == id).ok_or_else(|| bad(cmd, "unknown sketch pattern"))?;
            Some(sk.patterns.remove(i))
        } else {
            None
        };
        let mut params = p.clone();
        if let Some(old) = &old {
            if circular != matches!(old.kind, SketchPatternKind::Circular { .. }) {
                return Err(bad(cmd, "use the existing pattern's type"));
            }
            let defaults = match &old.kind {
                SketchPatternKind::Circular { center, count, angle, alignment, reversed } => {
                    json!({"entities":old.entities,"center":center,"count":old.count_expression.as_ref().map_or_else(|| json!(count), |e| json!(e)),"angle":angle,"alignment":alignment,"reversed":reversed})
                }
                SketchPatternKind::Rectangular {
                    dir,
                    dir2,
                    direction,
                    direction2,
                    count,
                    spacing,
                    count2,
                    spacing2,
                    alignment,
                    alignment2,
                    reversed,
                    reversed2,
                    row,
                    row2,
                } => {
                    json!({"entities":old.entities,"dir":dir,"dir2":dir2,"direction":direction,"direction2":direction2,"count":count,"spacing":spacing,"count2":count2,"spacing2":spacing2,"alignment":alignment,"alignment2":alignment2,"reversed":reversed,"reversed2":reversed2,
                        "distance1":row.distance.as_str(),"extent1":row.extent,"spacing_list1":row.spacing_list,"copy_at_end1":row.copy_at_end,
                        "distance2":row2.distance.as_str(),"extent2":row2.extent,"spacing_list2":row2.spacing_list,"copy_at_end2":row2.copy_at_end})
                }
            };
            if let (Some(params), Some(defaults)) = (params.as_object_mut(), defaults.as_object()) {
                for (key, value) in defaults {
                    params.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
        }
        let mut expressions = old.as_ref().map(|old| old.expressions.clone()).unwrap_or_default();
        for key in ["count", "count2", "spacing", "spacing2", "angle"] {
            if p.get(key).is_some() {
                expressions.remove(key);
            }
            if let Some(Value::String(e)) = p.get(key) {
                expressions.insert(key.into(), e.clone());
            }
        }
        // What each direction of a rectangular pattern is given (#23878). A count or spacing the
        // distance type works out is not read, and its expression not kept.
        let distances = if circular {
            [PatternDistance::default(); 2]
        } else {
            [pattern_distance_param(&params, "distance1", cmd)?, pattern_distance_param(&params, "distance2", cmd)?]
        };
        for (distance, count_key, spacing_key) in [(distances[0], "count", "spacing"), (distances[1], "count2", "spacing2")] {
            if !distance.uses_count() {
                expressions.remove(count_key);
            }
            if !distance.uses_spacing() {
                expressions.remove(spacing_key);
            }
        }
        // A value the edit gives is checked as one typed (#37974). One the pattern was saved with
        // stays as it is, given again or not, so its other values can still be edited (#38118).
        let saved = |key: &str| {
            let old = old.as_ref()?;
            old.expressions.get(key).or(old.count_expression.as_ref().filter(|_| key == "count")).map(String::as_str)
        };
        for (key, expression) in &expressions {
            if p.get(key).is_some() && saved(key) != Some(expression.as_str()) {
                crate::cmd::features::typed(expression).map_err(|e| bad(cmd, format!("`{key}`: {e}")))?;
            }
        }
        let rows = old.as_ref().and_then(|old| match &old.kind {
            SketchPatternKind::Rectangular { row, row2, .. } => Some([row, row2]),
            SketchPatternKind::Circular { .. } => None,
        });
        for (i, k) in ["1", "2"].into_iter().enumerate().filter(|_| !circular) {
            let row = rows.and_then(|rows| rows.get(i).copied());
            let (extent, list) = (format!("extent{k}"), format!("spacing_list{k}"));
            if let Some(given) = pattern_length_param(p, &extent, cmd)?
                && row.and_then(|row| row.extent.as_ref()) != Some(&given)
            {
                crate::cmd::features::typed(&given).map_err(|e| bad(cmd, format!("`{extent}`: {e}")))?;
            }
            for (j, given) in pattern_spacing_list_param(p, &list, cmd)?.iter().enumerate() {
                if row.and_then(|row| row.spacing_list.get(j)) != Some(given) {
                    crate::cmd::features::typed(given).map_err(|e| bad(cmd, format!("`{list}`: {e}")))?;
                }
            }
        }
        let _saved = crate::cmd::features::SavedValues::keep(doc, ["count", "count2", "spacing", "spacing2", "angle"].into_iter().filter_map(saved));
        for (key, expression) in &expressions {
            let kind = match key.as_str() {
                "count" | "count2" => solidcraft_doc::expr::Kind::Unitless,
                "angle" => solidcraft_doc::expr::Kind::Angle,
                _ => solidcraft_doc::expr::Kind::Length,
            };
            let value = crate::cmd::features::typed_value(doc, expression, kind).map_err(|e| bad(cmd, format!("`{key}`: {e}")))?;
            params[key] = json!(if key == "angle" { value.to_degrees() } else { value });
        }
        if !circular
            && distances[1].uses_spacing()
            && params.get("spacing2").is_none()
            && let Some(e) = expressions.get("spacing").cloned()
        {
            expressions.insert("spacing2".into(), e);
        }
        let (mut cs, mut ps, mut seed_groups) = pattern_entities(sk, &params, cmd)?;
        if let Some(open) = sk.open_group_now()
            && let Some((free, inside)) = sk.open_contents()
        {
            if let Some(gid) = seed_groups.first() {
                return Err(bad(
                    cmd,
                    format!("`{gid}` is outside group {}, which is open for editing its contents: close the group first", open.label()),
                ));
            }
            if let Some(id) = cs.iter().find(|&&c| !inside.get(c).copied().unwrap_or(false)).and_then(|&c| sk.curves.get(c)).map(|c| c.id.clone()) {
                return Err(bad(
                    cmd,
                    format!("`{id}` is outside group {}, which is open for editing its contents: close the group first", open.label()),
                ));
            }
            if let Some(id) = ps.iter().find(|&&q| !free.get(q).copied().unwrap_or(false)).and_then(|&q| sk.points.get(q)).map(|p| p.id.clone()) {
                return Err(bad(
                    cmd,
                    format!("`{id}` is outside group {}, which is open for editing its contents: close the group first", open.label()),
                ));
            }
        }
        // Any touched closed group is patterned whole (by its curves and axis), while members of
        // an open group are patterned individually inside that open group.
        for gid in sk.groups_touching(&cs, &ps) {
            if sk.groups.iter().any(|b| b.id == gid && !b.is_open()) && !seed_groups.contains(&gid) {
                seed_groups.push(gid);
            }
        }
        if !seed_groups.is_empty() {
            let mut axes: std::collections::HashSet<usize> = std::collections::HashSet::new();
            let mut group_pts: std::collections::HashSet<usize> = std::collections::HashSet::new();
            for gid in &seed_groups {
                if let Some(group) = sk.groups.iter().find(|b| b.id == *gid) {
                    if let Some(axis) = sk.curve_index(&group.axis) {
                        axes.insert(axis);
                        if let Some((o, x)) = sk.curves.get(axis).and_then(|c| c.kind.ends()) {
                            group_pts.insert(o);
                            group_pts.insert(x);
                        }
                    }
                    for cid in &group.curves {
                        if let Some(ci) = sk.curve_index(cid)
                            && !cs.contains(&ci)
                        {
                            cs.push(ci);
                        }
                    }
                    for (pid, _) in &group.points {
                        if let Some(pi) = sk.point_index(pid) {
                            group_pts.insert(pi);
                        }
                    }
                }
            }
            cs.retain(|c| !axes.contains(c));
            ps.retain(|q| !group_pts.contains(q));
        }
        // Canonicalize seed group order by their order in `sk.groups` so count-only edits compare
        // stably even if groups were originally picked in reverse order.
        if seed_groups.len() > 1 {
            let order: std::collections::HashMap<&str, usize> = sk.groups.iter().enumerate().map(|(i, b)| (b.id.as_str(), i)).collect();
            seed_groups.sort_by_key(|id| order.get(id.as_str()).copied().unwrap_or(usize::MAX));
            seed_groups.dedup();
        }
        cs.sort_unstable();
        cs.dedup();
        ps.sort_unstable();
        ps.dedup();
        let entity_ids: Vec<String> = cs
            .iter()
            .filter_map(|i| sk.curves.get(*i).map(|c| c.id.clone()))
            .chain(ps.iter().filter_map(|i| sk.points.get(*i).map(|p| p.id.clone())))
            .collect();
        if let Some(old) = &mut old {
            let same_groups = {
                let a: std::collections::BTreeSet<&str> = seed_groups.iter().map(String::as_str).collect();
                let b: std::collections::BTreeSet<&str> = old.groups.iter().map(String::as_str).collect();
                a == b
            };
            if entity_ids != old.entities || !same_groups {
                // A changed seed list (#10649) rebuilds every copy: the old copies go, and the
                // new ones get fresh ids. A copy cannot seed the pattern that makes it.
                let copy_axes: std::collections::HashSet<String> = old
                    .instances
                    .iter()
                    .flat_map(|inst| inst.groups.iter().map(|(_, c)| c))
                    .filter_map(|cg| sk.groups.iter().find(|b| b.id == *cg).map(|b| b.axis.clone()))
                    .collect();
                if old.instances.iter().any(|instance| {
                    entity_ids
                        .iter()
                        .any(|id| instance.curves.contains(id) || instance.points.iter().any(|(_, copy)| copy == id) || copy_axes.contains(id))
                        || seed_groups.iter().any(|gid| instance.groups.iter().any(|(_, copy)| copy == gid))
                }) {
                    return Err(bad(cmd, "a pattern cannot copy its own copies"));
                }
                for instance in &old.instances {
                    sk.retire_pattern_instance(old, instance);
                }
                old.instances.clear();
            }
            if old.instances.len() >= MAX_COPIES {
                return Err(bad(cmd, "too many stored pattern instances"));
            }
            if old.instances.iter().any(|instance| {
                instance.curves.iter().any(|id| sk.curve_index(id).is_none())
                    || instance.points.iter().any(|(p, q)| sk.resolve_point(p).is_none() || sk.resolve_point(q).is_none())
                    || instance.constraints.iter().any(|id| !sk.constraints.iter().any(|c| c.id == *id))
                    || instance.groups.iter().any(|(s, c)| !sk.groups.iter().any(|b| b.id == *s) || !sk.groups.iter().any(|b| b.id == *c))
            }) {
                return Err(bad(cmd, "the pattern has deleted geometry or relations; undo the deletion before editing it"));
            }
        }
        let count_expression = if circular {
            let expression =
                expressions.remove("count").or_else(|| old.as_ref().and_then(|p| p.count_expression.clone()).filter(|_| p.get("count").is_none()));
            if let Some(expression) = &expression {
                let value = crate::cmd::features::typed_value(doc, expression, solidcraft_doc::expr::Kind::Unitless)?;
                params["count"] = json!(SketchPattern::circular_quantity(value).map_err(|e| bad(cmd, format!("`count`: {e}")))?);
            }
            expression
        } else {
            None
        };
        let n = if distances[0].uses_count() { count(&params, "count", cmd)? } else { 1 };
        let (mut kind, follow_spacing, center) = if circular {
            let total = if params.get("angle").is_some() { num(&params, "angle").ok_or_else(|| bad(cmd, "`angle` must be finite"))? } else { 360.0 };
            if !(total.abs() > 1e-9 && total.abs() <= 360.0) {
                return Err(bad(cmd, "`angle` must be nonzero and at most 360 degrees"));
            }
            let center = match params.get("center") {
                Some(Value::String(id)) => sk.resolve_point(id).ok_or_else(|| bad(cmd, "unknown pattern center point"))?,
                Some(value) => {
                    let pos = vec2(value).ok_or_else(|| bad(cmd, "`center` must be [x,y] or a point ref"))?;
                    // A centre placed in empty space is a real point that can subsequently
                    // be made coincident with a circle centre or dimensioned.
                    sk.add_point(pos, None)?
                }
                None => return Err(bad(cmd, "missing `center`")),
            };
            let id = sk.points.get(center).ok_or_else(|| bad(cmd, "missing center point"))?.id.clone();
            let alignment = alignment_param(&params, "alignment", cmd)?;
            let reversed = reversed_param(&params, "reversed", cmd)?;
            (SketchPatternKind::Circular { center: id, count: n, angle: total, alignment, reversed }, false, Some(center))
        } else {
            let [distance, distance2] = distances;
            // A spacing the distance type works out stands at zero until the row is resolved below.
            let spacing = if distance.uses_spacing() { num(&params, "spacing").ok_or_else(|| bad(cmd, "`spacing` must be finite"))? } else { 0.0 };
            let count2 = if distance2.uses_count() && params.get("count2").is_some() { count(&params, "count2", cmd)? } else { 1 };
            let spacing2 = if !distance2.uses_spacing() {
                Some(0.0)
            } else if params.get("spacing2").is_some() {
                Some(num(&params, "spacing2").ok_or_else(|| bad(cmd, "`spacing2` must be finite"))?)
            } else if distance.uses_spacing() {
                Some(spacing)
            } else if distance2 == PatternDistance::CountSpacing {
                // As always, Spacing 2 left out is the first direction's: here what that comes to.
                None
            } else {
                return Err(bad(cmd, "`spacing2` must be finite"));
            };
            let row = Box::new(pattern_row_param(&params, cmd, "1", distance)?);
            let row2 = Box::new(pattern_row_param(&params, cmd, "2", distance2)?);
            let dir = match params.get("dir") {
                Some(value) => {
                    crate::params::direction2(value).and_then(Vec2::normalized).ok_or_else(|| bad(cmd, "`dir` must be a finite nonzero vector"))?
                }
                None => Vec2::X,
            };
            let dir2 = match params.get("dir2") {
                Some(value) if !value.is_null() => Some(
                    crate::params::direction2(value).and_then(Vec2::normalized).ok_or_else(|| bad(cmd, "`dir2` must be a finite nonzero vector"))?,
                ),
                _ => None,
            };
            let direction = direction_ref(sk, &params, "direction", cmd)?;
            let direction2 = direction_ref(sk, &params, "direction2", cmd)?;
            let alignment = alignment_param(&params, "alignment", cmd)?;
            let alignment2 = alignment_param(&params, "alignment2", cmd)?;
            let reversed = reversed_param(&params, "reversed", cmd)?;
            let reversed2 = reversed_param(&params, "reversed2", cmd)?;
            (
                SketchPatternKind::Rectangular {
                    dir,
                    dir2,
                    direction,
                    direction2,
                    count: n,
                    spacing,
                    count2,
                    spacing2: spacing2.unwrap_or(spacing),
                    alignment,
                    alignment2,
                    reversed,
                    reversed2,
                    row,
                    row2,
                },
                spacing2.is_none(),
                None,
            )
        };
        if let SketchPatternKind::Rectangular { row, row2, .. } = &kind
            && !(row.distance.is_default() && row2.distance.is_default())
        {
            // The parameters as the pattern's other expressions are read above.
            let vals = doc.param_values().0;
            solidcraft_doc::resolve_sketch_pattern_rows(&vals, &mut kind, &expressions).map_err(|e| bad(cmd, e.to_string()))?;
        }
        if let SketchPatternKind::Rectangular { count, count2, spacing, spacing2, .. } = &mut kind {
            if follow_spacing {
                *spacing2 = *spacing;
            }
            if count.checked_mul(*count2).is_none_or(|total| total > MAX_COPIES) {
                return Err(bad(cmd, "too many copies"));
            }
        }
        let id = match &old {
            Some(old) => old.id.clone(),
            None => sk.fresh("pat")?,
        };
        let center_id = center.and_then(|i| sk.points.get(i)).map(|p| p.id.clone());
        let reported_curve_count = entity_ids.iter().filter(|id| sk.curve_index(id).is_some()).count();
        // Removing old copies can retire an earlier pattern seeded by one, so the old index may be past the end.
        let index = old_index.unwrap_or(sk.patterns.len()).min(sk.patterns.len());
        let pattern = SketchPattern {
            id: id.clone(),
            entities: entity_ids,
            kind: kind.clone(),
            instances: old.map(|old| old.instances).unwrap_or_default(),
            expressions,
            count_expression,
            groups: seed_groups,
        };
        // Only a sketch a thin extrude follows has copies for it to follow, so only then are the
        // patterns as they were kept.
        let followed = sketch_id.filter(|id| {
            doc.features.iter().any(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::Extrude { sketch, thin: Some(_), .. } if sketch.0 == *id))
        });
        let before: Vec<SketchPattern> =
            if followed.is_some() { sk.patterns.iter().chain(std::iter::once(&pattern)).cloned().collect() } else { Vec::new() };
        sk.patterns.insert(index, pattern);
        sk.update_pattern(index, kind)?;
        if let Some(edited) = &edited {
            lost = sk.lost_with_pattern_copies(edited);
        }
        // A pattern that now makes more or fewer copies: a thin extrude that followed its copies
        // follows the ones it makes now, instead of failing on an unknown curve (#30887).
        if let Some(sketch_id) = followed {
            crate::follow_thin_copies(&mut doc.features, sketch_id, &before, sk);
        }
        // Retiring a copy group can prune an earlier chained pattern, shifting this pattern's index.
        let index = sk.patterns.iter().position(|pat| pat.id == id).ok_or_else(|| bad(cmd, "missing sketch pattern"))?;
        let dimensions = spacing_dimensions(sk, doc, index, p, cmd)?;
        let pattern = sk.patterns.get(index).ok_or_else(|| bad(cmd, "missing sketch pattern"))?;
        let curves: Vec<_> = pattern.instances.iter().flat_map(|instance| instance.curves.iter().take(reported_curve_count).cloned()).collect();
        let constraints: Vec<_> = pattern.instances.iter().flat_map(|i| i.constraints.iter().cloned()).collect();
        let groups: Vec<_> = pattern.instances.iter().flat_map(|i| i.groups.iter().map(|(_, c)| c.clone())).collect();
        Ok((id, center_id, curves, constraints, dimensions, groups))
    })?;
    let (pattern, center, curves, constraints, dimensions, groups) = out;
    s.doc_mut().prune_model_params();
    let lost_with_copies = lost.into_iter().map(|(constraint, kind)| LostWithCopy { sketch: None, constraint, kind: kind.to_string() }).collect();
    let param_warnings = Vec::new();
    reply(
        cmd,
        PatternResult { lost_with_copies, pattern, center, curves, constraints, dimensions, groups, sketch: info, created: None, param_warnings },
    )
}

/// `p` with the spacings and extents it gives as text written with the design's unit, as the pattern
/// keeps them. The rebuild, the spacing's dimension and an edit all read a bare number in mm, so in an
/// inch design `1/4` is kept as `(1/4) * 1 in` and `p + 1/8` as `p + 1/8 in` (#44106). A text the
/// edited pattern already has is left as it is: one saved without a unit stays in mm.
fn lengths_with_units(sk: &Sketch, doc: &solidcraft_doc::Document, p: &Value, cmd: &str) -> Result<Value> {
    use solidcraft_doc::expr;
    let unit = expr::length_unit_or_mm(&doc.units);
    if unit == "mm" {
        return Ok(p.clone());
    }
    let old = str_(p, "pattern").and_then(|id| sk.patterns.iter().find(|x| x.id == id));
    // The spacing's dimension holds its text, or else the pattern does.
    let spacing = |second: bool, key: &str| {
        let old = old?;
        let param = sk.constraints.iter().find_map(|c| match &c.kind {
            ConstraintKind::PatternSpacing { pattern, second: s, .. } if *pattern == old.id && *s == second => c.param.as_deref(),
            _ => None,
        });
        let in_mm = |name: &str| doc.param(name).filter(|p| expr::length_unit_or_mm(&p.unit) == "mm");
        param.and_then(in_mm).map(|p| p.expr.as_str()).or_else(|| old.expressions.get(key).map(String::as_str))
    };
    let rows = match old.map(|old| &old.kind) {
        Some(SketchPatternKind::Rectangular { row, row2, .. }) => [Some(row), Some(row2)],
        _ => [None, None],
    };
    let written = |key: &str, given: &Value, saved: Option<&str>| -> Result<Option<Value>> {
        let Some(text) = given.as_str().map(str::trim).filter(|text| !text.is_empty() && text.len() <= 4096) else { return Ok(None) };
        // What can't be read is reported where the value is used.
        if saved.is_some_and(|saved| saved.trim() == text)
            || crate::cmd::features::typed(text).is_err()
            || solidcraft_doc::Document::eval_as_features(&doc.evaluation_values(), text, expr::Kind::Length).is_err()
        {
            return Ok(None);
        }
        let (name, length) = expr::definition(text).map_or((None, text), |(name, rhs)| (Some(name), rhs));
        let kept = crate::section_attachment::kept_length(doc, length)
            .ok_or_else(|| bad(cmd, format!("`{key}`: write the unit of each length in `{length}`, as in `1 {unit}`")))?;
        Ok(Some(json!(match name {
            Some(name) => format!("{name} = {kept}"),
            None => kept,
        })))
    };
    let mut out = p.clone();
    for (second, key, k, row) in [(false, "spacing", "1", rows[0]), (true, "spacing2", "2", rows[1])] {
        // A spacing or a list the direction's distance type doesn't use is dropped, so it is not read.
        let given = format!("distance{k}");
        let distance =
            if p.get(&given).is_some() { pattern_distance_param(p, &given, cmd)? } else { row.map(|row| row.distance).unwrap_or_default() };
        if distance.uses_spacing()
            && let Some(given) = p.get(key)
            && let Some(text) = written(key, given, spacing(second, key))?
        {
            out[key] = text;
        }
        let (extent, list) = (format!("extent{k}"), format!("spacing_list{k}"));
        if let Some(given) = p.get(&extent)
            && let Some(text) = written(&extent, given, row.and_then(|row| row.extent.as_deref()))?
        {
            out[&extent] = text;
        }
        let gaps = p.get(&list).filter(|_| distance.uses_list()).and_then(Value::as_array);
        for (i, given) in gaps.into_iter().flatten().enumerate() {
            if let Some(text) = written(&list, given, row.and_then(|row| row.spacing_list.get(i)).map(String::as_str))? {
                out[&list][i] = text;
            }
        }
    }
    Ok(out)
}

/// Curves, points and closed sketch group ids named in `entities` for `sketch.pattern.*`.
fn pattern_entities(sk: &Sketch, p: &Value, cmd: &str) -> Result<(Vec<usize>, Vec<usize>, Vec<String>)> {
    let ids = string_list(cmd, p, "entities")?;
    if ids.is_empty() {
        return Err(bad(cmd, "`entities` must list sketch curves or points"));
    }
    let (mut cs, mut ps, mut groups) = (Vec::new(), Vec::new(), Vec::new());
    for id in &ids {
        if let Some(c) = sk.curve_index(id) {
            cs.push(c);
        } else if let Some(q) = sk.resolve_point(id) {
            ps.push(q);
        } else if let Some(group) = sk.groups.iter().find(|b| b.id == *id) {
            if group.is_open() {
                return Err(bad(cmd, format!("group {} is open for editing its contents: close it first", group.label())));
            }
            if !groups.contains(&group.id) {
                groups.push(group.id.clone());
            }
        } else {
            return Err(bad(cmd, format!("unknown sketch entity `{id}`")));
        }
    }
    Ok((cs, ps, groups))
}

/// One spacing dimension for each direction of a rectangular pattern set by count and spacing
/// with a copy along it, as `sketch.offset` makes one for its distance. Its parameter takes the
/// spacing's expression. A spacing the call gives changes a driving dimension's parameter. For a
/// driven one, only the spacing it has is taken. A direction that no longer steps loses its
/// dimension, and the pattern keeps a driving one's expression.
fn spacing_dimensions(sk: &mut Sketch, doc: &mut solidcraft_doc::Document, index: usize, p: &Value, cmd: &str) -> Result<Vec<String>> {
    let pattern = sk.patterns.get(index).cloned().ok_or_else(|| bad(cmd, "missing sketch pattern"))?;
    let SketchPatternKind::Rectangular { count, count2, spacing, spacing2, row, row2, .. } = &pattern.kind else {
        return Ok(Vec::new());
    };
    let mut every = Vec::new();
    let mut expressions = pattern.expressions.clone();
    for (second, n, value, row, key) in [(false, *count, *spacing, row, "spacing"), (true, *count2, *spacing2, row2, "spacing2")] {
        let existing = sk
            .constraints
            .iter()
            .find(|c| matches!(&c.kind, ConstraintKind::PatternSpacing { pattern: id, second: s, .. } if *id == pattern.id && *s == second))
            .cloned();
        if n < 2 || row.distance != PatternDistance::CountSpacing {
            if let Some(c) = existing {
                if let Some(param) = c.param.as_deref().and_then(|p| doc.param(p)) {
                    expressions.entry(key.to_string()).or_insert_with(|| param.expr.clone());
                }
                sk.constraints.retain(|k| k.id != c.id);
            }
            continue;
        }
        let expression = expressions.remove(key).unwrap_or_else(|| doc.design_length(value).1);
        match existing {
            None => {
                let param = doc.new_model_param(&expression, "mm").map_err(|e| bad(cmd, format!("{key}: {e}")))?;
                every.push(sk.add_constraint(ConstraintKind::PatternSpacing { pattern: pattern.id.clone(), second, value }, Some(param))?);
            }
            Some(c) => {
                if p.get(key).is_some() {
                    let Some(param) = c.param.as_deref() else {
                        // The pattern's window sends a driven spacing to the 6 places `design_length` keeps.
                        if c.kind.value().is_some_and(|set| (set - value).abs() <= 1e-6) {
                            every.push(c.id);
                            continue;
                        }
                        return Err(bad(cmd, format!("other constraints set the {key}: make {} driving to give it", c.id)));
                    };
                    doc.change_param(param, &expression, None, None).map_err(|e| bad(cmd, format!("{key}: {e}")))?;
                    if let Some(slot) = sk.constraints.iter_mut().find(|k| k.id == c.id) {
                        slot.kind.set_value(value);
                    }
                }
                every.push(c.id);
            }
        }
    }
    if let Some(slot) = sk.patterns.get_mut(index) {
        slot.expressions = expressions;
    }
    Ok(every)
}

/// Direction `k`'s row (`1` or `2`) as its distance type reads `extent<k>`, `spacing_list<k>` and
/// `copy_at_end<k>`. The extent is kept whatever the type, so switching back finds it; the list
/// and the copy at the end only where they are used, as a solid Rectangular Pattern keeps them.
fn pattern_row_param(p: &Value, cmd: &str, k: &str, distance: PatternDistance) -> Result<SketchPatternRow> {
    let key = |what: &str| format!("{what}{k}");
    let extent = pattern_length_param(p, &key("extent"), cmd)?;
    if distance.uses_extent() && extent.is_none() {
        return Err(bad(cmd, format!("missing `{}`", key("extent"))));
    }
    let spacing_list = pattern_spacing_list_param(p, &key("spacing_list"), cmd)?;
    if distance.uses_list() && spacing_list.is_empty() {
        return Err(bad(cmd, format!("`{}` must list at least one spacing", key("spacing_list"))));
    }
    let copy_at_end = reversed_param(p, &key("copy_at_end"), cmd)?;
    Ok(SketchPatternRow {
        distance,
        extent,
        spacing_list: if distance.uses_list() { spacing_list } else { Vec::new() },
        copy_at_end: copy_at_end && distance == PatternDistance::SpacingExtent,
        offsets: Vec::new(),
    })
}

fn count(p: &Value, k: &str, cmd: &str) -> Result<usize> {
    let n = num(p, k).ok_or_else(|| bad(cmd, format!("`{k}` must be a number or expression")))?;
    if !(1.0..=MAX_COPIES as f64).contains(&n) || n.fract() != 0.0 {
        return Err(bad(cmd, format!("`{k}` must be a positive integer from 1 to {MAX_COPIES}")));
    }
    Ok(n as usize)
}

fn direction_ref(sk: &Sketch, p: &Value, key: &str, cmd: &str) -> Result<Option<String>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if line_direction(sk, Some(id)).is_some() => Ok(Some(id.clone())),
        _ => Err(bad(cmd, format!("`{key}` must reference a nondegenerate sketch line"))),
    }
}

fn line_direction(sk: &Sketch, id: Option<&str>) -> Option<Vec2> {
    let Shape::Line { a, b } = sk.shape(sk.curve_index(id?)?)? else { return None };
    (b - a).normalized()
}
