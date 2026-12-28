//! Imported mesh bodies: parametric reconstruction, and a stack of sections sketched through
//! one.

use serde_json::{Value, json};
use solidcraft_doc::expr::Kind;
use solidcraft_doc::{FacePick, FeatureKind, MeshConvertMethod, ReliefMapping, ReliefMode};
use solidcraft_geom::PlaneGeom;

use super::{
    CommandSpec,
    features::{add_feature, check_expr},
    not_in_sketch,
};
use crate::schema::features::FeatureResult;
use crate::schema::mesh::{
    MeshConvertParams, MeshImageReliefParams, MeshReduceParams, MeshReduceResult, MeshSectionStackParams, MeshSectionStackResult, SkippedSection,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{
    EngineError, Result, Sel, Session,
    params::{bad, bool_, expr, str_},
};

const MESH_CONVERT_CONTRACT: TypedContract<MeshConvertParams> = TypedContract::new();
const MESH_REDUCE_CONTRACT: TypedContract<MeshReduceParams> = TypedContract::new();
const SECTION_STACK_CONTRACT: TypedContract<MeshSectionStackParams> = TypedContract::new();
const IMAGE_RELIEF_CONTRACT: TypedContract<MeshImageReliefParams> = TypedContract::new();

/// Why the section at the stack's end has no slab, in a reply's `skipped`: every stack that
/// reaches its end has it, so the window does not report it.
pub const SECTION_STACK_END: &str = "the stack's end: drawn, not extruded";

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("mesh.convert", "Convert Mesh", crate::checked!("mesh.convert", convert)).begins_edit()
        .icon("import")
        .contract(&MESH_CONVERT_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("body?: mesh body name (default: the selected mesh body); tolerance?: length expression (default 0.05 mm); method?: standard (default) or reconstruct (the mesh painted into faces, each fitted a plane, cylinder, cone, sphere or torus; others stay facets); repair?: bool (default false: repair the mesh first without moving it, filling holes over their own corners, putting doubled, flipped and stray facets right and leaving edges of more than two triangles with two; refused, naming the edges left, when it cannot close the mesh, before either method); replace_source?: bool (default true: the solid takes the mesh body's place and name; false keeps the mesh and adds the solid beside it as `<mesh> Solid`): rebuild a closed mesh as an editable solid — supported straight-extrusion parts and planar shoulders as planar and cylindrical faces, other closed meshes as the faceted solid their triangles describe — with a parametric timeline feature in the mesh body's owning component (the active component must be that component or an ancestor; otherwise activate the named component first); the active component is unchanged; for meshes over the conversion triangle limit, run Reduce Mesh (mesh.reduce) on the source and convert the reduced mesh; name?"),
    CommandSpec::new("mesh.reduce", "Reduce Mesh", crate::checked!("mesh.reduce", reduce))
        .icon("mesh_reduce")
        .contract(&MESH_REDUCE_CONTRACT)
        .output(output_schema_for::<MeshReduceResult>)
        .params("body?: mesh body name (default: selected body); exactly one of triangle_count: positive integer or percentage: retained percent strictly between 0 and 100; replace_source?: bool (default false); name?: feature name. Creates a separate mesh in the source component, preserving the original; with replace_source it takes the source body's place and name instead (its placement and component stay) and the source stays in the timeline only. Reports actual triangle count and warns when the target cannot be reached."),
    CommandSpec::new("mesh.image_relief", "Image Relief", crate::checked!("mesh.image_relief", image_relief)).begins_edit()
        .icon("image_relief")
        .enabled(not_in_sketch)
        .contract(&IMAGE_RELIEF_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .from_selection(super::model_selection::body_faces)
        .params("face: [x,y,z] on a face of a solid or on a mesh body (an earlier relief's too: the image lies on its triangles round the point, as projected), the image's centre; or a face name from model.faces; path: a PNG or JPEG file (kept in the design; at most 4096 × 4096 pixels), or image_from: an Image Relief feature whose image to take; sketch?, line?: a sketch and the id of a straight line in it that place the image, so it moves, turns and scales with the sketch (its middle, taken along the sketch's normal onto the face, is the centre, its length the width, and its start to its end the image's left to right; face still says which face); width?: length expr (default 30 mm; the image's height follows its shape; not used with line); angle?: angle expr (default 0, counter-clockwise seen from outside; with line, from the way the line runs); height?: length expr (default 1 mm: how far white stands from black); resolution?: length expr (default 0.4 mm: for mesh the longest triangle side where the image has a slope); mapping?: wrap (default: along the face, keeping lengths) or project (along the normal at the centre, on the side facing it); engrave?: bool (sink instead of raise); invert?: bool (dark is high); base?: length expr (default 0: moves the whole image first, its dark parts as well, out of the face or, below 0, into it; not with tile); blur?: length expr (default 0: the radius on the model the image is blurred by first); black?, white?: percent (default 0 and 100: the levels that count as black and white, those between spread evenly); threshold?: percent (instead of black and white: cuts the image in two there); tile?: bool (the image repeated over the whole face; on a whole cylinder with the image square to it, scaled a little so a whole number goes round); hide_body?: bool (hide a solid once its relief is made, so an engraved relief shows); body? (the face's body when the point alone does not say); name?; mode?: spline (default on a solid) or mesh (the only one on a mesh body). As a spline the solid itself is changed: the image's rectangle of a flat or cylindrical face is raised as one smooth face, and the body stays a solid that can be filleted, shelled and cut; the image is smoothed by at least resolution, which is then the smallest detail kept; refused, naming mesh, on any other face, where the image runs past the face, or where it has too much detail. hide_body, tile and mapping project on a curved face are for mesh. As a mesh, a solid gets a copy of it as a mesh body, \"<body> Relief\", in its component, and is kept; on a mesh body (a relief's own among them), changes that body, so reliefs on it stand in one body; refused when the relief would fold into itself (naming the height that fits) or need more than 1,000,000 triangles (on a mesh body, besides its own)"),
    CommandSpec::new("mesh.section_stack", "Section Stack", crate::checked!("mesh.section_stack", section_stack))
        .icon("fit_section")
        .enabled(not_in_sketch)
        .contract(&SECTION_STACK_CONTRACT)
        .output(output_schema_for::<MeshSectionStackResult>)
        .params("body?: mesh body name (default: the selected mesh body); plane: as sketch.create's plane; spacing: length expression (> 0); from?, to?: length expressions, distances along the plane's normal (default: the body's reach along it); max_sections?: 1…1000 (default 100); extrude?: bool (default false: extrude each section's material to the next plane, each slab a body of its own); name? (default \"Section\"): a sketch of fitted lines, arcs and circles on each plane that meets the mesh, in one timeline folder, as one undo step → sketches, planes, empty, slabs, bodies, skipped?, group"),
];

/// How far inside the body's reach along the normal the first and last planes stay: a plane
/// exactly on a flat end face cuts every triangle of that face, which has no section.
const STACK_EDGE: f64 = 1e-3;
/// A last plane this close to the end plane moves onto it, so the end isn't cut twice a hair
/// apart (also at most a tenth of the spacing).
const STACK_HAIR: f64 = 0.01;
/// A slab thinner than this at the end of the stack is not made.
const THINNEST_SLAB: f64 = 0.01;
/// Below this, two planes are the same plane.
const SAME: f64 = 1e-9;
/// Each section walks every triangle of the mesh (about 0.12 s per section for 100,000 triangles),
/// so the default keeps a stack on a large scan to seconds; up to [`MOST_SECTIONS`] on request.
const DEFAULT_MAX_SECTIONS: u32 = 100;
const MOST_SECTIONS: u32 = 1000;
const MAX_NAME: usize = 100;

use super::board_import::{design_mm, mm};

/// The planes' distances along the normal: `from` and `to` (either way round), each kept inside
/// `[reach[0] + STACK_EDGE, reach[1] - STACK_EDGE]`, then every `step` from the lower one, the
/// upper one always included. Each distance is `lo + k * step`, never a running sum. A last
/// multiple closer to the end than [`STACK_HAIR`] (or a tenth of the step) moves onto the end
/// instead of adding a plane a hair from it, and ends that close are one plane. More than `most`
/// planes is refused before any is made, naming the spacing that fits; so are ends wholly
/// outside the reach, which would cut none of the body.
#[cfg(test)]
pub(crate) fn stack_offsets(from: f64, to: f64, step: f64, reach: [f64; 2], most: usize) -> std::result::Result<Vec<f64>, String> {
    stack_offsets_shown(from, to, step, reach, most, &|v| format!("{} mm", mm(v)))
}

/// [`stack_offsets`], each length in a refusal written by `show` (a length in mm, with its unit).
fn stack_offsets_shown(
    from: f64,
    to: f64,
    step: f64,
    reach: [f64; 2],
    most: usize,
    show: &dyn Fn(f64) -> String,
) -> std::result::Result<Vec<f64>, String> {
    let [low, high] = reach;
    if ![from, to, step, low, high].iter().all(|v| v.is_finite()) {
        return Err("the stack's numbers must be finite".into());
    }
    if step <= 0.0 {
        return Err("`spacing` must be more than 0".into());
    }
    let (inner_low, inner_high) = (low + STACK_EDGE, high - STACK_EDGE);
    if inner_high < inner_low {
        return Err(format!("the body is only {} thick along the plane's normal: there is nothing to cut", show(high - low)));
    }
    if from.max(to) < low || from.min(to) > high {
        return Err(format!(
            "`from` and `to` ({} to {}) lie outside the mesh body, which reaches from {} to {} along the plane's normal",
            show(from.min(to)),
            show(from.max(to)),
            show(low),
            show(high)
        ));
    }
    let keep = |v: f64| v.max(inner_low).min(inner_high);
    let (lo, hi) = if from <= to { (keep(from), keep(to)) } else { (keep(to), keep(from)) };
    // Ends closer than the hair are one plane: two sections a hair apart only draw the same
    // sketch twice.
    if hi - lo <= SAME || hi - lo < STACK_HAIR.min(step / 10.0) {
        return Ok(vec![lo]);
    }
    let multiples = ((hi - lo) / step + SAME).floor();
    // The planes the multiples make, and the end plane after them (counted in floats first, so a
    // tiny spacing is refused before anything is allocated).
    let count = multiples + 2.0;
    let too_many = |n: f64| -> String {
        let fits = if most > 1 { ((hi - lo) / (most as f64 - 1.0) * 1000.0).ceil() / 1000.0 } else { f64::INFINITY };
        let advice = if fits.is_finite() {
            format!("a spacing of at least {} fits", show(fits))
        } else {
            "give `from` and `to` the same value for one section".to_string()
        };
        format!(
            "{} sections from {} to {} every {} are more than `max_sections` ({most}): {advice}",
            if n.is_finite() && n < 1e15 { format!("{n}") } else { "too many".to_string() },
            show(lo),
            show(hi),
            show(step)
        )
    };
    if !count.is_finite() || count - 1.0 > most as f64 {
        return Err(too_many(count - 1.0));
    }
    // At most `most + 1` here, so the cast is exact.
    let n = multiples as usize;
    let mut out: Vec<f64> = (0..=n).map(|k| lo + k as f64 * step).collect();
    let last = out.last().copied().unwrap_or(lo);
    let gap = hi - last;
    if gap > SAME {
        if out.len() > 1 && gap < STACK_HAIR.min(step / 10.0) {
            if let Some(l) = out.last_mut() {
                *l = hi;
            }
        } else {
            out.push(hi);
        }
    }
    if out.len() > most {
        return Err(too_many(out.len() as f64));
    }
    Ok(out)
}

/// How far each section is extruded to make the slabs, for planes at `ats` (ascending) every
/// `step`, the body ending at `far`: each slab runs to the next plane, the last one a full `step`
/// but never past `far`. When the next-to-last slab is under half a step (the end plane came a
/// hair after a multiple), it runs on through the last one's height and the end section is only
/// drawn (`None`); so is an end slab under [`THINNEST_SLAB`]. One plane makes no slab.
pub(crate) fn stack_extrudes(ats: &[f64], step: f64, far: f64) -> Vec<Option<f64>> {
    let n = ats.len();
    let mut out: Vec<Option<f64>> = vec![None; n];
    if n < 2 {
        return out;
    }
    for (slab, pair) in out.iter_mut().zip(ats.windows(2)) {
        if let [a, b] = pair {
            *slab = Some(b - a);
        }
    }
    let last_at = ats.last().copied().unwrap_or(far);
    let mut last = Some((far - last_at).min(step).max(0.0));
    if n > 2
        && let (Some(Some(before)), Some(end)) = (out.get(n - 2).copied(), last)
        && before < 0.5 * step
    {
        if let Some(slot) = out.get_mut(n - 2) {
            *slot = Some(before + end);
        }
        last = None;
    }
    if last.is_some_and(|d| d < THINNEST_SLAB) {
        last = None;
    }
    if let Some(slot) = out.last_mut() {
        *slot = last;
    }
    out
}

/// The outer curve ids of a sketch's material profiles, by the rule an extrude takes when it is
/// given none ([`solidcraft_doc::material_profiles`]). Read from the sketch, not the model: the
/// model is evaluated once the whole stack is made. A section's fitted outlines never cross, so it
/// has no enclosed gaps.
fn material_outlines(profiles: &[solidcraft_sketch::Profile]) -> Vec<Vec<String>> {
    solidcraft_doc::material_profiles(profiles, &[]).into_iter().map(|p| p.outer_curves.clone()).collect()
}

/// A length key: `None` when absent, else its value in mm, refused when it doesn't evaluate as a
/// finite length.
fn length(s: &Session, p: &Value, k: &str, cmd: &str) -> Result<Option<f64>> {
    let Some(e) = expr(p, k) else {
        return match p.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => Err(bad(cmd, format!("`{k}` must be a length: a number or an expression such as \"2 mm\""))),
        };
    };
    let v = crate::cmd::features::typed_value(&s.doc, &e, Kind::Length).map_err(|err| bad(cmd, format!("{k}: {err}")))?;
    if v.is_finite() { Ok(Some(v)) } else { Err(bad(cmd, format!("`{k}` must be a finite length"))) }
}

fn section_stack(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mesh.section_stack";
    let state = s.model.state();
    let given = target(s, p, cmd)?;
    let body = s.own_body_name(&given).ok_or_else(|| bad(cmd, format!("no body `{given}`")))?;
    let source = state.body(&body).ok_or_else(|| bad(cmd, format!("no body `{given}`")))?;
    if !source.body.is_mesh() {
        return Err(bad(cmd, format!("`{given}` is {}, not a mesh body", kind_of(source))));
    }
    // The sketches go into the active component. A body of that component is measured where it
    // is defined; with the design's top level active, a body of a component inside it (where
    // Insert Mesh puts a scan) is measured where it is placed, the frame the top level's sketches
    // are in, as Fit Curves reads it.
    let owner = s.doc.model_body_component(source);
    let at_top = s.active_component == 0 && s.active_occurrence_path.is_none();
    let measured: solidcraft_kernel::Body = if owner == s.active_component {
        source.body.clone()
    } else if at_top && s.doc.component_within(owner, s.active_component) {
        let world = s.world_state()?;
        let placed: Vec<&solidcraft_doc::ModelBody> =
            world.bodies.iter().filter(|b| s.own_body_name(&b.name).as_deref() == Some(body.as_str())).collect();
        match placed.as_slice() {
            [one] => one.body.clone(),
            _ => {
                let name = s.doc.components.iter().find(|c| c.id == owner).map(|c| c.name.as_str()).unwrap_or("its component");
                return Err(bad(cmd, format!("the mesh body is placed {} times: activate component '{name}' to cut it there", placed.len())));
            }
        }
    } else {
        let name = s.doc.components.iter().find(|c| c.id == owner).map(|c| c.name.as_str()).unwrap_or(s.doc.name.as_str());
        return Err(bad(
            cmd,
            format!("activate component '{name}' (or the design's top level) first: the sections are sketched in the active component"),
        ));
    };
    let bounds = measured.exact_bounds().map_err(|e| bad(cmd, format!("the mesh body's size: {e}")))?;
    let plane_value = match p.get("plane") {
        None | Some(Value::Null) => return Err(bad(cmd, "`plane` is required: the first plane of the stack, as sketch.create takes it")),
        Some(v) => v.clone(),
    };
    let spacing = length(s, p, "spacing", cmd)?.ok_or_else(|| bad(cmd, "`spacing` is required: the distance between sections"))?;
    if spacing <= 0.0 {
        return Err(bad(cmd, "`spacing` must be more than 0"));
    }
    let most = match p.get("max_sections") {
        None | Some(Value::Null) => DEFAULT_MAX_SECTIONS,
        Some(v) => match v.as_u64() {
            Some(n) if (1..=u64::from(MOST_SECTIONS)).contains(&n) => n as u32,
            _ => return Err(bad(cmd, format!("`max_sections` must be a whole number from 1 to {MOST_SECTIONS}"))),
        },
    };
    let extrude = match p.get("extrude") {
        None | Some(Value::Null) => false,
        Some(_) => bool_(p, "extrude").ok_or_else(|| bad(cmd, "`extrude` must be true or false"))?,
    };
    let name = match p.get("name") {
        None | Some(Value::Null) => "Section".to_string(),
        Some(Value::String(n)) if !n.trim().is_empty() && n.trim().chars().count() <= MAX_NAME => n.trim().to_string(),
        Some(_) => return Err(bad(cmd, format!("`name` must be 1…{MAX_NAME} characters"))),
    };
    // The first plane, as the sketches will have it, and the body's reach along its normal.
    let base = super::sketch::plane_ref(s, &json!({ "plane": plane_value }), cmd)?;
    let vals = s.doc.evaluation_values();
    let plane = s.doc.resolve_plane_in(&vals, &base, 0, s.active_component, Some(state.as_ref())).map_err(|e| bad(cmd, e.to_string()))?;
    let v3 = |v: cad_values::Vec3| [v.x, v.y, v.z];
    let reach = solidcraft_kernel::affine::span_along(v3(bounds.min), v3(bounds.max), v3(plane.origin), v3(plane.normal()))
        .map_err(|_| bad(cmd, "the mesh body's reach along the plane's normal is not a finite length"))?;
    let from = length(s, p, "from", cmd)?.unwrap_or(reach[0]);
    let to = length(s, p, "to", cmd)?.unwrap_or(reach[1]);
    let offsets = stack_offsets_shown(from, to, spacing, reach, most as usize, &|v| design_mm(&s.doc, v)).map_err(|why| bad(cmd, why))?;
    let n = offsets.len();
    // Each triangle's span along the normal. A plane crosses the mesh where a triangle has
    // corners both sides of it, and meets it where triangles touch it from both sides (a plane
    // on a ring of vertices, or on a shoulder's face). The body's box reaches further than the
    // mesh along a slanted normal, and a mesh of separate pieces has gaps between them.
    let normal = plane.normal();
    let (positions, triangles) = measured.triangle_mesh().ok_or_else(|| bad(cmd, "select a mesh body"))?;
    let height = |k: u32| {
        positions.get(k as usize).map(|q| (q.x - plane.origin.x) * normal.x + (q.y - plane.origin.y) * normal.y + (q.z - plane.origin.z) * normal.z)
    };
    let spans: Vec<(f64, f64)> = triangles
        .iter()
        .filter_map(|t| {
            let (a, b, c) = (height(t[0])?, height(t[1])?, height(t[2])?);
            Some((a.min(b).min(c), a.max(b).max(c)))
        })
        .collect();
    let hair = (reach[1] - reach[0]).abs().max(1.0) * SAME;
    let crosses = |at: f64| spans.iter().any(|(lo, hi)| *lo < at - hair && *hi > at + hair);
    let meets = |at: f64| {
        spans.iter().any(|(lo, hi)| *lo <= at + hair && *hi > at + hair) && spans.iter().any(|(lo, hi)| *hi >= at - hair && *lo < at - hair)
    };
    // The sketches' names, the first of `name`, `name 2`, `name 3`… none of whose names is taken
    // (a second stack of the same planes).
    let label = |prefix: &str, i: usize, at: f64| format!("{prefix} {} of {n} ({} mm)", i + 1, mm(at));
    let taken = |prefix: &str| offsets.iter().enumerate().any(|(i, at)| s.doc.features.iter().any(|f| f.name == label(prefix, i, *at)));
    let prefix = std::iter::once(name.clone())
        .chain((2..=MOST_SECTIONS as usize).map(|k| format!("{name} {k}")))
        .find(|p| !taken(p))
        .ok_or_else(|| bad(cmd, format!("every name from `{name}` to `{name} {MOST_SECTIONS}` is taken: give the stack another `name`")))?;

    // The sketches made, with the index of their plane.
    let mut made: Vec<(u64, usize)> = Vec::new();
    let mut empty = 0usize;
    for (i, at) in offsets.iter().enumerate() {
        if !meets(*at) {
            empty += 1;
            continue;
        }
        let sketch_name = label(&prefix, i, *at);
        let created =
            run(s, "sketch.create", &json!({"plane": plane_value, "offset": format!("{at} mm"), "project_edges": false, "name": sketch_name}))?;
        let sketch = created.get("sketch").and_then(Value::as_u64).ok_or_else(|| EngineError::Other("a section's sketch was not made".into()))?;
        let fitted = match run(s, "sketch.fit_curves_to_section", &json!({ "body": body })) {
            Ok(r) => r.get("curves").and_then(Value::as_array).is_some_and(|c| !c.is_empty()),
            // No triangle crosses this plane: it only touches the mesh where two pieces meet,
            // which may have no section.
            Err(_) if !crosses(*at) => false,
            Err(e) => return Err(e),
        };
        run(s, "sketch.finish", &json!({}))?;
        if fitted {
            made.push((sketch, i));
        } else {
            // The plane only touched the mesh: no sketch for it.
            run(s, "timeline.delete", &json!({ "feature": sketch }))?;
            empty += 1;
        }
    }
    if made.is_empty() {
        return Err(bad(cmd, format!("none of the {n} planes meets the mesh body `{body}`: check `plane`, `from` and `to`")));
    }

    let mut slabs = Vec::new();
    let mut bodies: Vec<String> = Vec::new();
    let mut skipped = Vec::new();
    if extrude {
        // Every plane's slab, empty planes included: a section's slab runs to the next plane,
        // whether or not that plane met the mesh, never on through the gap after it.
        let heights = stack_extrudes(&offsets, spacing, reach[1] - STACK_EDGE);
        // A plane that missed the mesh ends the slab below it, even where a thin last slab
        // would otherwise run on through it.
        let met: std::collections::BTreeSet<usize> = made.iter().map(|(_, i)| *i).collect();
        // Slab bodies are named `<body> slab N`, N the first number no body has yet (a second
        // stack on the same mesh carries on from the first).
        let mut taken: std::collections::BTreeSet<String> = state.bodies.iter().map(|b| b.name.clone()).collect();
        let mut number = 0usize;
        for (sketch, i) in &made {
            let Some(mut height) = heights.get(*i).copied().flatten() else {
                skipped.push(SkippedSection { sketch: *sketch, reason: SECTION_STACK_END.into() });
                continue;
            };
            if let (Some(at), Some(next)) = (offsets.get(*i), offsets.get(i + 1))
                && !met.contains(&(i + 1))
            {
                height = height.min(next - at);
            }
            // Read from the sketch itself: the model is evaluated once the whole stack is made.
            let outlines =
                super::sketch_store::read(&s.doc, *sketch).map(|sk| material_outlines(&solidcraft_sketch::find_profiles(sk))).unwrap_or_default();
            if outlines.is_empty() {
                skipped.push(SkippedSection { sketch: *sketch, reason: "no closed outline to extrude".into() });
                continue;
            }
            let profiles: Vec<Value> = outlines.iter().map(|ids| json!({ "curves": ids })).collect();
            let mut call = json!({"sketch": sketch, "profiles": profiles, "distance": format!("{height} mm")});
            // Each slab is a body of its own. Neighbouring slabs meet on faces whose outlines,
            // fitted section by section, differ by a hair: joining them asks the boolean to
            // merge nearly coincident faces, which fails on ordinary parts.
            call["operation"] = json!("new");
            let slab_name = loop {
                number += 1;
                let name = format!("{body} slab {number}");
                if !taken.contains(&name) {
                    break name;
                }
            };
            taken.insert(slab_name.clone());
            call["body_name"] = json!(slab_name);
            // A slab that cannot be built (a scan's outline crossing itself) is left out, with
            // why: the other sections and slabs stand.
            let (doc, model) = (s.doc.clone(), s.model.clone());
            let r = match run(s, "solid.extrude", &call) {
                Ok(r) => r,
                Err(e) => {
                    (s.doc, s.model) = (doc, model);
                    skipped.push(SkippedSection { sketch: *sketch, reason: format!("its slab could not be built: {e}") });
                    continue;
                }
            };
            for b in r.get("created_bodies").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                bodies.push(b.to_string());
            }
            if let Some(f) = r.get("feature").and_then(Value::as_u64) {
                slabs.push(f);
            }
        }
    }

    let mut features: Vec<u64> = made.iter().map(|(id, _)| *id).collect();
    features.extend(slabs.iter().copied());
    features.sort_unstable();
    let folder_name: String = format!("{prefix} stack ({body})").chars().take(128).collect();
    let grouped = run(s, "timeline.group", &json!({"name": folder_name, "features": features}))?;
    let reply = MeshSectionStackResult {
        sketches: made.iter().map(|(id, _)| *id).collect(),
        planes: n,
        empty,
        slabs,
        bodies,
        skipped,
        group: grouped.get("group").and_then(Value::as_u64),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// Another command, run inside this one (one undo step for the whole stack).
fn run(s: &mut Session, id: &str, p: &Value) -> Result<Value> {
    super::find_command(id).ok_or_else(|| EngineError::Other(format!("`{id}` is missing")))?.run_nested(s, p)
}

/// What a body that is not a mesh is, for a refusal that names it (#34127). A surface by what
/// made it counts as one also where its shells close (a full turn of a closed profile).
fn kind_of(body: &solidcraft_doc::ModelBody) -> &'static str {
    if body.is_surface() { "a surface body" } else { "a solid body" }
}

/// The mesh body to convert: `body`, else the one selected body.
fn target(s: &Session, p: &Value, cmd: &str) -> Result<String> {
    if let Some(name) = str_(p, "body").filter(|b| !b.trim().is_empty()) {
        return Ok(name.to_owned());
    }
    let selected: Vec<String> = s.selected_items()?.into_iter().filter_map(|x| if let Sel::Body { name } = x { Some(name) } else { None }).collect();
    match selected.as_slice() {
        [name] => Ok(name.clone()),
        [] => Err(bad(cmd, "select a mesh body")),
        _ => Err(bad(cmd, "select one mesh body")),
    }
}

/// Create the conversion feature in its owning component and restore the original authoring context.
fn convert(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mesh.convert";
    let state = s.model.state();
    let given = target(s, p, cmd)?;
    // The selection and the Browser name a body of a further placement as the world shows it
    // (`Mesh (Scan:2)`): that name means the body it shows, which the conversion edits in its
    // component, as `appearance.assign` reads it (#9740).
    let body = s.own_body_name(&given).ok_or_else(|| bad(cmd, format!("no body `{given}`")))?;
    let source = state.body(&body).ok_or_else(|| bad(cmd, format!("no body `{given}`")))?;
    // A body that is not a mesh is named with what it is: a converted body keeps the mesh
    // body's name, so converting it again must not read as if the selection was not taken (#34127).
    if !source.body.is_mesh() {
        return Err(bad(cmd, format!("`{given}` is already {}: there is nothing to convert", kind_of(source))));
    }
    let owner = s.doc.model_body_component(source);
    if !s.doc.component_within(owner, s.active_component) {
        let name = s.doc.components.iter().find(|c| c.id == owner).map(|c| c.name.as_str()).unwrap_or(s.doc.name.as_str());
        return Err(bad(cmd, format!("activate component '{name}' first")));
    }
    let tolerance = expr(p, "tolerance").unwrap_or_else(|| "0.05 mm".into());
    check_expr(s, &tolerance, Kind::Length, cmd, "tolerance")?;
    let method = match p.get("method") {
        None | Some(Value::Null) => MeshConvertMethod::Standard,
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| bad(cmd, "`method` must be standard or reconstruct"))?,
    };
    // Conversion edits the component definition, independent of its occurrence placement.
    let active_component = std::mem::replace(&mut s.active_component, owner);
    let active_occurrence_path = s.active_occurrence_path.take();
    let repair = bool_(p, "repair").unwrap_or(false);
    let keep_mesh = !bool_(p, "replace_source").unwrap_or(true);
    let result = add_feature(
        s,
        p,
        FeatureKind::MeshConvert { body: body.into(), tolerance, method, repair, keep_mesh, named_by_inputs: true, parts_apart: false },
    );
    s.active_component = active_component;
    s.active_occurrence_path = active_occurrence_path;
    result
}

fn reduce(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mesh.reduce";
    let given = target(s, p, cmd)?;
    let body = s.own_body_name(&given).ok_or_else(|| bad(cmd, format!("no body `{given}`")))?;
    let state = s.model.state();
    let source = state.body(&body).ok_or_else(|| bad(cmd, format!("no body `{given}`")))?;
    let original = source.body.triangle_mesh().ok_or_else(|| bad(cmd, format!("`{given}` is {}, not a mesh body", kind_of(source))))?.1.len();
    let owner = s.doc.model_body_component(source);
    if !s.doc.component_within(owner, s.active_component) {
        let name = s.doc.components.iter().find(|c| c.id == owner).map(|c| c.name.as_str()).unwrap_or(s.doc.name.as_str());
        return Err(bad(cmd, format!("activate component '{name}' first")));
    }
    let count_value = p.get("triangle_count").filter(|v| !v.is_null());
    let percent_value = p.get("percentage").filter(|v| !v.is_null());
    let (triangle_count, percentage, target) = match (count_value, percent_value) {
        (Some(value), None) => {
            let count = value
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or_else(|| bad(cmd, "triangle_count must be a positive integer"))?;
            (Some(count), None, count)
        }
        (None, Some(value)) => {
            let percent = value
                .as_f64()
                .filter(|n| n.is_finite() && *n > 0.0 && *n < 100.0)
                .ok_or_else(|| bad(cmd, "percentage must be finite and strictly between 0 and 100"))?;
            (None, Some(percent), ((original as f64 * percent / 100.0).floor() as usize).max(1))
        }
        _ => return Err(bad(cmd, "specify exactly one of triangle_count or percentage")),
    };
    if target >= original {
        return Err(bad(cmd, format!("target {target} must be less than the original {original} triangles")));
    }
    let active_component = std::mem::replace(&mut s.active_component, owner);
    let active_occurrence_path = s.active_occurrence_path.take();
    let replace_source = bool_(p, "replace_source").unwrap_or(false);
    let result = add_feature(s, p, FeatureKind::MeshReduce { body: body.clone().into(), triangle_count, percentage, replace_source });
    s.active_component = active_component;
    s.active_occurrence_path = active_occurrence_path;
    let mut result = result?;
    // A reduction that replaces its source keeps the source's name and creates no body.
    let name = if replace_source {
        body.as_str()
    } else {
        result["created_bodies"]
            .as_array()
            .and_then(|names| names.first())
            .and_then(Value::as_str)
            .ok_or_else(|| bad(cmd, "reduction did not create a body"))?
    };
    let achieved = s
        .model
        .state()
        .body(name)
        .and_then(|b| b.body.triangle_mesh())
        .map(|(_, t)| t.len())
        .ok_or_else(|| bad(cmd, "reduction did not create a mesh"))?;
    result["original_triangles"] = original.into();
    result["target_triangles"] = target.into();
    result["achieved_triangles"] = achieved.into();
    Ok(result)
}

/// `mesh.image_relief` (#26741): a grayscale image raised from (or sunk into) one face of a solid,
/// as one smooth spline face of the solid itself, or as a copy of it as a mesh body in its own
/// component; or from a mesh body's triangles round a point, changing that body.
fn image_relief(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mesh.image_relief";
    let raw = p.get("face").ok_or_else(|| bad(cmd, "`face` must be a point [x, y, z] on the face or a face name"))?;
    let face = super::face::face_ref(s, raw, str_(p, "body"), cmd)?;
    let picked = super::face::faces_body(s, p, std::slice::from_ref(raw), &[face]);
    let body = match picked.body.clone() {
        Some(name) => name,
        None => {
            let mut on = super::face::bodies_on_boundary(&s.model.state(), face);
            match on.len() {
                1 => on.remove(0),
                0 => return Err(bad(cmd, "the face point is not on a body; pick a face of a solid or a mesh body")),
                _ => return Err(bad(cmd, format!("the face point is on {}; give `body`", on.join(", ")))),
            }
        }
    };
    let body = s.own_body_name(&body).ok_or_else(|| bad(cmd, format!("no body `{body}`")))?;
    let state = s.model.state();
    let source = state.body(&body).ok_or_else(|| bad(cmd, format!("no body `{body}`")))?;
    let owner = s.doc.model_body_component(source);
    if !s.doc.component_within(owner, s.active_component) {
        let name = s.doc.components.iter().find(|c| c.id == owner).map(|c| c.name.as_str()).unwrap_or(s.doc.name.as_str());
        return Err(bad(cmd, format!("activate component '{name}' first")));
    }
    // A face given by its name says no place on it: the image's centre goes to its middle.
    let named = matches!(super::face::face_ref_form(raw), Ok(super::face::FaceRefForm::Name(_)));
    let face = named
        .then(|| source.body.face_at_point(face).ok().flatten())
        .flatten()
        .and_then(|index| solidcraft_doc::face_anchor::face_middle(source, index))
        .unwrap_or(face);
    let image = relief_image(s, p, cmd)?;
    let along = relief_line(s, p, cmd)?;
    let length = |key: &str, default: &str| -> Result<solidcraft_doc::expr::Expr> {
        let e = expr(p, key).unwrap_or_else(|| default.into());
        check_expr(s, &e, Kind::Length, cmd, key)?;
        Ok(e)
    };
    let (width, height, resolution) = (length("width", "30 mm")?, length("height", "1 mm")?, length("resolution", "0.4 mm")?);
    let angle = expr(p, "angle").unwrap_or_else(|| "0 deg".into());
    check_expr(s, &angle, Kind::Angle, cmd, "angle")?;
    // On a mesh body the image's centre is the point of its triangles nearest the one given, and
    // is kept as that, with the way the image faces there: a later change of the body finds it
    // again by them.
    let (face, facing) = if source.body.is_mesh() {
        let mapping = solidcraft_doc::image_relief::Mapping::Wrap;
        let wide = s.doc.eval(&width, Kind::Length).unwrap_or(0.0);
        crate::kernel::guard("image relief centre", || {
            Ok(solidcraft_doc::image_relief::image_frame(&source.body, 0, face, 0.0, mapping, wide, None).ok())
        })
        .ok()
        .flatten()
        .map_or((face, None), |f| (f.centre, Some(solidcraft_doc::Dir(f.normal))))
    } else {
        (face, None)
    };
    // What reads the image otherwise or moves all of it, left out where it changes nothing.
    let optional = |key: &str, kind: Kind, nothing: f64| -> Result<Option<solidcraft_doc::expr::Expr>> {
        let Some(e) = expr(p, key) else { return Ok(None) };
        check_expr(s, &e, kind, cmd, key)?;
        let same = solidcraft_doc::expr::is_literal(&e) && s.doc.eval(&e, kind).is_ok_and(|v| v == nothing);
        Ok((!same).then_some(e))
    };
    let (base, blur) = (optional("base", Kind::Length, 0.0)?, optional("blur", Kind::Length, 0.0)?);
    let (black, white) = (optional("black", Kind::Unitless, 0.0)?, optional("white", Kind::Unitless, 100.0)?);
    let threshold = optional("threshold", Kind::Unitless, f64::NAN)?;
    if threshold.is_some() && (black.is_some() || white.is_some()) {
        return Err(bad(cmd, "give `threshold`, or `black` and `white`, not both"));
    }
    let mapping = match str_(p, "mapping").map(str::to_ascii_lowercase).as_deref() {
        None | Some("wrap") => ReliefMapping::Wrap,
        Some("project") => ReliefMapping::Project,
        Some(m) => return Err(bad(cmd, format!("unknown mapping `{m}` (wrap or project)"))),
    };
    let hide_body = bool_(p, "hide_body").unwrap_or(false);
    let on_mesh = s.model.state().body(&body).is_some_and(|b| b.body.is_mesh());
    let mode = match str_(p, "mode").map(str::to_ascii_lowercase).as_deref() {
        None if on_mesh => ReliefMode::Mesh,
        None | Some("spline") => ReliefMode::Spline,
        Some("mesh") => ReliefMode::Mesh,
        Some(m) => return Err(bad(cmd, format!("unknown mode `{m}` (spline or mesh)"))),
    };
    let kind = FeatureKind::ImageRelief {
        body: body.clone().into(),
        face: FacePick(face),
        facing,
        along,
        image,
        mode,
        width,
        angle,
        height,
        resolution,
        base,
        blur,
        black,
        white,
        threshold,
        mapping,
        engrave: bool_(p, "engrave").unwrap_or(false),
        invert: bool_(p, "invert").unwrap_or(false),
        tile: bool_(p, "tile").unwrap_or(false),
    };
    let active_component = std::mem::replace(&mut s.active_component, owner);
    let active_occurrence_path = s.active_occurrence_path.take();
    let result = add_feature(s, p, kind);
    s.active_component = active_component;
    s.active_occurrence_path = active_occurrence_path;
    // The relief stands where the body is, and an engraved one inside it: hidden, the body no
    // longer covers it. A mesh body takes the relief itself, and stays shown.
    // Each placement of the body's component has both, so it is hidden in each.
    if hide_body && !on_mesh && mode.is_mesh() && result.is_ok() {
        let shown: Vec<String> = s.body_frames().iter().filter(|(_, own, _)| *own == body).map(|(world, ..)| world.clone()).collect();
        let shown: Vec<String> = shown.into_iter().filter(|b| !s.visibility.hidden_bodies.contains(b)).collect();
        if !shown.is_empty() {
            s.visibility.hidden_bodies.extend(shown);
            s.refresh_display();
        }
    }
    result.map(|out| picked.warn(out))
}

/// The sketch line an image relief is placed by, when one is given: `sketch` and `line` together.
fn relief_line(s: &Session, p: &Value, cmd: &str) -> Result<Option<solidcraft_doc::ReliefLine>> {
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let (sketch, line) = match (given("sketch"), given("line")) {
        (None, None) => return Ok(None),
        (Some(_), Some(line)) => {
            let line = line.as_str().ok_or_else(|| bad(cmd, "`line` must name a line of the sketch"))?;
            (super::features::sketch_id(s, given("sketch"), cmd, "sketch")?, line)
        }
        _ => return Err(bad(cmd, "give `sketch` and `line` together")),
    };
    let state = s.model.state();
    let solved = state.sketch(sketch).ok_or_else(|| bad(cmd, format!("no sketch {sketch}")))?;
    let curve = solved.sketch.curve_index(line).and_then(|i| solved.sketch.curves.get(i));
    match curve.map(|c| &c.kind) {
        None => Err(bad(cmd, format!("no line `{line}` in sketch {sketch}"))),
        Some(solidcraft_sketch::CurveKind::Line { .. }) => {
            Ok(Some(solidcraft_doc::ReliefLine { sketch: solidcraft_doc::SketchId(sketch), line: line.into() }))
        }
        Some(_) => Err(bad(cmd, format!("`{line}` is not a straight line; pick a line of the sketch"))),
    }
}

/// The image an image relief is given: the PNG or JPEG file at `path`, or the image of the Image Relief
/// feature `image_from` names (an edit that picks no new file keeps the image it had).
fn relief_image(s: &Session, p: &Value, cmd: &str) -> Result<solidcraft_doc::ReliefImage> {
    let path = str_(p, "path").filter(|x| !x.trim().is_empty());
    match (path, p.get("image_from").filter(|v| !v.is_null())) {
        (Some(_), Some(_)) => Err(bad(cmd, "give `path` or `image_from`, not both")),
        (Some(_), None) => {
            let bytes = super::sketch_canvas::image_bytes(p, cmd)?;
            solidcraft_doc::ReliefImage::new(bytes).map_err(|e| bad(cmd, e.to_string()))
        }
        (None, Some(from)) => {
            let id = super::edit::feature_id(s, Some(from), cmd)?;
            match s.doc.feature(id).map(|f| &f.kind) {
                Some(FeatureKind::ImageRelief { image, .. }) => Ok(image.clone()),
                _ => Err(bad(cmd, "`image_from` must name an Image Relief feature")),
            }
        }
        (None, None) => Err(bad(cmd, "give the image file as `path`")),
    }
}

/// The facet of the mesh body `b` nearest `p` and its distance: a mesh body has no exact faces, its
/// facets (the faces its triangles are grouped in) are its faces. `None` for a B-rep body, whose
/// faces are found on its exact geometry, or a mesh with no triangle.
pub(crate) fn nearest_facet(b: &solidcraft_doc::ModelBody, p: cad_values::Vec3) -> Option<(u32, f64)> {
    if !b.body.is_mesh() {
        return None;
    }
    let m = b.mesh();
    let mut near: Option<(u32, f64)> = None;
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        let Some([a, bb, c]) = m.tri(t) else { continue };
        let d = point_triangle_dist(p, a, bb, c);
        if near.is_none_or(|(_, nd)| d < nd) {
            near = Some((*f, d));
        }
    }
    near
}

/// The normals of facet `facet`'s triangles of the mesh body `b`, in triangle order (a degenerate
/// triangle has none). Empty for a B-rep body, whose face normals come from its exact surface.
pub(crate) fn facet_normals(b: &solidcraft_doc::ModelBody, facet: u32) -> Vec<cad_values::Vec3> {
    use solidcraft_geom::prelude::*;
    if !b.body.is_mesh() {
        return Vec::new();
    }
    let m = b.mesh();
    m.triangles
        .iter()
        .zip(&m.tri_face)
        .filter(|(_, tf)| **tf == facet)
        .filter_map(|(t, _)| m.tri(t))
        .filter_map(|[a, b, c]| (b - a).cross(c - a).normalized())
        .collect()
}

/// The polylines of facet `facet`'s edges of the mesh body `b`, seams left out. Empty for a B-rep
/// body, whose face edges come from their exact curves.
pub(crate) fn facet_edges(b: &solidcraft_doc::ModelBody, facet: u32) -> Vec<Vec<cad_values::Vec3>> {
    if !b.body.is_mesh() {
        return Vec::new();
    }
    cad_geom::retained_triangle::mesh_facet_edges(&b.mesh(), facet)
}

/// The distance from `p` to the triangle abc (to its nearest side for a degenerate one: infinite).
pub(crate) fn point_triangle_dist(p: cad_values::Vec3, a: cad_values::Vec3, b: cad_values::Vec3, c: cad_values::Vec3) -> f64 {
    use solidcraft_geom::prelude::*;
    let n = (b - a).cross(c - a);
    let Some(nn) = n.normalized() else { return f64::INFINITY };
    let h = (p - a).dot(nn);
    let q = p - nn * h;
    let inside = [(a, b), (b, c), (c, a)].iter().all(|(u, v)| (*v - *u).cross(q - *u).dot(n) >= -1e-12);
    if inside { h.abs() } else { [(a, b), (b, c), (c, a)].iter().map(|(u, v)| p.dist_to_segment(*u, *v)).fold(f64::INFINITY, f64::min) }
}

#[cfg(test)]
#[path = "mesh_tests.rs"]
mod tests;
