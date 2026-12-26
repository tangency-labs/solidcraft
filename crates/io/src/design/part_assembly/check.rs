//! Assertions over evaluated solids. A missing answer from an exact query
//! is an error. In particular, an unavailable sweep is never replaced by a
//! finite sample set or the displayed pose.
use super::*;
use cad_geom::Aabb3;
use solidcraft_kernel::{self as kernel, Body, api::sweep::SolidMotion};

const CONTACT_MM: f64 = 0.03;
const BUDGET: usize = 4096;

fn bounds(body: &Body) -> Result<Aabb3> {
    let b = body.exact_bounds().map_err(|e| e.to_string())?;
    if !b.min.is_finite() || !b.max.is_finite() || b.is_empty() {
        return Err("exact bounds unavailable".into());
    }
    Ok(b)
}

fn mass(body: &Body) -> Result<kernel::MassMeasure> {
    let m = kernel::measure_mass(body).map_err(|e| e.to_string())?;
    if !m.volume.is_finite() || m.volume <= 0. || !m.area.is_finite() || m.area <= 0. {
        return Err("invalid solid measure".into());
    }
    Ok(m)
}

fn disjoint(a: &Aabb3, b: &Aabb3, tolerance: f64, axis: Option<Vec3>) -> bool {
    // A rotation about a principal axis preserves every axial coordinate.
    // In that case just the axial extent certifies separation over the turn.
    let common = a.intersection(b);
    let separated = |direction: Vec3, lo: f64, hi: f64| axis.is_none_or(|n| n == direction || n == -direction) && hi <= lo + tolerance;
    separated(Vec3::X, common.min.x, common.max.x) || separated(Vec3::Y, common.min.y, common.max.y) || separated(Vec3::Z, common.min.z, common.max.z)
}

fn overlap(a: &Body, b: &Body, tolerance: f64) -> Result<bool> {
    if disjoint(&bounds(a)?, &bounds(b)?, tolerance, None) || kernel::interiors_disjoint(a, b) == Some(true) {
        return Ok(false);
    }
    let intersect = |x: &Body, y: &Body| kernel::validating(kernel::Validation::EachStep, || kernel::boolean(x, y, kernel::BoolOp::Intersect)).0;
    let common = intersect(a, b).or_else(|_| intersect(b, a)).map_err(|e| format!("could not verify intersection: {e}"))?;
    let Some(shared) = common else {
        if kernel::interiors_disjoint(a, b) == Some(false) {
            return Err("inconsistent intersection result".into());
        }
        return Ok(false);
    };
    let extent = bounds(&shared)?;
    if disjoint(&extent, &extent, tolerance, None) {
        return Ok(false);
    }
    let volume = mass(&shared)?.volume;
    if volume > mass(a)?.volume.min(mass(b)?.volume) * (1. + 1e-8) {
        return Err("intersection exceeds smaller body".into());
    }
    Ok(true)
}

fn gap(a: &Body, b: &Body) -> Result<f64> {
    if overlap(a, b, 0.)? {
        return Ok(0.);
    }
    if a.face_count().saturating_mul(b.face_count()) > 1_000_000 {
        return Err("too many faces for clearance".into());
    }
    let all = |b: &Body| (0..b.face_count()).collect::<Vec<_>>();
    let exact = kernel::faces_closest(a, &all(a), b, &all(b))
        .map_err(|e| e.to_string())?
        .filter(|d| d.exact && d.distance.is_finite() && d.distance >= 0.)
        .ok_or("exact clearance unavailable")?;
    Ok(exact.distance)
}

struct Sweep {
    motion: SolidMotion,
    moving: BTreeSet<u64>,
}

impl Sweep {
    // Build the complete swept region of each moving rigid body, starting
    // at the lower limit. Comparing to a stationary body is then equivalent
    // to comparing the two at every position. Two co-moving bodies retain
    // their relative pose and are compared directly.
    fn start(doc: &mut Document, requested: Option<&[&str]>) -> Result<Option<Self>> {
        if requested == Some(&[]) {
            return Ok(None);
        }
        let mut axes = BTreeSet::new();
        if let Some(names) = requested {
            for &name in names {
                let (idx, axis) = joint::coordinate(doc, name)?;
                if name.contains('.') {
                    axes.insert((idx, axis));
                } else if let Some(j) = doc.assembly.joints.get(idx) {
                    axes.extend((0..j.values.len()).map(|i| (idx, i)));
                }
            }
        } else {
            for (idx, j) in doc.assembly.joints.iter().enumerate() {
                axes.extend((0..j.values.len()).map(|i| (idx, i)));
            }
        }
        if !doc.assembly.links.is_empty() {
            return Err("coupled motion sweep unavailable, use sweep: [] for the current pose".into());
        }
        let mut active = None;
        for (idx, i) in axes {
            let j = doc.assembly.joints.get(idx).ok_or("unknown sweep joint")?;
            let (lo, hi) = match j.limits.get(i).copied().flatten() {
                Some(range) => range,
                None if j.kind.is_angle(i) && j.kind != JointKind::Ball => (0., std::f64::consts::TAU),
                None => return Err(format!("{} requires a supported bounded sweep", j.name)),
            };
            if hi > lo && active.replace((idx, i, lo, hi)).is_some() {
                return Err("multi-axis sweep is unsupported".into());
            }
        }
        let Some((idx, i, lo, hi)) = active else { return Ok(None) };
        let value = doc.assembly.joints.get_mut(idx).and_then(|j| j.values.get_mut(i)).ok_or("missing sweep coordinate")?;
        *value = lo;
        solve(doc)?;
        let j = doc.assembly.joints.get(idx).ok_or("missing sweep joint")?;
        let mut moving = BTreeSet::from([j.b.occurrence]);
        for _ in 0..doc.occurrences.len() {
            let before = moving.len();
            for edge in &doc.assembly.joints {
                if moving.contains(&edge.a.occurrence) {
                    moving.insert(edge.b.occurrence);
                }
            }
            if moving.len() == before {
                break;
            }
        }
        let frame = doc.origin_world(&ModelState::default(), &j.a).map_err(|e| e.to_string())?;
        let motion = if j.kind.is_angle(i) {
            if j.kind == JointKind::Ball {
                return Err("unsupported ball sweep".into());
            }
            let mut point = apply_point(&frame, Vec3::ZERO);
            if matches!(j.kind, JointKind::Planar | JointKind::PinSlot | JointKind::Parallel) {
                let mut q = j.values.clone();
                *q.get_mut(i).ok_or("invalid angular DOF")? = 0.;
                point = apply_point(&mat_mul(&frame, &joints::motion(j.kind, &q)), Vec3::ZERO);
            }
            SolidMotion::Turn { point, axis: apply_vector(&frame, Vec3::Z), angle: (hi - lo).min(std::f64::consts::TAU) }
        } else {
            let axis = match j.kind.dofs().get(i) {
                Some(&("slide" | "x")) => Vec3::X,
                Some(&"y") => Vec3::Y,
                _ => Vec3::Z,
            };
            SolidMotion::Slide { by: apply_vector(&frame, axis) * (hi - lo) }
        };
        Ok(Some(Self { motion, moving }))
    }
}

fn select(doc: &Document, occ: u64) -> Result<String> {
    let owner = doc.occurrences.iter().find(|o| o.id == occ).ok_or("unknown occurrence")?.component;
    doc.components.iter().find(|c| c.id == owner).map(|c| c.name.clone()).ok_or_else(|| "missing component".into())
}

// The kernel certifies a complete solid of revolution, including all
// bounded faces. A fixed post on the joint axis is invariant under the
// inverse motion, so its gap and interference are independent of angle.
fn invariant(body: &Body, motion: &SolidMotion) -> bool {
    let SolidMotion::Turn { axis, point, .. } = motion else { return false };
    let Ok(Some((p, z))) = kernel::revolution_axis(body) else { return false };
    let z = Vec3::from(z);
    (*axis == z || *axis == -z) && cad_geom::vec_geom::line_point_distance(p.into(), z, *point) == 0.
}

fn ground_clearance(placed: &[(u64, String, bool, &Body)], target: &str, motion: Option<&Sweep>) -> Result<f64> {
    let mut nearest = f64::INFINITY;
    for (_, alias, moving, body) in placed {
        if !member(alias, target) {
            continue;
        }
        let mut low = bounds(body)?.min.z;
        if *moving && let Some(s) = motion {
            match &s.motion {
                SolidMotion::Turn { axis, .. } if *axis == Vec3::Z || *axis == -Vec3::Z => {}
                SolidMotion::Slide { by } => low = low.min(low + by.z),
                _ => low = bounds(&kernel::swept_volume(body, &s.motion).map_err(|e| format!("exact sweep unavailable: {e}"))?)?.min.z,
            }
        }
        nearest = nearest.min(low);
    }
    if nearest.is_finite() { Ok(nearest) } else { Err(format!("unknown component {target}")) }
}

fn member(label: &str, target: &str) -> bool {
    label == target || label.strip_prefix(target).is_some_and(|s| s.starts_with('[') || s.starts_with('.'))
}

// Reuse SolidCraft's fastener query, which groups coaxial bores from
// cylindrical faces in each placed solid, including counterbores.
fn bolts(doc: &Document, state: &ModelState, world: &ModelState, pair: (&str, &str)) -> Result<f64> {
    use solidcraft_feature_holes::{hole_stacks_api::Options, hole_stacks_route::hole_stacks};
    let paths = solidcraft_doc::world_body_paths(doc, state);
    if paths.len() != world.bodies.len() || paths.len() > 512 {
        return Err("invalid stack selection".into());
    }
    let mut bodies = Vec::new();
    let mut sides = Vec::new();
    for (path, b) in paths.iter().zip(&world.bodies) {
        let owner = select(doc, *path.last().ok_or("expected a component")?)?;
        let side = match (member(&owner, pair.0), member(&owner, pair.1)) {
            (true, false) => true,
            (false, true) => false,
            (false, false) => continue,
            _ => return Err("overlapping component selection".into()),
        };
        bodies.push(&b.body);
        sides.push(side);
    }
    if !sides.contains(&true) || !sides.contains(&false) {
        return Err("unknown component in bolts_on".into());
    }
    let opts = Options { touching: 1e-6, axis_tolerance: 1e-6, slots: false, diameters: vec![] };
    let groups = hole_stacks(&bodies, &opts).map_err(|e| e.to_string())?;
    let count = groups
        .stacks
        .iter()
        .filter(|stack| {
            let crosses = |side| stack.layers.iter().any(|layer| sides.get(layer.body) == Some(&side));
            crosses(false) && crosses(true)
        })
        .count();
    Ok(count as f64)
}

fn compare_pairs(doc: &Document, state: &ModelState, sweep: Option<&[&str]>, pair: Option<(&str, &str)>, budget: &mut usize) -> Result<f64> {
    if doc.occurrences.is_empty() {
        return Err("assembly check requires components".into());
    }
    let mut doc = doc.clone();
    let motion = Sweep::start(&mut doc, sweep)?;
    let world = solidcraft_doc::world_state(&doc, state).map_err(|e| e.to_string())?;
    let paths = solidcraft_doc::world_body_paths(&doc, state);
    if paths.len() != world.bodies.len() || paths.len() > 512 {
        return Err("unsupported number of placed bodies".into());
    }
    let mut placed = Vec::new();
    for (path, b) in paths.iter().zip(&world.bodies) {
        let owner = path.last().ok_or("expected a component body")?;
        let moves = motion.as_ref().is_some_and(|s| path.iter().any(|occ| s.moving.contains(occ)));
        placed.push((*owner, select(&doc, *owner)?, moves, &b.body));
    }
    if doc.occurrences.iter().any(|o| !paths.iter().any(|path| path.contains(&o.id))) {
        return Err("missing solid in assembly".into());
    }
    if let Some(("ground", target) | (target, "ground")) = pair {
        return ground_clearance(&placed, target, motion.as_ref());
    }
    let mut swept = BTreeMap::new();
    let mut minimum = f64::INFINITY;
    for (i, (id, a, moving, first)) in placed.iter().enumerate() {
        for (k, (oid, b, moves, second)) in placed.iter().enumerate().skip(i + 1) {
            if id == oid || pair.is_some_and(|(x, y)| !(member(a, x) && member(b, y) || member(b, x) && member(a, y))) {
                continue;
            }
            if pair.is_none()
                && doc.occurrences.iter().filter(|o| o.parent == 0).count() > 1
                && let (Some((group, _)), Some((other, _))) = (a.split_once('.'), b.split_once('.'))
                && group == other
            {
                continue;
            }

            *budget = budget.checked_sub(1).ok_or("assembly comparison budget exhausted")?;
            let (mut x, y, key) = if *moving { (*first, *second, i) } else { (*second, *first, k) };
            if moving != moves
                && let Some(s) = &motion
            {
                if let SolidMotion::Turn { axis, .. } = &s.motion
                    && pair.is_none()
                    && disjoint(&bounds(x)?, &bounds(y)?, CONTACT_MM, Some(*axis))
                {
                    continue;
                }
                if !invariant(y, &s.motion) && !invariant(x, &s.motion) {
                    if let std::collections::btree_map::Entry::Vacant(slot) = swept.entry(key) {
                        slot.insert(kernel::swept_volume(x, &s.motion).map_err(|e| format!("exact sweep unavailable: {e}"))?);
                    }
                    x = swept.get(&key).ok_or("missing swept body")?;
                }
            }
            if pair.is_some() {
                minimum = minimum.min(gap(x, y)?);
            } else if overlap(x, y, CONTACT_MM)? {
                return Err(format!("collision between {a} and {b} (occurrences {id} and {oid})"));
            }
        }
    }
    if pair.is_some() && !minimum.is_finite() {
        return Err("no matching pair for clearance".into());
    }
    Ok(minimum)
}

fn measure(world: &ModelState, name: &str) -> Result<(f64, &'static str)> {
    match name {
        "size.x" | "size.y" | "size.z" => {
            let mut bbox = Aabb3::EMPTY;
            for b in &world.bodies {
                bbox = bbox.union(&bounds(&b.body)?);
            }
            let d = bbox.size();
            Ok((
                match name {
                    "size.x" => d.x,
                    "size.y" => d.y,
                    _ => d.z,
                },
                "mm",
            ))
        }
        "volume" | "area" => {
            let mut total = 0.;
            for b in &world.bodies {
                let m = mass(&b.body)?;
                total += if name == "volume" { m.volume } else { m.area };
            }
            Ok((total, if name == "volume" { "mm3" } else { "mm2" }))
        }
        _ => Err(format!("unsupported measurement {name}")),
    }
}

impl Reader<'_> {
    fn stated_mass(&self) -> Result<Option<f64>> {
        let mut lines = self.root()?.items.iter().filter(|i| i.kind == Kind::Mass);
        let Some(item) = lines.next() else { return Ok(None) };
        let grams = self.evaluator()?.in_unit(value(item)?, "g")?;
        if lines.next().is_some() || !grams.is_finite() || grams <= 0. {
            return Err("invalid or repeated mass".into());
        }
        Ok(Some(grams))
    }

    // An explicit mass belongs to a whole occurrence even if the part
    // contributes more than one body. Apply the override exactly once.
    fn mass_grams(&self, doc: &Document, state: &ModelState, world: &ModelState) -> Result<f64> {
        let mut overrides = BTreeMap::new();
        let mut frames = parts::Frames::default();
        if self.root()?.kind == DefinitionKind::Part {
            overrides.insert(String::new(), self.stated_mass()?);
        } else {
            for item in self.root()?.items.iter().filter(|i| i.kind == Kind::Use) {
                if let ("assembly", args) = self.call(value(item)?)? {
                    if let Some(replacements) = args.iter().find(|a| a.label.as_deref() == Some("replace")) {
                        for &id in self.list(replacements.value)? {
                            let ExprKind::Binary { left, right, .. } = self.kind(id)? else { return Err("expected STEP replacement".into()) };
                            let (source, _) = self.module_call(*right, &mut frames)?;
                            let label = format!("{}.{}", item.name, self.text(*left)?);
                            overrides.insert(label, reader(&source)?.stated_mass()?);
                        }
                    }
                    continue;
                }
                let (source, _) = self.module(item, &mut frames)?;
                overrides.insert(item.name.clone(), reader(&source)?.stated_mass()?);
            }
        }
        let mut seen = BTreeSet::new();
        let mut sum = 0.;
        let paths = solidcraft_doc::world_body_paths(doc, state);
        if paths.len() != world.bodies.len() {
            return Err("cannot identify every mass".into());
        }
        for (path, b) in paths.iter().zip(&world.bodies) {
            let alias =
                if self.root()?.kind == DefinitionKind::Part { String::new() } else { select(doc, *path.last().ok_or("missing part placement")?)? };
            let rule = overrides.get(&alias).or_else(|| alias.split_once('[').and_then(|(prefix, _)| overrides.get(prefix))).unwrap_or(&None);
            match rule {
                Some(g) => {
                    if seen.insert(path) {
                        sum += g;
                    }
                }
                None => {
                    let material = doc.resolved_body_material(b.definition_name()).ok_or_else(|| format!("{} needs a material", b.name))?;
                    let density = doc.material_density(material).ok_or("unknown material density")?;
                    sum += mass(&b.body)?.volume * density / 1000.;
                }
            }
        }
        Ok(sum)
    }
}

impl Reader<'_> {
    pub(super) fn run_checks(&self, doc: &Document, model: &Model) -> Result<Vec<String>> {
        let root = self.root()?;
        let checks = root.items.iter().filter(|item| item.kind == Kind::Check).collect::<Vec<_>>();
        if checks.is_empty() {
            return Ok(vec![]);
        }
        if checks.len() > 128 {
            return Err("too many assertions".into());
        }
        if !model.param_errors.is_empty() || model.results.iter().any(|r| r.error.is_some()) {
            return Err("cannot check failed model".into());
        }
        let state = model.state();
        let world = solidcraft_doc::world_state(doc, &state).map_err(|e| e.to_string())?;
        if world.bodies.is_empty() || world.bodies.iter().any(|b| !b.is_closed() || b.body.is_mesh()) {
            return Err("checks require exact closed solids".into());
        }
        let mut evaluator = self.evaluator()?;
        let mut grams = None;
        let mut reports = Vec::new();
        let mut budget = BUDGET;
        for item in checks {
            let id = value(item)?;
            let text = self.text(id)?;
            if let Ok(("no_collisions", args)) = self.call(id) {
                let mut opts = options(args)?;
                let sweep = opts.remove("sweep").map(|id| self.list(id)?.iter().map(|&id| self.text(id)).collect::<Result<Vec<_>>>()).transpose()?;
                consumed(&opts)?;
                compare_pairs(doc, &state, sweep.as_deref(), None, &mut budget)?;
                reports.push(format!("{text} passed (contact tolerance {CONTACT_MM} mm)"));
                continue;
            }
            let ExprKind::Binary { left, op, right } = self.kind(id)? else { return Err(format!("unsupported assertion {text}")) };
            let (measured, unit) = if let Ok((func @ ("clearance" | "bolts_on"), [a, b])) = self.call(*left)
                && a.label.is_none()
                && b.label.is_none()
            {
                let pair = (self.text(a.value)?, self.text(b.value)?);
                if func == "bolts_on" {
                    (bolts(doc, &state, &world, pair)?, "")
                } else {
                    (compare_pairs(doc, &state, None, Some(pair), &mut budget)?, "mm")
                }
            } else {
                match self.text(*left)? {
                    "mass" => {
                        if grams.is_none() {
                            grams = Some(self.mass_grams(doc, &state, &world)?);
                        }
                        (grams.ok_or("mass unavailable")?, "g")
                    }
                    name => measure(&world, name)?,
                }
            };
            let target = evaluator.in_unit(*right, unit)?;
            if !measured.is_finite() || !target.is_finite() {
                return Err("non-finite measurement".into());
            }
            // Account for the roundoff in composed placements (for example
            // a nominal 9 mm gap can be reported as 8.999999999999998).
            let slack = 16. * f64::EPSILON * measured.abs().max(target.abs()).max(1.);
            let measured = if (measured - target).abs() <= slack { target } else { measured };
            let pass = match op.as_str() {
                "<" => measured < target,
                "<=" => measured <= target,
                ">" => measured > target,
                ">=" => measured >= target,
                "==" => measured == target,
                "!=" => measured != target,
                _ => return Err(format!("unsupported check comparison {op}")),
            };
            let shown = format!("{measured:.10}");
            let report = format!("{text} measured {} {unit}", shown.trim_end_matches('0').trim_end_matches('.'));
            if !pass {
                return Err(format!("check failed: {report}"));
            }
            reports.push(report);
        }
        Ok(reports)
    }
}
