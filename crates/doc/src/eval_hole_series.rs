//! The Hole Series feature (#23888): the same axes drilled once into each of several bodies, each
//! body a stage with its own size, depth, hole shape and thread. The axes come from sketch
//! points or from existing round holes; every stage meets an axis where it enters its own body and
//! measures its depths from there, so air gaps between spaced bodies, and bodies that touch,
//! change nothing: a stage is built on a model of its body alone, and cuts that body alone.

use super::*;

/// The most stages one series has.
const MAX_STAGES: usize = 64;

/// The most axes one series follows.
const MAX_AXES: usize = 1000;

/// How far two axes may lie apart and still be one (mm).
const SAME_AXIS: f64 = 1e-4;

/// An axis of the series: a point on it, the way it drills and the name of its tools' faces.
struct Axis {
    at: Vec3,
    dir: Vec3,
    role: String,
}

/// What one stage cuts: its tools, and where each axis that meets its body enters it.
struct StagePlan {
    tools: Vec<Traced>,
    entries: Vec<(Vec3, Vec3)>,
    missed: usize,
}

/// The bodies a series reads: its stages' and the ones whose round holes it follows; `*` when a
/// pick names no body (the body with a round face there is found among all of them).
pub(super) fn involved(kind: &FeatureKind) -> Vec<String> {
    let FeatureKind::HoleSeries { source, stages } = kind else { return Vec::new() };
    let mut names: Vec<String> = stages.iter().map(|s| s.body.0.clone()).collect();
    if let crate::HoleSeriesSource::CylinderFaces { faces, .. } = source {
        for face in faces {
            match &face.body {
                Some(body) => names.push(body.0.clone()),
                None => return vec!["*".to_string()],
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

/// The component whose frame a series is drilled in: its sketch's for sketch points, else its own.
pub(super) fn frame_component(doc: &Document, f: &Feature) -> Option<u64> {
    match &f.kind {
        FeatureKind::HoleSeries { source: crate::HoleSeriesSource::SketchPoints { points }, .. } => doc.feature(points.sketch.0).map(|s| s.component),
        FeatureKind::HoleSeries { .. } => Some(f.component),
        _ => None,
    }
}

/// The drill size of a stage: its saved one, or the current tap drill of a thread that follows a
/// text expression (`auto_thread_diameter`).
fn stage_diameter(doc: &Document, vals: &BTreeMap<String, Value>, stage: &crate::HoleSeriesStage) -> Result<crate::Expr> {
    if let (Some(source), true) = (&stage.thread, stage.auto_thread_diameter) {
        let text = doc.eval_thread_designation(source, vals);
        let thread = crate::read_thread(&text).map_err(DocError::Invalid)?;
        let drill = thread.tap_drill().map_err(DocError::Invalid)?;
        return Ok(crate::Expr::new(format!("{drill} mm")));
    }
    Ok(stage.diameter.clone())
}

/// A stage's thread options, refused as a hole refuses them.
fn check_stage(doc: &Document, vals: &BTreeMap<String, Value>, stage: &crate::HoleSeriesStage, n: usize) -> Result<()> {
    let refuse = |why: &str| DocError::Invalid(format!("stage {} ({}): {why}", n + 1, stage.body.0));
    let thread_depth = stage.thread_depth.as_ref().map(|d| val(vals, d, Kind::Length)).transpose()?;
    if thread_depth.is_some() && stage.thread.is_none() {
        return Err(refuse("thread depth requires a tapped hole"));
    }
    let evaluated = stage.thread.as_deref().map(|t| doc.eval_thread_designation(t, vals));
    match (&stage.thread_class, &evaluated) {
        (None, _) => {}
        (Some(_), None) => return Err(refuse("a thread class needs a tapped hole")),
        (Some(class), Some(t)) => {
            if let Ok(tapped) = crate::read_thread(t) {
                tapped.check_tapped_class(class).map_err(DocError::Invalid)?;
            }
        }
    }
    if stage.modeled && stage.thread.is_none() {
        return Err(refuse("a modelled thread needs a tapped hole"));
    }
    if stage.ease_out.is_some() && !stage.modeled {
        return Err(refuse("a runout is cut only on a modelled thread"));
    }
    if thread_depth.is_some_and(|d| !d.is_finite() || d <= 0.0) {
        return Err(refuse("thread depth must be finite and positive"));
    }
    Ok(())
}

/// The axes at the points of a sketch, drilling into the stage bodies' material (or against it
/// with `flip`), and what to tell about points the sketch no longer has.
fn sketch_axes(shown: &ModelState, points: &crate::SketchPoints, stages: &[crate::HoleSeriesStage]) -> Result<(Vec<Axis>, Vec<String>)> {
    let ss =
        shown.sketch(points.sketch.0).ok_or_else(|| DocError::Unknown(format!("sketch {} (it must come earlier in the timeline)", points.sketch)))?;
    let spots = sketch_hole_spots(points, ss, MAX_AXES + 1);
    if spots.is_empty() && !points.ids.is_empty() {
        return Err(DocError::Unknown(format!("sketch point(s) {} (none of the series' points is left in its sketch)", backticked(&points.ids))));
    }
    if spots.is_empty() || spots.len() > MAX_AXES {
        return Err(DocError::Invalid(format!("a hole series needs 1…{MAX_AXES} points")));
    }
    let gone: Vec<&str> = points.ids.iter().filter(|id| !ss.sketch.points.iter().any(|p| &p.id == *id)).map(String::as_str).collect();
    let mut notes = Vec::new();
    if !gone.is_empty() {
        notes.push(format!("sketch point(s) {} no longer in the sketch: not drilled there (edit the Hole Series to drop them)", backticked(&gone)));
    }
    let scope: Vec<String> = stages.iter().map(|s| s.body.0.clone()).collect();
    let dir = sketch_hole_dir(shown, spots.iter().map(|s| s.at), ss.plane.normal(), &scope);
    let dir = if points.flip { -dir } else { dir };
    let axes = spots
        .iter()
        .enumerate()
        .map(|(i, spot)| Axis { at: spot.at, dir, role: spot.point.map(hole_point_role).unwrap_or_else(|| format!("hole{i}")) })
        .collect();
    Ok((axes, notes))
}

/// Furthest distance from `at` to any bounding-box corner of `bodies`, floored at 1 mm so nearly
/// collinear picked axes still stay distinguished across every stage body they drill.
fn stage_span(bodies: &[&ModelBody], at: Vec3) -> f64 {
    let mut far = 1.0_f64;
    for b in bodies {
        let box_b = b.body.exact_bounds().unwrap_or_else(|_| b.body.outline_bounds());
        for x in [box_b.min.x, box_b.max.x] {
            for y in [box_b.min.y, box_b.max.y] {
                for z in [box_b.min.z, box_b.max.z] {
                    far = far.max((Vec3::new(x, y, z) - at).len());
                }
            }
        }
    }
    far
}

/// Whether the axis through `at` along `dir` and the one through `other_at` along `other_dir` are
/// one line over `span`.
fn same_axis(at: Vec3, dir: Vec3, other_at: Vec3, other_dir: Vec3, span: f64) -> bool {
    let on = |p: Vec3| kernel::distance_to_line([at.x, at.y, at.z], [dir.x, dir.y, dir.z], [p.x, p.y, p.z]) <= SAME_AXIS;
    on(other_at - other_dir * span) && on(other_at + other_dir * span)
}

/// The axis of the round hole picked at `pick`, as a point in the middle of its wall, the unit
/// direction of its axis, and the body holding it, in the frame the series is drilled in.
fn round_hole(shown: &ModelState, pick: &crate::HoleSeriesFace, n: usize) -> Result<(Vec3, Vec3, String)> {
    let candidates: Vec<&ModelBody> = match &pick.body {
        Some(name) => vec![shown.body(&name.0).ok_or_else(|| DocError::Unknown(format!("body `{}`", name.0)))?],
        None => shown.bodies.iter().filter(|b| !b.body.is_mesh()).collect(),
    };
    let mut shaft = None;
    for b in candidates {
        // The pick is kept in its body's own frame; the body is met where it is shown.
        let p = match tool_frame(&b.name).and_then(|m| crate::mat_inverse(&m)) {
            Some(back) => crate::apply_point(&back, pick.face.0),
            None => pick.face.0,
        };
        let reach = b.body.size() * 1e-3 + 1e-6;
        let Ok(Some(face)) = b.body.face_within(p, reach) else { continue };
        let Some(c) = kernel::cylinder_between_rims(&b.body, face).or_else(|| kernel::exact_cylinder_face(&b.body, face)) else {
            continue;
        };
        if !c.internal {
            shaft = Some(b.name.clone());
            continue;
        }
        let axis = c.axis.vec();
        return Ok((c.axis_point + axis * ((c.start + c.end) * 0.5), axis, b.name.clone()));
    }
    Err(DocError::Invalid(match shaft {
        Some(body) => format!("round face {} of `{body}` is the outside of a shaft, not a hole: pick the wall of a hole", n + 1),
        None => format!("no round hole wall at pick {}: pick the wall of a round hole (a cylindrical face)", n + 1),
    }))
}

/// The refusal for a body the kernel could not read where an axis meets it: the stage (or the
/// series) fails with it, as a read that failed is never taken for a miss or for a start point.
fn unread(who: &str, at: Vec3, error: kernel::KernelError) -> DocError {
    DocError::Invalid(format!("{who}: the body could not be read where the axis through ({:.3}, {:.3}, {:.3}) meets it: {error}", at.x, at.y, at.z))
}

/// The way the series drills along an axis through `at`, `axis` or its opposite: towards the
/// stage bodies, the way more of them lie ahead of `at`, and the nearest when as many lie each way.
/// A body the kernel cannot read there is the error, not "no body that way".
fn series_dir(bodies: &[&ModelBody], at: Vec3, axis: Vec3) -> Result<Vec3> {
    let score = |d: Vec3| -> Result<(usize, f64)> {
        let mut met = 0;
        let mut nearest = f64::INFINITY;
        for b in bodies {
            let who = format!("`{}`", b.name);
            let read = |e| unread(&who, at, e);
            if matches!(b.body.classify_point(at).map_err(read)?, kernel::PointClass::OnBoundary)
                && b.body.material_sides_at(at, d).map_err(read)?.positive
            {
                met += 1;
                nearest = 0.0;
            } else if let Some(hit) = b.body.fire_ray(at, d).map_err(read)? {
                met += 1;
                nearest = nearest.min(hit.depth);
            }
        }
        Ok((met, nearest))
    };
    let (ahead, behind) = (score(axis)?, score(-axis)?);
    Ok(if behind.0 > ahead.0 || (behind.0 == ahead.0 && behind.1 < ahead.1) { -axis } else { axis })
}

/// The axes of the round holes picked, each once however many of its faces are picked.
fn face_axes(shown: &ModelState, faces: &[crate::HoleSeriesFace], flip: bool, stages: &[crate::HoleSeriesStage]) -> Result<Vec<Axis>> {
    if faces.is_empty() || faces.len() > MAX_AXES {
        return Err(DocError::Invalid(format!("a hole series follows 1…{MAX_AXES} round holes")));
    }
    let bodies: Vec<&ModelBody> = stages.iter().filter_map(|s| shown.body(&s.body.0)).collect();
    let mut found: Vec<(Vec3, Vec3, usize)> = Vec::new();
    for (i, pick) in faces.iter().enumerate() {
        let (at, axis, held) = round_hole(shown, pick, i)?;
        if stages.iter().any(|s| s.body.0 == held) {
            return Err(DocError::Invalid(format!("`{held}` is a stage and holds a hole the series follows: a series drills the other bodies")));
        }
        let span = stage_span(&bodies, at);
        if !found.iter().any(|(a, d, _)| same_axis(*a, *d, at, axis, span)) {
            found.push((at, axis, i));
        }
    }
    let mut axes = Vec::with_capacity(found.len());
    for (at, axis, i) in found {
        let dir = series_dir(&bodies, at, axis)?;
        axes.push(Axis { at, dir: if flip { -dir } else { dir }, role: format!("hole{i}") });
    }
    Ok(axes)
}

/// Where the axis through `at` along `dir` enters `body`: where it already lies on an entering
/// face, back against `dir` to the surface when it is inside the body, or on along `dir` to the
/// face it meets from outside (or past a leaving face). `Ok(None)` where a ray that was read finds
/// the axis meeting the body nowhere ahead (a real miss); `Err` where the kernel could not read
/// the body there, which is never a miss and never `at` taken as the start.
fn entry_point(body: &Body, at: Vec3, dir: Vec3) -> std::result::Result<Option<Vec3>, kernel::KernelError> {
    Ok(match body.classify_point(at)? {
        kernel::PointClass::OnBoundary => {
            if body.material_sides_at(at, dir)?.positive {
                Some(at)
            } else {
                let step = (body.size() * 1e-5).max(body.tolerance() * 4.0).max(1e-5);
                body.fire_ray(at + dir * step, dir)?.map(|hit| hit.point)
            }
        }
        kernel::PointClass::Inside => body.fire_ray(at, -dir)?.map(|hit| hit.point),
        kernel::PointClass::Outside => body.fire_ray(at, dir)?.map(|hit| hit.point),
    })
}

/// Every stage's tools, built on a model of its body alone: the other bodies of the stack, touching
/// or apart, take no part in where its holes start, how far their tools run on or how deep they go.
fn plan_stages(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    shown: &ModelState,
    stages: &[crate::HoleSeriesStage],
    axes: &[Axis],
) -> Result<Vec<StagePlan>> {
    let mut plans = Vec::with_capacity(stages.len());
    for (k, stage) in stages.iter().enumerate() {
        let name = stage.body.0.as_str();
        let mb = shown.body(name).ok_or_else(|| DocError::Unknown(format!("body `{name}`")))?;
        if mb.body.is_mesh() {
            return Err(DocError::Invalid(format!("stage {} ({name}): a mesh body: a hole series needs a solid", k + 1)));
        }
        let solo = ModelState { bodies: vec![mb.clone()], ..ModelState::default() };
        let diameter = stage_diameter(doc, vals, stage)?;
        let bore = tapped_bore(doc, vals, &stage_feature(f, stage), &diameter);
        let mut plan = StagePlan { tools: Vec::new(), entries: Vec::new(), missed: 0 };
        for axis in axes {
            let found = entry_point(&mb.body, axis.at, axis.dir).map_err(|e| unread(&format!("stage {} ({name})", k + 1), axis.at, e))?;
            let Some(entry) = found else {
                plan.missed += 1;
                continue;
            };
            let reach = hole_reach(vals, &solo, &entry, axis.dir, &diameter, &stage.depth, &stage.hole, None, false, &[], None, false, bore, &[])?;
            let built = hole_tools_reaching(vals, &solo, &entry, axis.dir, &diameter, &stage.depth, &stage.hole, None, &reach, bore)?;
            let prefix = format!("s{k}:{}", axis.role);
            plan.tools.extend(built.into_iter().map(|(tool, _)| tool.with_part_prefix(Some(prefix.as_str()))));
            plan.entries.push((entry, axis.dir));
        }
        plans.push(plan);
    }
    Ok(plans)
}

/// A stage as the hole whose thread `hole_threads` cuts: only its thread options are read.
fn stage_feature(f: &Feature, stage: &crate::HoleSeriesStage) -> Feature {
    Feature {
        kind: FeatureKind::Hole {
            position: crate::FacePick(Vec3::ZERO),
            at: None,
            direction: crate::dir_expr(Vec3::Z),
            from_position: false,
            position_in_component: false,
            diameter: stage.diameter.clone(),
            depth: stage.depth.clone(),
            hole: stage.hole.clone(),
            far: None,
            points: None,
            thread: stage.thread.clone(),
            auto_thread_diameter: stage.auto_thread_diameter,
            saved_drill_for: None,
            thread_depth: stage.thread_depth.clone(),
            hand: stage.hand,
            thread_class: stage.thread_class.clone(),
            modeled: stage.modeled,
            ease_out: stage.ease_out.clone(),
            half_turn_flanks: false,
            drilled_then_sized: false,
            face_as_drawn: false,
            to: None,
            to_ref: None,
            clearance: None,
            allowance: None,
            references: Vec::new(),
            old_surface_start: false,
            mirror_outward: false,
            measure_from: Default::default(),
            hardware: None,
        },
        ..f.clone()
    }
}

/// Evaluate a Hole Series: every stage's holes at every axis, each cut into its own body only.
/// A stage an axis misses, or whose holes remove nothing, is told in `warning` and the rest still cut.
pub(super) fn eval(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let FeatureKind::HoleSeries { source, stages } = &f.kind else { return Err(DocError::Invalid("not a hole series".into())) };
    if stages.is_empty() || stages.len() > MAX_STAGES {
        return Err(DocError::Invalid(format!("a hole series needs 1…{MAX_STAGES} stages")));
    }
    for (n, stage) in stages.iter().enumerate() {
        if stages[..n].iter().any(|t| t.body == stage.body) {
            return Err(DocError::Invalid(format!("`{}` is a stage twice: each body takes one stage", stage.body.0)));
        }
        if st.surface_sheets.iter().any(|sheet| sheet.body == stage.body.0) {
            return Err(DocError::Invalid(format!("`{}` is a sheet metal body: a hole series works on solid bodies", stage.body.0)));
        }
        check_stage(doc, vals, stage, n)?;
    }
    if let crate::HoleSeriesSource::CylinderFaces { faces, .. } = source {
        for body in faces.iter().filter_map(|face| face.body.as_ref()) {
            if stages.iter().any(|s| s.body == *body) {
                return Err(DocError::Invalid(format!(
                    "`{}` is a stage and holds a hole the series follows: a series drills the other bodies",
                    body.0
                )));
            }
        }
    }
    // The model as the series meets it: its bodies where they are shown in its frame. The plans
    // are made on it, and it is let go before the first cut.
    let (plans, notes) = {
        let shown = targets_as_shown(st, f, &involved(&f.kind))?;
        let shown: &ModelState = &shown;
        let (axes, notes) = match source {
            crate::HoleSeriesSource::SketchPoints { points } => sketch_axes(shown, points, stages)?,
            crate::HoleSeriesSource::CylinderFaces { faces, flip } => (face_axes(shown, faces, *flip, stages)?, Vec::new()),
        };
        (plan_stages(doc, vals, f, shown, stages, &axes)?, notes)
    };
    for note in notes {
        append_warning(warning, note);
    }
    for (k, (stage, plan)) in stages.iter().zip(plans).enumerate() {
        let name = stage.body.0.as_str();
        let StagePlan { tools, entries, missed } = plan;
        if entries.is_empty() {
            append_warning(warning, format!("stage {} ({name}): no axis meets the body: nothing is cut there", k + 1));
            continue;
        }
        if missed > 0 {
            append_warning(warning, format!("stage {} ({name}): {missed} of {} axes miss the body", k + 1, missed + entries.len()));
        }
        let before = st.body(name).map(|b| b.body.clone());
        apply_traced(doc, st, f, tools, Operation::Cut, std::slice::from_ref(&stage.body.0))?;
        let mut removed_nothing = false;
        match (before, st.body(name)) {
            (_, None) => {
                append_warning(warning, format!("stage {} removes all of {name}", k + 1));
                continue;
            }
            (Some(old), Some(new)) if old.same(&new.body) => {
                append_warning(warning, format!("stage {} ({name}): the holes remove no material", k + 1));
                removed_nothing = true;
            }
            _ => {}
        }
        if stage.thread.is_none() {
            continue;
        }
        // The threads are cut where the cut left the body, in its own frame.
        let to_body = tool_frame(name);
        let mut groups: Vec<(Vec3, Vec<Vec3>)> = Vec::new();
        for (entry, dir) in entries {
            let (at, dir) = match to_body {
                Some(m) => (crate::apply_point(&m, entry), crate::apply_vector(&m, dir)),
                None => (entry, dir),
            };
            match groups.iter_mut().find(|(d, _)| *d == dir) {
                Some((_, spots)) => spots.push(at),
                None => groups.push((dir, vec![at])),
            }
        }
        let reach = match &stage.depth {
            Some(depth) => val(vals, depth, Kind::Length)?,
            None => f64::INFINITY,
        };
        let synthetic = stage_feature(f, stage);
        let short = std::cell::Cell::new(None);
        for (dir, spots) in groups {
            let reaches = vec![reach; spots.len()];
            let exits = vec![stage.depth.is_none(); spots.len()];
            hole_threads(doc, vals, st, &synthetic, f.id, spots.into_iter(), dir, &reaches, &exits, removed_nothing, None, Some(name), Some(&short))?;
        }
        warn_short_thread(warning, short.get());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> Body {
        solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap()
    }

    fn at_z(found: Option<Vec3>, z: f64) {
        let hit = found.expect("the axis meets the body");
        assert!((hit.z - z).abs() < 1e-6, "{hit:?} is not at z {z}");
    }

    /// A ray that was read and finds nothing is a miss; a body the kernel cannot read at the
    /// point is an error, whichever side of the body the axis starts on.
    #[test]
    fn a_read_that_fails_is_an_error_and_only_a_ray_that_finds_nothing_is_a_miss() {
        let body = block();
        // From outside, down onto the top face; from inside, back out through it.
        at_z(entry_point(&body, Vec3::new(5.0, 5.0, 20.0), -Vec3::Z).unwrap(), 10.0);
        at_z(entry_point(&body, Vec3::new(5.0, 5.0, 5.0), -Vec3::Z).unwrap(), 10.0);
        // Away from the body: a real miss.
        assert_eq!(entry_point(&body, Vec3::new(5.0, 5.0, 20.0), Vec3::Z).unwrap(), None);
        // A point the kernel refuses to classify is no miss, and no start.
        let unreadable = Vec3::new(f64::NAN, 5.0, 20.0);
        assert!(entry_point(&body, unreadable, -Vec3::Z).is_err());
    }

    #[test]
    fn a_series_direction_that_cannot_be_read_is_an_error_not_no_body_that_way() {
        let plate = ModelBody::new("Plate".into(), block(), 1);
        let dir = series_dir(&[&plate], Vec3::new(5.0, 5.0, 20.0), Vec3::Z).unwrap();
        assert!(dir.z < 0.0, "the body lies below: {dir:?}");
        let Err(DocError::Invalid(words)) = series_dir(&[&plate], Vec3::new(f64::NAN, 5.0, 20.0), Vec3::Z) else {
            panic!("an unreadable point must be refused")
        };
        assert!(words.contains("`Plate`") && words.contains("could not be read"), "{words}");
    }
}
