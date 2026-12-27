//! Pull: move Form points onto a CAD body, so a cowling hugs a motor or a canopy a fuselage.
//!
//! Each point goes to the target's nearest point (or, with a direction, to where a line through
//! it crosses the target), measured on the target's exact faces through the kernel. With an
//! offset it then walks the target's distance field until its measured distance is the offset,
//! so it keeps the offset at edges, concave corners and narrow places too, or is reported where
//! no such place exists. Control points land there directly; surface points land there through
//! the same inverse subdivision solve a surface drag uses. Symmetry partners follow their
//! points.
//!
//! Then the kernel proves that the evaluated Form keeps the offset over all the pull moves, or
//! measures a place where it does not (`form_clearance` in solidcore-forms). Where it does not, the
//! kernel looks for the smallest raises of the pulled points that bring it there. The Form with
//! them is judged again, and they are dropped only if it is then still measured to miss the
//! offset: raises that leave it unproved stay, and the reply says `unproven`, never `kept`. The
//! proof is made on the Form as it is stored. The rest of the Form is judged the same way, apart.
//! The whole pull is one undoable edit.
use super::{edit_with_derived_fit, form, match_state, params, parse};
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_feature_forms::pull::{
    Aim, Answer, Clearance, FormCage, Landing, MAX_LOOKS, MAX_OFFSET, Probe, Side, Start, Want, Why, crosses_target, first_guess, land, largest_move,
    lever, line_probes, line_start, partner_targets, point_normals, raise_ways, raised, sheet_line_start, side_probe, signed_distance, way_between,
};
use solidcraft_geom::CollectBTree as _;
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::points::ClassifiedPoint;
use std::collections::{BTreeMap, BTreeSet};

/// Most points one surface pull moves, symmetry partners included: the inverse solve's limit.
const MAX_SURFACE_POINTS: usize = 256;
/// Smallest distance (mm) counted as off the target, below any body's modelling tolerance.
const ON_TARGET_FLOOR: f64 = 1e-9;
/// Smallest tolerance (mm) a point lands at its offset within.
const LANDING_FLOOR: f64 = 1e-7;
/// How much of the offset (mm) may be missing anywhere on the evaluated Form for it to be kept.
const CLEARANCE_TOLERANCE: f64 = 0.005;
/// Farthest (mm) a pulled point is raised beyond its offset, or twice the offset where that is
/// more: lifting the surface between points, not pushing a Form that runs through the target
/// out of it.
const MAX_RAISE: f64 = 5.0;

fn refuse(message: impl Into<String>) -> EngineError {
    EngineError::Other(message.into())
}

/// Why a selected point was not pulled.
#[derive(Clone, Copy)]
enum Skip {
    Unmeasured,
    NoDirection,
    NoCrossing,
    Occluded,
    OutOfReach,
    Unclassified,
    Touching,
    NoNormal,
    Unreachable(f64),
    ThroughTarget,
    AcrossSheet,
    MirrorPlane,
    Locked,
    Frozen,
}

impl Skip {
    fn told(self, vertex: usize) -> params::PullSkipped {
        use params::PullSkip as Told;
        let reason = match self {
            Skip::Unmeasured => Told::Unmeasured,
            Skip::NoDirection => Told::NoDirection,
            Skip::NoCrossing => Told::NoCrossing,
            Skip::Occluded => Told::Occluded,
            Skip::OutOfReach => Told::OutOfReach,
            Skip::Unclassified => Told::Unclassified,
            Skip::Touching => Told::Touching,
            Skip::NoNormal => Told::NoNormal,
            Skip::Unreachable(_) | Skip::ThroughTarget => Told::OffsetUnreachable,
            Skip::AcrossSheet => Told::AcrossSheet,
            Skip::MirrorPlane => Told::MirrorPlane,
            Skip::Locked => Told::Locked,
            Skip::Frozen => Told::Frozen,
        };
        let distance = match self {
            Skip::Unreachable(distance) => Some(distance),
            _ => None,
        };
        params::PullSkipped { vertex, reason, distance }
    }
}

/// Where one point meets the target: the target point, the distance to it, and, for a line, the
/// face it crosses and the line.
struct Meeting {
    foot: Vec3,
    distance: f64,
    line: Option<(usize, Vec3)>,
}

/// The target measured on its exact faces: for each point its nearest point, the side of the
/// material it lies on and, on the target, the outward normal.
struct Target<'a> {
    body: &'a solidcraft_kernel::Body,
    faces: Vec<usize>,
    open: bool,
    on: f64,
}

impl Target<'_> {
    /// A probe for each of `points`; `None` where the target could not be measured. A stop is
    /// not that: a kernel call it fails is the pull's error ([`check_stopped`]), never points
    /// that look unmeasured.
    fn measure(&self, points: &[Vec3]) -> Result<Vec<Option<Probe>>> {
        let at: Vec<[f64; 3]> = points.iter().map(|&p| p.into()).collect();
        let Ok(found) = self.body.closest_to_points(&self.faces, &at) else {
            check_stopped()?;
            return Ok(vec![None; points.len()]);
        };
        if self.open {
            // A surface body has no material: a point off it is outside, on its own side of the
            // sheet; a point on it needs the sheet's normal.
            let on: Vec<Vec3> = found.iter().flatten().filter(|c| c.distance <= self.on).map(|c| Vec3::from(c.to)).collect();
            let mut normals = self.normals(&on)?.into_iter();
            return Ok(found
                .into_iter()
                .map(|c| {
                    let c = c?;
                    let foot = Vec3::from(c.to);
                    if c.distance <= self.on {
                        Some(Probe { foot, side: Side::On, normal: normals.next().flatten() })
                    } else {
                        Some(Probe { foot, side: Side::Outside, normal: None })
                    }
                })
                .collect());
        }
        let classes = self.classify(points)?;
        Ok(found
            .into_iter()
            .zip(classes)
            .map(|(closest, class)| {
                let foot = Vec3::from(closest?.to);
                let (side, normal) = match class? {
                    ClassifiedPoint::Inside => (Side::Inside, None),
                    ClassifiedPoint::Outside => (Side::Outside, None),
                    ClassifiedPoint::On { normal, .. } => (Side::On, Some(Vec3::from(normal.value))),
                };
                Some(Probe { foot, side, normal })
            })
            .collect())
    }

    /// Material classes of `points`, with the normal on the target. One point the kernel cannot
    /// classify must not cost the others theirs; it is `None`, never taken for outside. A call
    /// that fails because the work was stopped is the stop, not a point without a class.
    fn classify(&self, points: &[Vec3]) -> Result<Vec<Option<ClassifiedPoint>>> {
        if points.is_empty() {
            return Ok(Vec::new());
        }
        match self.body.classify_points_with_normals(points, None) {
            Ok(classes) if classes.len() == points.len() => Ok(classes.into_iter().map(Some).collect()),
            _ => {
                let mut classes = Vec::with_capacity(points.len());
                for &p in points {
                    let class = self.body.classify_points_with_normals(&[p], None).ok().and_then(|c| c.into_iter().next());
                    if class.is_none() {
                        check_stopped()?;
                    }
                    classes.push(class);
                }
                Ok(classes)
            }
        }
    }

    /// The sides of the material `points` lie on; `None` where the kernel cannot tell.
    fn sides(&self, points: &[Vec3]) -> Result<Vec<Option<Side>>> {
        if self.open {
            return Ok(points.iter().map(|_| Some(Side::Outside)).collect());
        }
        Ok(self
            .classify(points)?
            .into_iter()
            .map(|c| {
                c.map(|c| match c {
                    ClassifiedPoint::Inside => Side::Inside,
                    ClassifiedPoint::Outside => Side::Outside,
                    ClassifiedPoint::On { .. } => Side::On,
                })
            })
            .collect())
    }

    /// The outward normals of the target at `feet`, points on it; `None` where it has none.
    fn normals(&self, feet: &[Vec3]) -> Result<Vec<Option<Vec3>>> {
        Ok(self
            .classify(feet)?
            .into_iter()
            .map(|c| match c {
                Some(ClassifiedPoint::On { normal, .. }) => Some(Vec3::from(normal.value)),
                _ => None,
            })
            .collect())
    }

    /// Whether a point that went straight from `from` to `to` passed a face of the target on its
    /// way. A surface body's distance tells no sides apart, so a place at the offset can lie
    /// across it (behind the other wall of a fold), and a walk measures only where it begins and
    /// where it stops, so its place can lie behind a thin wall: only a face between the two tells.
    fn crossed(&self, from: Vec3, to: Vec3) -> Result<bool> {
        let Some(way) = way_between(from, to) else { return Ok(false) };
        let hits =
            self.body.face_hits_by_ray(from.into(), way.into()).map_err(|e| stopped_or(format!("Pull could not look along a point's way: {e}")))?;
        let crossings: Vec<Vec3> = hits.into_iter().map(|hit| Vec3::from(hit.point)).collect();
        Ok(crosses_target(from, to, &crossings, self.on))
    }

    /// [`Target::measure`] for a kernel walk, whose measurements cannot fail: the first error is
    /// kept in `failed` for the caller, and the walk is told that nothing could be measured,
    /// which ends it.
    fn probes(&self, points: &[Vec3], failed: &mut Option<EngineError>) -> Vec<Option<Probe>> {
        if failed.is_none() {
            match self.measure(points) {
                Ok(found) => return found,
                Err(e) => *failed = Some(e),
            }
        }
        vec![None; points.len()]
    }
}

/// A point being pulled: where it started, how it walks and where it landed.
#[derive(Clone, Copy)]
struct Pulled {
    id: usize,
    start: Vec3,
    aim: Aim,
    landed: Vec3,
}

pub(super) fn pull(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::Pull = parse(p)?;
    if !args.offset.is_finite() || args.offset.abs() > MAX_OFFSET {
        return Err(refuse("Pull offset must be finite and at most 1000 mm"));
    }
    if args.max_distance.is_some_and(|d| !(d.is_finite() && d > 0.0)) {
        return Err(refuse("Pull max_distance must be a positive distance in mm"));
    }
    let tolerance = crate::forms_prototype::derived_edit_tolerance(s)?;
    form(s)?;
    let state = match_state(s)?;
    let target =
        state.body(&args.body).ok_or_else(|| refuse(format!("the Pull target body `{}` is missing, or follows the edited Form", args.body)))?;
    let body = &target.body;
    if body.is_mesh() {
        return Err(refuse("Pull needs a target with exact CAD faces; a mesh body has none"));
    }
    let face_count = body.face_count();
    if face_count == 0 {
        return Err(refuse("the Pull target body has no faces"));
    }
    if args.faces.as_ref().is_some_and(Vec::is_empty) {
        return Err(refuse("Pull was given an empty list of target faces; leave `faces` out for all of them"));
    }
    if args.vertices.as_ref().is_some_and(Vec::is_empty) {
        return Err(refuse("Pull was given an empty list of Form points; leave `vertices` out for all of them"));
    }
    let given_faces = args.faces.unwrap_or_default();
    let chosen: BTreeSet<usize> = given_faces.iter().copied().collect_btree_set();
    if chosen.len() != given_faces.len() || chosen.iter().any(|&f| f >= face_count) {
        return Err(refuse("Pull target faces must be distinct faces of the target body"));
    }
    let open = body.is_surface();
    if open && args.offset < 0.0 {
        return Err(refuse(
            "a surface body has no material to pull into; use a positive offset, which keeps each point on its own side of the sheet",
        ));
    }
    let all_faces: Vec<usize> = (0..face_count).collect();
    let faces: Vec<usize> = if chosen.is_empty() { all_faces.clone() } else { chosen.iter().copied().collect() };
    let on = body.tolerance().max(ON_TARGET_FLOOR);
    let measuring = Target { body, faces: all_faces, open, on };

    let form = form(s)?;
    let controls = form.control_positions();
    let ids: Vec<usize> = match args.vertices {
        Some(given) => {
            let unique: BTreeSet<_> = given.iter().copied().collect_btree_set();
            if unique.len() != given.len() {
                return Err(refuse("select distinct Form points to pull"));
            }
            given
        }
        None => form.logical.faces.iter().flatten().copied().collect_btree_set().into_iter().collect(),
    };
    let surface = matches!(args.points, params::ProjectionPoints::Surface);
    let source: &[Vec3] = if surface { &form.surface.vertices } else { &controls };
    let starts: Vec<Vec3> = ids.iter().map(|&i| source.get(i).copied().ok_or_else(|| refuse("invalid Form point"))).collect::<Result<_>>()?;
    // A line through each point: a fixed world direction, or the Form's normal there.
    let lines: Option<Vec<Option<Vec3>>> = match args.direction {
        None => None,
        Some(params::PullDirection::Vector(v)) => {
            let v = Vec3::new(v[0], v[1], v[2]);
            if solidcraft_kernel::form_maths::segment_direction(v).is_none() {
                return Err(refuse("Pull direction must be finite and nonzero"));
            }
            Some(vec![Some(v); ids.len()])
        }
        Some(params::PullDirection::Along(params::PullAlong::Normal)) => {
            let normals = point_normals(&controls, &form.logical.faces).map_err(|e| refuse(e.to_string()))?;
            Some(ids.iter().map(|&i| normals.get(i).copied().flatten()).collect())
        }
    };

    // Where each point meets the target.
    let mut skipped: Vec<(usize, Skip)> = Vec::new();
    let meetings: Vec<std::result::Result<Meeting, Skip>> = match &lines {
        None => {
            let at: Vec<[f64; 3]> = starts.iter().map(|&p| p.into()).collect();
            let found = body.closest_to_points(&faces, &at).map_err(|e| stopped_or(format!("Pull could not measure the target: {e}")))?;
            found
                .into_iter()
                .map(|c| c.map(|c| Meeting { foot: Vec3::from(c.to), distance: c.distance, line: None }).ok_or(Skip::Unmeasured))
                .collect()
        }
        Some(lines) => starts
            .iter()
            .zip(lines)
            .map(|(&p, line)| {
                let Some(u) = *line else { return Ok(Err(Skip::NoDirection)) };
                let mut best: Option<Meeting> = None;
                let mut occluded = false;
                for direction in [u, -u] {
                    let hits = body
                        .face_hits_by_ray(p.into(), direction.into())
                        .map_err(|e| stopped_or(format!("Pull could not cast along the line: {e}")))?;
                    // The first face the line crosses this way must be a picked one: a face in
                    // front of the picked faces hides them.
                    let Some(hit) = hits.into_iter().next() else { continue };
                    if !(chosen.is_empty() || chosen.contains(&hit.face)) {
                        occluded = true;
                        continue;
                    }
                    if best.as_ref().is_none_or(|b| hit.distance < b.distance) {
                        best = Some(Meeting { foot: Vec3::from(hit.point), distance: hit.distance, line: Some((hit.face, u)) });
                    }
                }
                Ok(best.ok_or(if occluded { Skip::Occluded } else { Skip::NoCrossing }))
            })
            .collect::<Result<_>>()?,
    };
    // The rim of a Form Surface is fixed to its source face: an edit leaves those points where
    // they are, so they are no points to pull.
    let locked: BTreeSet<usize> = form.profile.as_ref().map(|p| p.boundary()).unwrap_or_default();
    // A frozen point keeps its place through the edit too (its symmetry partners are frozen with
    // it), so it is no point to pull either.
    let staying = |id: usize| -> Option<Skip> {
        if locked.contains(&id) {
            Some(Skip::Locked)
        } else if form.frozen.contains(&id) {
            Some(Skip::Frozen)
        } else {
            None
        }
    };
    // With symmetry one point of each partner group is pulled, of those to pull the one nearest
    // the target; its partners follow.
    let mut keep = vec![true; ids.len()];
    if form.symmetry.is_some() {
        let mut nearest: BTreeMap<usize, (f64, usize)> = BTreeMap::new();
        for (k, (&id, meeting)) in ids.iter().zip(&meetings).enumerate() {
            if staying(id).is_some() {
                continue;
            }
            let group = partners(form, id, Vec3::ZERO)?.first().map_or(id, |&(first, _)| first);
            let distance = meeting.as_ref().map_or(f64::INFINITY, |m| m.distance);
            let entry = nearest.entry(group).or_insert((distance, k));
            if distance < entry.0 {
                *entry = (distance, k);
            }
        }
        let leaders: BTreeSet<usize> = nearest.values().map(|&(_, k)| k).collect_btree_set();
        for (k, kept) in keep.iter_mut().enumerate() {
            *kept = leaders.contains(&k);
        }
    }
    let landing_tolerance = on.max(LANDING_FLOOR);
    // The Reach is how far a point may go to where it lands. Measured to the whole target, a
    // point lands no nearer than its distance less the offset's, so one farther than the Reach
    // from that already is out of reach wherever it would land, and is not walked. (Its distance
    // to picked faces, or along a line, says nothing of how far it is from where it lands.)
    let reach = args.max_distance.unwrap_or(f64::INFINITY);
    let too_far = |m: &Meeting| lines.is_none() && chosen.is_empty() && m.distance - args.offset.abs() - landing_tolerance > reach;
    let nowhere = |skipped: &[(usize, Skip)]| {
        let within = args.max_distance.map(|d| format!(" within {d} mm of where it is")).unwrap_or_default();
        refuse(format!("no selected Form point can be placed {} mm off the target{within}: {}", args.offset, reasons(skipped)))
    };
    let mut candidates: Vec<(usize, Vec3, Meeting)> = Vec::new();
    for (((&id, &start), meeting), kept) in ids.iter().zip(&starts).zip(meetings).zip(keep) {
        if let Some(skip) = staying(id) {
            skipped.push((id, skip));
            continue;
        }
        if !kept {
            continue;
        }
        match meeting {
            Ok(m) if too_far(&m) => skipped.push((id, Skip::OutOfReach)),
            Ok(m) => candidates.push((id, start, m)),
            Err(skip) => skipped.push((id, skip)),
        }
    }
    if candidates.is_empty() {
        if !skipped.is_empty() && skipped.iter().all(|(_, s)| matches!(s, Skip::Locked | Skip::Frozen)) {
            let rim = skipped.iter().any(|(_, s)| matches!(s, Skip::Locked));
            let frozen = skipped.iter().any(|(_, s)| matches!(s, Skip::Frozen));
            return Err(refuse(match (rim, frozen) {
                (_, false) => "the selected Form points are the Form Surface's fixed rim, which Pull does not move; select guide points inside it",
                (false, true) => "the selected Form points are frozen, which Pull does not move; unfreeze them first",
                (true, true) => {
                    "the selected Form points are frozen or on the Form Surface's fixed rim, which Pull does not move; unfreeze the frozen ones, or select guide points inside the rim"
                }
            }));
        }
        if skipped.iter().any(|(_, s)| matches!(s, Skip::OutOfReach)) {
            return Err(nowhere(&skipped));
        }
        let occluded = skipped.iter().any(|(_, s)| matches!(s, Skip::Occluded));
        return Err(refuse(match (&lines, occluded) {
            (Some(_), true) => "no line through the selected Form points meets the picked faces before another face of the target",
            (Some(_), false) => "no line through the selected Form points meets the target",
            (None, _) => "no selected Form point reaches the target",
        }));
    }

    // Where each walk starts: the offset off the foot on the point's side of it, or the
    // crossing's side the offset lies on.
    // (a walk: the point, where it is, how it is pulled, where the walk begins, and the place
    // on or next to the target its way to a landing is looked along from)
    let mut walks: Vec<(usize, Vec3, Aim, Vec3, Vec3)> = Vec::new();
    match &lines {
        None => {
            let probes: Vec<Option<Vec3>> = candidates.iter().map(|(_, start, m)| side_probe(*start, m.foot, on)).collect();
            let probed: Vec<Vec3> = probes.iter().flatten().copied().collect();
            let mut sides = measuring.sides(&probed)?.into_iter();
            let on_feet: Vec<Vec3> = candidates.iter().zip(&probes).filter(|(_, q)| q.is_none()).map(|((_, _, m), _)| m.foot).collect();
            let mut on_normals = measuring.normals(&on_feet)?.into_iter();
            for ((id, start, m), probe) in candidates.iter().zip(&probes) {
                let (side, normal) = match probe {
                    Some(_) => match sides.next().flatten() {
                        Some(side) => (side, None),
                        None => {
                            skipped.push((*id, Skip::Unclassified));
                            continue;
                        }
                    },
                    None => (Side::On, on_normals.next().flatten()),
                };
                match first_guess(*start, m.foot, side, normal, args.offset, on) {
                    Ok(guess) => walks.push((*id, *start, Aim::Nearest, guess, m.foot)),
                    Err(_) => skipped.push((*id, Skip::NoNormal)),
                }
            }
        }
        Some(_) => {
            for (id, start, m) in &candidates {
                let Some((face, u)) = m.line else { continue };
                let begin = if args.offset == 0.0 {
                    Some(m.foot)
                } else if open {
                    let normal = body.face_normal_at(face, m.foot).ok().flatten();
                    sheet_line_start(*start, m.foot, u, normal, on)
                } else {
                    let Some(probes) = line_probes(m.foot, u, on) else {
                        skipped.push((*id, Skip::NoDirection));
                        continue;
                    };
                    let sides = measuring.sides(&probes)?;
                    match (sides.first().copied().flatten(), sides.get(1).copied().flatten()) {
                        (Some(ahead), Some(behind)) => line_start(m.foot, u, ahead, behind, args.offset, on),
                        _ => {
                            skipped.push((*id, Skip::Unclassified));
                            continue;
                        }
                    }
                };
                match begin {
                    Some(begin) => walks.push((*id, *start, Aim::Line(u), begin, begin)),
                    None => skipped.push((*id, Skip::Touching)),
                }
            }
        }
    }
    let begins: Vec<Start> = walks.iter().map(|&(_, _, aim, point, _)| Start { point, aim }).collect();
    // A walk's measurements cannot fail: what fails them (a stop) is kept and returned here.
    let mut failed = None;
    let landings = land(&begins, args.offset, landing_tolerance, |points| measuring.probes(points, &mut failed));
    if let Some(failed) = failed {
        return Err(failed);
    }
    let landings = landings.map_err(|e| refuse(e.to_string()))?;
    check_stopped()?;
    let mut pulled: Vec<Pulled> = Vec::new();
    for ((id, start, aim, _, from), landing) in walks.into_iter().zip(landings) {
        match landing {
            Landing::At(landed) => {
                if largest_move(&[start], &[landed]) > reach {
                    skipped.push((id, Skip::OutOfReach));
                } else if open && args.offset != 0.0 && measuring.crossed(start, landed)? {
                    // The walk found its place across the sheet (behind another wall of it): the
                    // point keeps its side, so it has no place at the offset.
                    skipped.push((id, Skip::AcrossSheet));
                } else if !open && args.offset != 0.0 && measuring.crossed(from, landed)? {
                    // A walk measures only where it stops. Along a line its steps can be long
                    // (Newton's, or a grazing line's doubled ones), and a point pulled to its
                    // nearest place begins the offset off its foot: either can pass a part of
                    // the target thinner than that (a wall), and find a place at the offset
                    // behind it. Between the target where the point meets it (its foot, or the
                    // line's crossing) and that place the way went through the target: in
                    // front of it there is no place at the offset, and behind it is not where
                    // the point is pulled to.
                    skipped.push((id, Skip::ThroughTarget));
                } else if held(form, id, start, landed, landing_tolerance)? {
                    // (it was counted as pulled, and the edit left it where it was)
                    skipped.push((id, Skip::MirrorPlane));
                } else {
                    pulled.push(Pulled { id, start, aim, landed });
                }
            }
            Landing::Missed(distance) => skipped.push((id, Skip::Unreachable(distance))),
            Landing::Unmeasured => skipped.push((id, Skip::Unmeasured)),
        }
    }
    if pulled.is_empty() {
        return Err(nowhere(&skipped));
    }
    let moved = moved_points(form, &pulled)?;
    if surface && moved.len() > MAX_SURFACE_POINTS {
        return Err(refuse(format!(
            "a surface Pull moves at most {MAX_SURFACE_POINTS} points at once, symmetry partners included ({} here); select fewer, or pull control points",
            moved.len()
        )));
    }

    let setting = Setting { surface, tolerance, offset: args.offset, raise: args.clearance };
    let (next, clearance) = place(form, &mut pulled, &moved, &measuring, setting)?;
    let vertices: Vec<usize> = pulled.iter().map(|p| p.id).collect();
    let controls = next.control_positions();
    let landed: &[Vec3] = if surface { &next.surface.vertices } else { &controls };
    let finals: Vec<Vec3> = vertices.iter().map(|&i| landed.get(i).copied().ok_or_else(|| refuse("invalid Form point"))).collect::<Result<_>>()?;
    let reached: Vec<f64> =
        measuring.measure(&finals)?.into_iter().zip(&finals).filter_map(|(p, &q)| p.and_then(|p| signed_distance(q, p))).map(|d| d.value).collect();
    let largest_move = largest_move(&pulled.iter().map(|p| p.start).collect::<Vec<_>>(), &finals);
    // The edit is installed only now, with all of it measured: a pull that was stopped anywhere
    // on the way leaves the Form as it was.
    check_stopped()?;
    *form = next;
    let mut reply = form.inspect();
    let told = params::PullReply {
        pulled: vertices.len(),
        points: finals.iter().map(|&p| p.into()).collect(),
        vertices,
        skipped: skipped.len(),
        skipped_points: skipped.iter().map(|(id, why)| why.told(*id)).collect(),
        largest_move,
        offset: args.offset,
        distance: (reached.len() == finals.len())
            .then(|| [reached.iter().copied().fold(f64::INFINITY, f64::min), reached.iter().copied().fold(f64::NEG_INFINITY, f64::max)]),
        clearance,
    };
    reply["pull"] = serde_json::to_value(told).map_err(|e| refuse(format!("Pull could not tell its result: {e}")))?;
    Ok(reply)
}

/// Why the selected points were not pulled, in words.
fn reasons(skipped: &[(usize, Skip)]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, why) in skipped {
        let words = match why {
            Skip::Unmeasured => "the target could not be measured",
            Skip::NoDirection => "the line has no direction",
            Skip::NoCrossing => "the line meets no face",
            Skip::Occluded => "another face of the target lies in front",
            Skip::OutOfReach => "out of reach",
            Skip::Unclassified => "the target's inside could not be told",
            Skip::Touching => "the line only touches the target",
            Skip::NoNormal => "the target has no normal there",
            Skip::Unreachable(_) => "no place at that offset (a gap too narrow, or a line along a face)",
            Skip::ThroughTarget => "the way passes through the target before it comes to that offset",
            Skip::AcrossSheet => "the place at that offset lies across the surface body",
            Skip::MirrorPlane => "the place at that offset is straight off the mirror plane the point stays on",
            Skip::Locked => "a point of the Form Surface's fixed rim",
            Skip::Frozen => "a frozen point (unfreeze it to pull it)",
        };
        *counts.entry(words).or_insert(0) += 1;
    }
    counts.into_iter().map(|(words, n)| format!("{n} point(s): {words}")).collect::<Vec<_>>().join("; ")
}

/// Point `id` and its symmetry partners, lowest id first, each where an edit puts it that sends
/// the point to `to` in the Form's frame; a point alone without symmetry.
fn partners(form: &crate::forms_prototype::Form, id: usize, to: Vec3) -> Result<Vec<(usize, Vec3)>> {
    let targets = partner_targets(&form.cage, form.symmetry.as_ref(), id, to).map_err(|e| refuse(e.to_string()))?;
    Ok(targets.into_iter().collect())
}

/// Whether the Form's symmetry holds point `id` at `from` on its way to `to` (places in the
/// world). An edit that sends a point of the mirror plane off the plane puts it back on it, so
/// the point goes only as far as the plane lets it; where that is nowhere (the way is straight
/// off the plane, to within `within`), the edit leaves the point where it is, and it is not
/// pulled. Never without symmetry, never for a point with a partner, which goes where it is
/// sent, and never for a point whose place is on the plane.
fn held(form: &crate::forms_prototype::Form, id: usize, from: Vec3, to: Vec3, within: f64) -> Result<bool> {
    if form.symmetry.is_none() {
        return Ok(false);
    }
    let ends = partners(form, id, form.placement.local_point(to))?;
    Ok(ends.into_iter().any(|(end, at)| {
        let at = form.world_point(at);
        end == id && largest_move(&[to], &[at]) > within && largest_move(&[from], &[at]) <= within
    }))
}

/// The Form points a pull moves: the pulled ones and their symmetry partners.
fn moved_points(form: &crate::forms_prototype::Form, pulled: &[Pulled]) -> Result<BTreeSet<usize>> {
    let mut moved = BTreeSet::new();
    for p in pulled {
        moved.extend(partners(form, p.id, Vec3::ZERO)?.into_iter().map(|(id, _)| id));
    }
    Ok(moved)
}

/// What a pull was asked for, beside its points.
#[derive(Clone, Copy)]
struct Setting {
    /// Points on the evaluated Form land; otherwise control points do.
    surface: bool,
    /// The fit tolerance of an edit to derived faces.
    tolerance: Option<f64>,
    offset: f64,
    /// Raise the points where the Form between them does not keep the offset.
    raise: bool,
}

/// Work nobody waits for any more ends here.
fn check_stopped() -> Result<()> {
    if solidcraft_kernel::stop_token().is_some_and(|token| token.is_cancelled()) {
        return Err(refuse("Pull was stopped"));
    }
    Ok(())
}

/// The error of a kernel call that failed: the stop where the work was stopped (a stop fails
/// the kernel's calls too), else a refusal with `message`.
fn stopped_or(message: String) -> EngineError {
    check_stopped().err().unwrap_or_else(|| refuse(message))
}

/// The Form with the pulled points placed, and how its evaluated surface stands against the
/// target (the reply's `clearance`). Where the part the pull moves does not keep the offset the
/// points are raised. The search's own word on whether its raises are enough is not taken: the
/// Form with them is judged again, and they stay unless that measures a place that still misses
/// the offset. So raises that leave the offset unproved stay too, with the verdict `unproven`.
/// `pulled` ends where the points are placed.
fn place(
    form: &crate::forms_prototype::Form,
    pulled: &mut [Pulled],
    moved: &BTreeSet<usize>,
    target: &Target<'_>,
    setting: Setting,
) -> Result<(crate::forms_prototype::Form, params::PullClearance)> {
    let edited = |pulled: &[Pulled], before: Option<&crate::forms_prototype::Form>| -> Result<crate::forms_prototype::Form> {
        let vertices: Vec<usize> = pulled.iter().map(|p| p.id).collect();
        let positions: Vec<[f64; 3]> = pulled.iter().map(|p| p.landed.into()).collect();
        let mut next = form.clone();
        if let Some(before) = before {
            next.share_surface_response(before);
        }
        edit_with_derived_fit(&mut next, setting.tolerance, |form| {
            if setting.surface { form.set_surface(&vertices, &positions, true) } else { form.set(&vertices, &positions, true) }
        })?;
        Ok(next)
    };
    let mut next = edited(pulled, None)?;
    if form.hierarchy.is_some() || form.matching.is_some() || form.profile.is_some() {
        let told = params::PullNotMeasured {
            verdict: params::PullVerdict::NotMeasured,
            reached: false,
            reason: params::PullReason::FormKind,
            offset: setting.offset,
        };
        return Ok((next, params::PullClearance::NotMeasured(told)));
    }
    let want = Want { offset: setting.offset, tolerance: CLEARANCE_TOLERANCE };
    let mut looks = MAX_LOOKS;
    // What the pull moves: the points, their partners, and whatever else the edit moved.
    let points: Vec<usize> = moved.iter().copied().collect();
    let region = |next: &crate::forms_prototype::Form| -> Result<Vec<usize>> {
        let also = form.cage.points.iter().zip(&next.cage.points).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i);
        let all: BTreeSet<usize> = points.iter().copied().chain(also).collect_btree_set();
        cage_of(next).moved_faces(&all.into_iter().collect::<Vec<_>>()).map_err(|e| refuse(e.to_string()))
    };
    let body = target.body;
    // `None` where the kernel fails on the Form or the target: nothing is told then.
    let stands = |form: &crate::forms_prototype::Form, faces: &[usize], looks: &mut usize| -> Result<Option<Clearance>> {
        let found = body.form_clearance(&cage_of(form), faces, want, looks).ok();
        check_stopped()?;
        Ok(found)
    };
    let mut faces = region(&next)?;
    let mut found = stands(&next, &faces, &mut looks)?;
    let mut kept_raises: Vec<f64> = Vec::new();
    let mut rounds = 0;
    let mut tried = None;
    if setting.raise && found.is_some_and(|f| matches!(f.answer, Answer::Broken | Answer::Unproven(Why::WorkLimit))) {
        // A search or an edit that fails only ends the raising: the points stay where the pull
        // placed them. A stop ends the pull.
        let search = levers(&next, pulled, target, setting).ok().and_then(|(ways, raises)| {
            let cap = MAX_RAISE.max(2.0 * setting.offset.abs());
            Some((body.form_raises(&cage_of(&next), &faces, want, &raises, cap, &mut looks).ok()?, ways))
        });
        check_stopped()?;
        if let Some((search, ways)) = search {
            rounds = search.rounds;
            let mut higher = pulled.to_vec();
            let landed: Vec<Vec3> = pulled.iter().map(|p| p.landed).collect();
            for (p, at) in higher.iter_mut().zip(raised(&landed, &ways, &search.raises)) {
                p.landed = at;
            }
            let largest = search.raises.iter().copied().fold(0.0, f64::max);
            // A raise that passes a surface body would end on its other side: none is made.
            let mut across = false;
            if target.open && largest > 0.0 {
                for (p, higher) in pulled.iter().zip(&higher) {
                    across = across || target.crossed(p.landed, higher.landed)?;
                }
            }
            if across {
                tried = Some(params::PullTried { minimum: None, largest_raise: largest });
            } else if largest > 0.0
                && let Ok(form) = edited(&higher, Some(&next))
            {
                let around = region(&form)?;
                match stands(&form, &around, &mut looks)? {
                    Some(with) if with.answer != Answer::Broken => {
                        kept_raises = search.raises.into_iter().filter(|&r| r > 1e-9).collect();
                        (found, next, faces) = (Some(with), form, around);
                        pulled.copy_from_slice(&higher);
                    }
                    with => {
                        tried = Some(params::PullTried { minimum: with.and_then(|w| w.least).map(|(d, _)| d), largest_raise: largest });
                    }
                }
            }
        }
    }
    let moved: BTreeSet<usize> = faces.into_iter().collect_btree_set();
    let rest: Vec<usize> = (0..next.cage.faces.len()).filter(|f| !moved.contains(f)).collect();
    let rest = if rest.is_empty() { None } else { Some(standing(stands(&next, &rest, &mut looks)?)) };
    let clearance = params::PullMeasured {
        standing: standing(found),
        offset: setting.offset,
        tolerance: CLEARANCE_TOLERANCE,
        rounds,
        raised: kept_raises.len(),
        largest_raise: kept_raises.iter().copied().fold(0.0, f64::max),
        looks: MAX_LOOKS - looks,
        rest,
        tried,
    };
    Ok((next, params::PullClearance::Measured(Box::new(clearance))))
}

/// How a part of the Form stands, for the reply.
fn standing(found: Option<Clearance>) -> params::PullStanding {
    use params::{PullReason as Reason, PullVerdict as Verdict};
    let Some(found) = found else {
        return params::PullStanding { verdict: Verdict::Unproven, reached: false, minimum: None, at: None, reason: Some(Reason::Failed) };
    };
    let (verdict, reason) = match found.answer {
        Answer::Kept => (Verdict::Kept, None),
        Answer::Broken => (Verdict::Broken, None),
        Answer::Unproven(Why::WorkLimit) => (Verdict::Unproven, Some(Reason::WorkLimit)),
        Answer::Unproven(Why::TargetSurface) => (Verdict::Unproven, Some(Reason::TargetSurface)),
        Answer::Unproven(Why::TargetTolerance) => (Verdict::Unproven, Some(Reason::TargetTolerance)),
        Answer::Unproven(Why::Side) => (Verdict::Unproven, Some(Reason::Side)),
        Answer::Unproven(Why::Sheet) => (Verdict::NotMeasured, Some(Reason::Sheet)),
    };
    params::PullStanding {
        verdict,
        reached: found.answer == Answer::Kept,
        minimum: found.least.map(|(d, _)| d),
        at: found.least.map(|(_, at)| at.into()),
        reason,
    }
}

/// The Form's cage and its place, as the kernel takes them.
fn cage_of(form: &crate::forms_prototype::Form) -> FormCage {
    let cage = &form.cage;
    FormCage {
        points: cage.points.clone(),
        placement: (form.placement.origin, form.placement.axes),
        faces: cage.faces.clone(),
        edges: cage.edge_creases.iter().map(|c| (c.edge, c.sharpness)).collect(),
        vertices: cage.vertex_creases.iter().map(|c| (c.vertex, c.sharpness)).collect(),
    }
}

/// Points and how far each goes.
type Moves = Vec<(usize, Vec3)>;

/// The raises of the pulled points: the way of each, and how the controls move a millimetre of it.
/// A point goes straight on from where it landed, along its line or the way the target's distance
/// grows (into the material for a negative offset), and its symmetry partners with it. Control
/// points move as told; surface points move their controls through the inverse of the edit that
/// placed them.
fn levers(placed: &crate::forms_prototype::Form, pulled: &[Pulled], target: &Target<'_>, setting: Setting) -> Result<(Vec<Vec3>, Vec<Moves>)> {
    let landed: Vec<Start> = pulled.iter().map(|p| Start { point: p.landed, aim: p.aim }).collect();
    let mut failed = None;
    let ways = raise_ways(&landed, setting.offset, |points| target.probes(points, &mut failed));
    if let Some(failed) = failed {
        return Err(failed);
    }
    let ways = ways.map_err(|e| refuse(e.to_string()))?;
    let ways: Vec<Vec3> = ways.into_iter().map(Option::unwrap_or_default).collect();
    let inverse =
        if setting.surface { Some(placed.surface_inverse().ok_or_else(|| refuse("the pulled points do not move one by one"))?) } else { None };
    let inverse = inverse.as_ref().map(|(vertices, shares)| (*vertices, shares.as_slice()));
    // Where the point and its partners stand with the point at rest and a millimetre on its way:
    // what the edit does with them, so a point on the mirror plane keeps only what the plane
    // leaves of its way.
    let stand =
        |id: usize, to: Vec3| -> Result<Moves> { Ok(partners(placed, id, to)?.into_iter().map(|(id, at)| (id, placed.world_point(at))).collect()) };
    let mut raises = Vec::with_capacity(pulled.len());
    for (p, &way) in pulled.iter().zip(&ways) {
        raises.push(lever(&stand(p.id, Vec3::ZERO)?, &stand(p.id, placed.local_vector(way))?, inverse));
    }
    Ok((ways, raises))
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use cad_geom::det::DetMath;
    use serde_json::{Value, json};
    use solidcraft_geom::prelude::*;
    use solidcraft_kernel::api::record::Vec3;

    /// Signed distance from `p` to the axis-aligned box `[lo, hi]`, worked out here from the box
    /// alone: outside, the length of the overshoot; inside, minus the distance to the nearest
    /// face.
    fn box_sdf(p: Vec3, lo: [f64; 3], hi: [f64; 3]) -> f64 {
        let c = [p.x, p.y, p.z];
        let over: Vec<f64> = (0..3).map(|i| (lo[i] - c[i]).max(c[i] - hi[i]).max(0.0)).collect();
        let outside = over.iter().map(|o| o * o).sum::<f64>().sqrt();
        if outside > 0.0 { outside } else { -(0..3).map(|i| (c[i] - lo[i]).min(hi[i] - c[i])).fold(f64::INFINITY, f64::min) }
    }
    /// Distance from `p` to a Z cylinder of radius `r` between `z0` and `z1`, from outside.
    fn cylinder_gap(p: Vec3, r: f64, z0: f64, z1: f64) -> f64 {
        let radial = (p.x.det_hypot(p.y) - r).max(0.0);
        let axial = (z0 - p.z).max(p.z - z1).max(0.0);
        radial.det_hypot(axial)
    }
    fn session_with_box(corner: [f64; 3], size: f64) -> Session {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":size,"width":size,"height":size,"corner":corner,"operation":"new","body_name":"Target"})).unwrap();
        s
    }
    fn surface_points(s: &Session, ids: &[usize]) -> Vec<Vec3> {
        let f = s.forms_prototype.as_ref().unwrap();
        ids.iter().map(|&i| f.surface.vertices[i]).collect()
    }
    /// The evaluated Form's limit points at subdivision `level` and one more (its placement is the
    /// identity).
    fn dense(s: &Session, level: usize) -> Vec<Vec3> {
        s.forms_prototype.as_ref().unwrap().cage.refined(level).unwrap().refined(1).unwrap().limit_vertices().unwrap()
    }
    /// The smallest signed distance of those points from the box, by the box's own formula.
    fn densest(s: &Session, level: usize, lo: [f64; 3], hi: [f64; 3]) -> f64 {
        dense(s, level).into_iter().map(|p| box_sdf(p, lo, hi)).fold(f64::INFINITY, f64::min)
    }
    /// The minimum the reply tells, checked against the box's own distance: that of the place told,
    /// which lies on the Form (next to a dense point), with no dense point lower.
    fn told(s: &Session, level: usize, lo: [f64; 3], hi: [f64; 3], clearance: &Value) -> f64 {
        let minimum = clearance["minimum"].as_f64().unwrap();
        let at: [f64; 3] = serde_json::from_value(clearance["at"].clone()).unwrap();
        let at = Vec3::from(at);
        assert!((box_sdf(at, lo, hi) - minimum).abs() < 1e-6, "{clearance}");
        assert!(dense(s, level).into_iter().any(|p| p.dist(at) < 0.3), "{clearance}");
        let lowest = densest(s, level, lo, hi);
        assert!(minimum < lowest + 0.005, "a dense point is at {lowest}: {clearance}");
        minimum
    }
    fn pull(s: &mut Session, p: Value) -> Value {
        s.execute("form.prototype.pull", &p).unwrap()["pull"].clone()
    }

    #[test]
    fn surface_points_of_a_sphere_land_on_a_smaller_box_in_one_undo_step() {
        let mut s = session_with_box([-10.0, -10.0, -10.0], 20.0);
        s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"levels":3})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let reply = s.execute("form.prototype.pull", &json!({"body":"Target","clearance":false})).unwrap();
        let ids: Vec<usize> = serde_json::from_value(reply["pull"]["vertices"].clone()).unwrap();
        assert_eq!(ids.len(), s.forms_prototype.as_ref().unwrap().logical.points.len());
        for p in surface_points(&s, &ids) {
            assert!(box_sdf(p, [-10.0; 3], [10.0; 3]).abs() < 1e-6, "{p:?} is {} mm off the box", box_sdf(p, [-10.0; 3], [10.0; 3]));
        }
        // Between the points the Form cuts into the box, and the reply says so (no "deviation 0").
        let clearance = &reply["pull"]["clearance"];
        assert!(told(&s, 4, [-10.0; 3], [10.0; 3], clearance) < -0.05, "{clearance}");
        assert_eq!(clearance["reached"], false);
        assert_eq!(reply["undo"], before["undo"].as_u64().unwrap() + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["points"], before["points"]);
    }

    #[test]
    fn an_offset_holds_over_the_whole_evaluated_form() {
        // Sphere Forms (26 and 98 points) 1 mm off a 20 mm box. Points alone keep 1 mm only where
        // they are; between them the surface comes nearer at the box's edges and corners. With
        // the clearance kept, the Form's limit surface, measured here by the box's own formula on
        // dense limit points, is at least 1 mm (less 0.005) off the box everywhere.
        let lo = [-10.0; 3];
        let hi = [10.0; 3];
        for (spans, level) in [(2, 4), (4, 3)] {
            let form = json!({"primitive":"quadball","size":40,"spans":spans,"levels":3});
            let mut points_only = session_with_box(lo, 20.0);
            points_only.execute("form.prototype.create", &form).unwrap();
            let without = pull(&mut points_only, json!({"body":"Target","offset":1.0,"clearance":false}));
            let dip = densest(&points_only, level, lo, hi);
            assert!(dip < 1.0 - 0.05, "spans {spans}: points alone already keep {dip} mm");
            assert_eq!(without["clearance"]["reached"], false);
            let mut s = session_with_box(lo, 20.0);
            s.execute("form.prototype.create", &form).unwrap();
            let with = pull(&mut s, json!({"body":"Target","offset":1.0}));
            let lowest = densest(&s, level, lo, hi);
            assert!(lowest >= 1.0 - 0.005, "spans {spans}: the Form comes to {lowest} mm: {with}");
            let clearance = &with["clearance"];
            assert_eq!(clearance["reached"], true, "{clearance}");
            let minimum = clearance["minimum"].as_f64().unwrap();
            assert!(minimum >= 1.0 - 0.005 && (minimum - lowest).abs() < 0.005, "spans {spans}: {clearance} against {lowest}");
            assert!(clearance["raised"].as_u64().unwrap() > 0, "{clearance}");
            // So do the CAD patches the Form is finished with, within their own tolerance.
            let fit = s.forms_prototype.as_ref().unwrap().cage.fit_patches(0.002).unwrap();
            for patch in &fit.patches {
                for k in 0..101 * 101 {
                    let p = patch.eval(f64::from(k / 101) / 100.0, f64::from(k % 101) / 100.0).unwrap();
                    assert!(box_sdf(p, lo, hi) >= 1.0 - 0.005 - 0.002, "spans {spans}: the CAD patch comes to {} mm", box_sdf(p, lo, hi));
                }
            }
            // The pulled points are at least the offset off; the raised ones more.
            let ids: Vec<usize> = serde_json::from_value(with["vertices"].clone()).unwrap();
            for p in surface_points(&s, &ids) {
                assert!(box_sdf(p, lo, hi) >= 1.0 - 1e-6, "{p:?}");
            }
        }
    }

    /// A 300 mm box Form whose four lowest points near the Z axis are pulled onto a plate 1 mm
    /// under it, with a pin of radius 2 standing from `pin` 11 mm up through the Form's bottom.
    fn form_over_a_plate(pin: Option<[f64; 3]>) -> (Session, Vec<usize>) {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":400,"width":400,"height":20,"corner":[-200,-200,-171],"operation":"new","body_name":"Target"}))
            .unwrap();
        if let Some(base) = pin {
            s.execute("solid.cylinder", &json!({"radius":2,"height":15,"base":base,"operation":"join","targets":["Target"]})).unwrap();
        }
        s.execute("form.prototype.create", &json!({"primitive":"box","size":300,"spans":8,"levels":1})).unwrap();
        let points = &s.forms_prototype.as_ref().unwrap().cage.points;
        let low = (0..points.len()).filter(|&i| {
            let p = points[i];
            (p.z + 150.0).abs() < 1e-6 && (-1.0..38.5).contains(&p.x) && (-1.0..38.5).contains(&p.y)
        });
        let low: Vec<usize> = low.collect();
        assert_eq!(low.len(), 4);
        (s, low)
    }

    #[test]
    fn a_pin_between_the_points_is_never_reached() {
        // The flat bottom's point on the pin's axis is 2 mm inside it.
        let (mut s, low) = form_over_a_plate(Some([14.0625, 23.4375, -154.0]));
        let reply = pull(&mut s, json!({"body":"Target","offset":1.0,"vertices":low}));
        let clearance = &reply["clearance"];
        assert_eq!((&clearance["verdict"], &clearance["reached"]), (&json!("broken"), &json!(false)), "{clearance}");
        assert!(clearance["minimum"].as_f64().unwrap() < 0.5, "{clearance}");
        assert_eq!(clearance["raised"], 0, "four points cannot lift it off the pin: {clearance}");
    }

    #[test]
    fn a_flat_fit_at_the_offset_is_reached() {
        // Nothing on the plate: the bottom is flat, exactly 1 mm off it. The rest of the Form is
        // judged on its own.
        let (mut s, low) = form_over_a_plate(None);
        let reply = pull(&mut s, json!({"body":"Target","offset":1.0,"vertices":low}));
        let clearance = &reply["clearance"];
        assert_eq!((&clearance["verdict"], &clearance["reached"]), (&json!("kept"), &json!(true)), "{clearance}");
        assert!((clearance["minimum"].as_f64().unwrap() - 1.0).abs() < 1e-6, "{clearance}");
        assert_eq!(clearance["raised"], 0);
        assert!((1..10_000).contains(&clearance["looks"].as_u64().unwrap()), "{clearance}");
        assert_eq!(clearance["rest"]["verdict"], "kept", "{clearance}");
        // Half a millimetre off a flat panel, every point pulled.
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":600,"width":600,"height":20,"corner":[-300,-300,-25],"operation":"new","body_name":"Target"}))
            .unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"plane","size":280,"spans":4,"levels":1})).unwrap();
        let reply = pull(&mut s, json!({"body":"Target","offset":0.5}));
        assert_eq!(reply["clearance"]["verdict"], "kept", "{}", reply["clearance"]);
        assert_eq!(reply["clearance"]["rest"], Value::Null, "the pull moves all of it");
    }

    #[test]
    fn the_rest_of_the_form_is_judged_apart() {
        // A pin under the far side of the Form's bottom: the four pulled points do not move the
        // Form there, so what they shape keeps the offset and the rest does not.
        let (mut s, low) = form_over_a_plate(Some([-120.0, -120.0, -154.0]));
        let clearance = pull(&mut s, json!({"body":"Target","offset":1.0,"vertices":low}))["clearance"].clone();
        assert_eq!(clearance["verdict"], "kept", "{clearance}");
        assert_eq!(clearance["rest"]["verdict"], "broken", "{clearance}");
        let at: [f64; 3] = serde_json::from_value(clearance["rest"]["at"].clone()).unwrap();
        assert!(at[0] < -100.0 && at[1] < -100.0, "{clearance}");
    }

    #[test]
    fn a_negative_offset_is_reached_only_inside() {
        // Balls pulled 1 mm into a 20 mm box. With 26 points the Form pokes out between them; what
        // is said to be reached is at least 1 mm deep everywhere, on a dense look at the Form.
        let (lo, hi) = ([-10.0; 3], [10.0; 3]);
        for (spans, level) in [(2, 4), (4, 3)] {
            let mut s = session_with_box(lo, 20.0);
            s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"spans":spans,"levels":2})).unwrap();
            let without = pull(&mut s, json!({"body":"Target","offset":-1.0,"clearance":false}));
            let highest = dense(&s, level).into_iter().map(|p| box_sdf(p, lo, hi)).fold(f64::NEG_INFINITY, f64::max);
            assert!(highest > -0.9, "{highest}");
            assert_eq!(without["clearance"]["verdict"], "broken", "{}", without["clearance"]);
            s.execute("form.prototype.undo", &json!({})).unwrap();
            let with = pull(&mut s, json!({"body":"Target","offset":-1.0}));
            let highest = dense(&s, level).into_iter().map(|p| box_sdf(p, lo, hi)).fold(f64::NEG_INFINITY, f64::max);
            let clearance = &with["clearance"];
            assert_eq!(clearance["reached"], highest <= -1.0 + 0.005, "{highest}: {clearance}");
            assert_eq!(clearance["verdict"], "kept", "{highest}: {clearance}");
        }
    }

    #[test]
    fn raises_that_do_not_reach_are_dropped() {
        // One corner of an 18 mm box Form pulled 1 mm off a 20 mm box around it: the rest of what
        // it moves stays 1.4 mm inside, whatever the corner does.
        let mut s = session_with_box([-10.0; 3], 20.0);
        s.execute("form.prototype.create", &json!({"primitive":"box","size":18,"spans":8,"levels":2})).unwrap();
        let reply = pull(&mut s, json!({"body":"Target","offset":1.0,"vertices":[0]}));
        let clearance = &reply["clearance"];
        assert_eq!((&clearance["verdict"], &clearance["raised"]), (&json!("broken"), &json!(0)), "{clearance}");
        let corner = surface_points(&s, &[0])[0];
        assert!((box_sdf(corner, [-10.0; 3], [10.0; 3]) - 1.0).abs() < 1e-6, "the point stays where it was pulled: {corner:?}");
    }

    #[test]
    fn a_mirrored_form_is_not_raised_past_its_offset() {
        // A box off to +X inside a mirrored ball: raises up to the cap, and no more clearance than
        // asked for, over both sides.
        let (lo, hi) = ([4.0, -6.0, -6.0], [16.0, 6.0, 6.0]);
        let form = |s: &mut Session| {
            s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"levels":3})).unwrap();
            s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        };
        let mut s = session_with_box(lo, 12.0);
        form(&mut s);
        let reply = pull(&mut s, json!({"body":"Target","offset":1.0}));
        assert_eq!(reply["clearance"]["verdict"], "kept", "{}", reply["clearance"]);
        assert!((0.995..=1.01).contains(&told(&s, 4, lo, hi, &reply["clearance"])), "{}", reply["clearance"]);
        assert!(densest(&s, 4, lo, hi) >= 0.995);
        // All points selected is the same pull as none.
        let mut all = session_with_box(lo, 12.0);
        form(&mut all);
        let ids: Vec<usize> = (0..26).collect();
        let selected = pull(&mut all, json!({"body":"Target","offset":1.0,"vertices":ids}));
        assert_eq!(selected, reply);
    }

    #[test]
    fn a_partner_that_runs_into_the_target_is_seen() {
        // The box is on the side of the partners: the point at +X is pulled along X onto a plate
        // far out, its mirror image follows into a block on the other side. What the pull moves
        // is both sides.
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":80,"height":80,"corner":[30,-40,-40],"operation":"new","body_name":"Target"})).unwrap();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[-30,-5,-5],"operation":"join","targets":["Target"]})).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"quadball","size":30,"spans":4,"levels":2})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let points = &s.forms_prototype.as_ref().unwrap().cage.points;
        let tip = (0..points.len()).max_by(|&i, &j| points[i].x.total_cmp(&points[j].x)).unwrap();
        let reply = pull(&mut s, json!({"body":"Target","offset":1.0,"vertices":[tip],"direction":[1,0,0],"clearance":false}));
        let p = surface_points(&s, &[tip])[0];
        assert!((p.x - 29.0).abs() < 1e-6, "{p:?}");
        let clearance = &reply["clearance"];
        assert_eq!(clearance["verdict"], "broken", "{clearance}");
        let at: [f64; 3] = serde_json::from_value(clearance["at"].clone()).unwrap();
        assert!(at[0] < -19.0, "the partner's side is the one that misses: {clearance}");
    }

    #[test]
    fn a_preview_tells_what_the_pull_found_and_a_stopped_one_is_an_error() {
        let mut s = session_with_box([-10.0; 3], 20.0);
        s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"levels":2})).unwrap();
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        let request = json!({"pull":{"body":"Target","offset":1.0,"max_distance":8.0,"clearance":false}});
        let reply = s.execute("form.prototype.tool.preview", &request).unwrap();
        assert_eq!(reply["pull"]["clearance"]["verdict"], "broken", "{}", reply["pull"]);
        assert!(reply["pull"]["pulled"].as_u64().unwrap() > 0);
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let stop = solidcraft_kernel::Stop::new();
        stop.stop();
        let stopped = stop.within(|| s.execute("form.prototype.tool.preview", &request)).unwrap_err();
        assert!(stopped.to_string().contains("Pull was stopped"), "{stopped}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
    }

    /// The same pull stopped at one after another of the kernel's checks, from the first to past
    /// the last: each time it is the error "Pull was stopped" with the Form as it was, never a
    /// pull that goes on with points that only look unmeasured, and never an edit left behind.
    #[test]
    fn a_pull_stopped_at_any_check_is_that_error_and_leaves_the_form() {
        let request = json!({"body":"Target","offset":1.0,"max_distance":8.0});
        let fresh = || {
            let mut s = session_with_box([-10.0; 3], 20.0);
            s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"levels":2})).unwrap();
            s
        };
        let before = fresh().forms_prototype.as_ref().unwrap().inspect();
        let whole = pull(&mut fresh(), request.clone());
        assert_eq!(whole["clearance"]["verdict"], "kept", "{whole}");
        let (mut checks, mut stops) = (1u64, 0);
        loop {
            let mut s = fresh();
            let (reply, stopped) = solidcraft_kernel::within_polls(checks, || s.execute("form.prototype.pull", &request));
            match reply {
                Err(e) => {
                    assert!(stopped && e.to_string().contains("Pull was stopped"), "check {checks}: {e}");
                    assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before, "check {checks}");
                    stops += 1;
                }
                Ok(reply) => {
                    assert!(!stopped, "check {checks}: a stopped pull answered {}", reply["pull"]);
                    assert_eq!(reply["pull"], whole);
                    break;
                }
            }
            checks += 1 + checks / 2;
        }
        // (the first measurement, the sides, the walk, the proof, the raises and the rest)
        assert!(stops >= 12, "{stops} stops up to check {checks}");
    }

    #[test]
    fn control_points_land_on_a_cylinder_and_an_offset_keeps_them_off_it() {
        for offset in [0.0, 1.0] {
            let mut s = Session::default();
            s.execute("solid.cylinder", &json!({"radius":10,"height":30,"base":[0,0,-15],"operation":"new","body_name":"Target"})).unwrap();
            s.execute("form.prototype.create", &json!({"primitive":"box","size":40,"levels":2})).unwrap();
            s.execute("form.prototype.pull", &json!({"body":"Target","points":"control","offset":offset,"clearance":false})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            for p in f.control_positions() {
                let gap = cylinder_gap(p, 10.0, -15.0, 15.0);
                assert!((gap - offset).abs() < 1e-6, "offset {offset}: {p:?} is {gap} mm off the cylinder");
            }
        }
    }

    #[test]
    fn at_the_inner_corner_of_an_l_points_keep_the_offset_from_every_face() {
        // An L: a 20 x 20 x 10 box without the quadrant x > 0, y > 0. A control point
        // 1 mm off: by hand, the only place in z = 0 1 mm from both inner faces (x = 0, y = 0)
        // and farther from every other face is (1, 1, 0), for the inside point at the corner,
        // the outside point in the notch and the inside point whose nearest point is the corner
        // edge.
        for (vertex, at) in [(0, [-0.3, -0.4, 0.0]), (1, [0.5, 0.3, 0.0]), (2, [0.0, -5.0, 0.0])] {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length":20,"width":20,"height":10,"corner":[-10,-10,-5],"operation":"new","body_name":"Target"}))
                .unwrap();
            s.execute("solid.box", &json!({"length":11,"width":11,"height":12,"corner":[0,0,-6],"operation":"cut","targets":["Target"]})).unwrap();
            s.execute("form.prototype.create", &json!({"primitive":"box","size":1,"levels":0})).unwrap();
            s.execute("form.prototype.set_vertices", &json!({"vertices":[vertex],"positions":[at]})).unwrap();
            let reply = pull(&mut s, json!({"body":"Target","vertices":[vertex],"points":"control","offset":1,"clearance":false}));
            let p = s.forms_prototype.as_ref().unwrap().control_positions()[vertex];
            assert!(p.dist(Vec3::new(1.0, 1.0, 0.0)) < 1e-6, "{at:?} -> {p:?}: {reply}");
            let distance = reply["distance"][0].as_f64().unwrap();
            assert!((distance - 1.0).abs() < 1e-6, "{reply}");
        }
    }

    #[test]
    fn over_an_l_the_reply_never_claims_more_than_the_form_keeps() {
        // A 98 point ball 1 mm over the L: many shallow valleys along its edges. The L's own
        // distance, worked out here (the union of two boxes: from outside, the nearer one), over
        // the Form's dense limit points.
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":20,"width":20,"height":10,"corner":[-10,-10,-5],"operation":"new","body_name":"Target"})).unwrap();
        s.execute("solid.box", &json!({"length":11,"width":11,"height":12,"corner":[0,0,-6],"operation":"cut","targets":["Target"]})).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"spans":4,"levels":3})).unwrap();
        let reply = pull(&mut s, json!({"body":"Target","offset":1.0}));
        let l = |p: Vec3| box_sdf(p, [-10.0, -10.0, -5.0], [0.0, 10.0, 5.0]).min(box_sdf(p, [-10.0, -10.0, -5.0], [10.0, 0.0, 5.0]));
        let lowest = dense(&s, 3).into_iter().map(l).fold(f64::INFINITY, f64::min);
        assert_eq!(reply["clearance"]["reached"], true, "{}", reply["clearance"]);
        assert!(lowest >= 1.0 - 0.005, "the Form comes to {lowest} mm: {}", reply["clearance"]);
    }

    #[test]
    fn a_face_in_front_of_the_picked_faces_hides_them() {
        // The box 0..60 in Z; its bottom face picked. Points above the box would reach the bottom
        // only through the material, past the top face: they are skipped as occluded, and the
        // points below land 1 mm under the bottom.
        let mut s = session_with_box([-30.0, -30.0, 0.0], 60.0);
        let body = s.model.state().bodies[0].clone();
        let bottom = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|p| p.normal().z < -0.99)).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"box","size":20,"levels":1})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let ids: Vec<usize> = (0..f.cage.points.len()).collect();
        let before = f.control_positions();
        // Lift the top of the Form above the box (z = 70), keep its bottom below.
        let top: Vec<usize> = ids.iter().copied().filter(|&i| before[i].z > 0.0).collect();
        let lifted: Vec<[f64; 3]> = top.iter().map(|&i| [before[i].x, before[i].y, 70.0]).collect();
        s.execute("form.prototype.set_vertices", &json!({"vertices":top,"positions":lifted})).unwrap();
        let reply = pull(&mut s, json!({"body":"Target","faces":[bottom],"points":"control","direction":[0,0,1],"offset":1,"clearance":false}));
        let occluded: Vec<u64> =
            reply["skipped_points"].as_array().unwrap().iter().filter(|p| p["reason"] == "occluded").map(|p| p["vertex"].as_u64().unwrap()).collect();
        assert_eq!(occluded.len(), top.len(), "{reply}");
        let after = s.forms_prototype.as_ref().unwrap().control_positions();
        for &i in &ids {
            if top.contains(&i) {
                assert!((after[i].z - 70.0).abs() < 1e-9, "{i}: {:?}", after[i]);
            } else {
                assert!((after[i].z + 1.0).abs() < 1e-9, "{i}: {:?}", after[i]);
            }
        }
        // All of them hidden: refused.
        let error = s
            .execute("form.prototype.pull", &json!({"body":"Target","faces":[bottom],"vertices":top,"points":"control","direction":[0,0,1]}))
            .unwrap_err();
        assert!(error.to_string().contains("before another face"), "{error}");
        // The Form now runs through the box (its top 70 mm up, its bottom under it): raising the
        // pulled points cannot lift that out without wrecking the Form, so they go out at most
        // 5 mm and the reply says the offset is not reached.
        let reply = pull(&mut s, json!({"body":"Target","faces":[bottom],"direction":[0,0,1]}));
        let clearance = &reply["clearance"];
        assert!(clearance["largest_raise"].as_f64().unwrap() <= 5.0 + 1e-9, "{clearance}");
        assert_eq!(clearance["reached"], false, "{clearance}");
    }

    #[test]
    fn behind_a_surface_body_a_point_keeps_its_own_side() {
        // A sheet in the plane y = 0 (x 0..10, z 0..20). Points 3 mm on either side, 1 mm off:
        // each stays on its own side (a solid's inside would send one through).
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "Line"})).unwrap();
        let line = s.execute("sketch.line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
        let line = line["created"]["curves"][0].as_str().unwrap().to_string();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("surface.extrude", &json!({"sketch": "Line", "curves": [line], "distance": 20, "body_name": "Sheet"})).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"box","size":1,"levels":0})).unwrap();
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0,1],"positions":[[5.0,-3.0,10.0],[4.0,3.0,12.0]]})).unwrap();
        let reply = pull(&mut s, json!({"body":"Sheet","vertices":[0,1],"points":"control","offset":1,"clearance":false}));
        let p = s.forms_prototype.as_ref().unwrap().control_positions();
        assert!(p[0].dist(Vec3::new(5.0, -1.0, 10.0)) < 1e-6, "{:?} {reply}", p[0]);
        assert!(p[1].dist(Vec3::new(4.0, 1.0, 12.0)) < 1e-6, "{:?} {reply}", p[1]);
        let error = s.execute("form.prototype.pull", &json!({"body":"Sheet","vertices":[0],"offset":-1})).unwrap_err();
        assert!(error.to_string().contains("surface body"), "{error}");
    }

    /// A sheet folded into a U: walls in the planes y = 0 and y = 1 (x 0..10, z 0..20), joined
    /// at x = 10. A point between the walls, 0.25 mm off the first, has no place 2 mm off the
    /// sheet on its side: 2 mm off the first wall is behind the second (it was landed there, at
    /// y = 3, where the second wall is 2 mm away). It stays and is told. A point outside the U
    /// lands 2 mm off its wall, and 0.4 mm has room between the walls.
    #[test]
    fn between_the_walls_of_a_folded_surface_body_a_point_stays_between_them() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "U"})).unwrap();
        let mut curves = Vec::new();
        for ends in [[[0, 0], [10, 0]], [[10, 0], [10, 1]], [[10, 1], [0, 1]]] {
            let line = s.execute("sketch.line", &json!({"points": ends})).unwrap();
            curves.push(line["created"]["curves"][0].as_str().unwrap().to_string());
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("surface.extrude", &json!({"sketch": "U", "curves": curves, "distance": 20, "body_name": "Sheet"})).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"box","size":1,"levels":0})).unwrap();
        let between = Vec3::new(3.0, 0.25, 10.0);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0,1],"positions":[[3.0,0.25,10.0],[3.0,-3.0,10.0]]})).unwrap();
        let reply = pull(&mut s, json!({"body":"Sheet","vertices":[0,1],"points":"control","offset":2,"clearance":false}));
        let p = s.forms_prototype.as_ref().unwrap().control_positions();
        assert_eq!(p[0], between, "{reply}");
        assert!(p[1].dist(Vec3::new(3.0, -2.0, 10.0)) < 1e-6, "{:?} {reply}", p[1]);
        assert_eq!(reply["vertices"], json!([1]), "{reply}");
        assert_eq!(reply["skipped_points"], json!([{"vertex":0,"reason":"across_sheet"}]), "{reply}");
        // Alone it is a pull that places no point, and says why.
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let error =
            s.execute("form.prototype.pull", &json!({"body":"Sheet","vertices":[0],"points":"control","offset":2,"clearance":false})).unwrap_err();
        assert!(error.to_string().contains("across the surface body"), "{error}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        // 0.4 mm off the first wall is 0.6 mm off the second: there the point goes.
        let reply = pull(&mut s, json!({"body":"Sheet","vertices":[0],"points":"control","offset":0.4,"clearance":false}));
        let p = s.forms_prototype.as_ref().unwrap().control_positions();
        assert!(p[0].dist(Vec3::new(3.0, 0.4, 10.0)) < 1e-6, "{:?} {reply}", p[0]);
    }

    /// A block whose face x = 0 stands 5 mm over a floor (z = 0, x > 0), and on the floor a wall
    /// 0.2 mm thick at x = `wall` across the line of point 0. The line leaves the block's face at
    /// z = 0.2 and rises `rise` a millimetre: 1 mm over the floor is 0.8 / `rise` along x, behind
    /// the wall. Before the wall the line is 0.2 + `rise` x over the floor and `wall` - x from
    /// the wall, so never farther from the target than (0.2 + `rise` `wall`) / (1 + `rise`),
    /// which is under 1 mm: on the line there is no place at the offset before it passes through
    /// the target. The point stays and is told. Point 1, on a line beside the wall, lands 1 mm
    /// over the floor.
    fn line_towards_a_wall(rise: f64, from: f64, wall: f64) {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":5,"width":20,"height":10,"corner":[-5,-10,-5],"operation":"new","body_name":"Target"})).unwrap();
        s.execute("solid.box", &json!({"length":40,"width":20,"height":5,"corner":[0,-10,-5],"operation":"join","targets":["Target"]})).unwrap();
        s.execute("solid.box", &json!({"length":0.2,"width":4,"height":5,"corner":[wall,-2,0],"operation":"join","targets":["Target"]})).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"box","size":1,"levels":0})).unwrap();
        let stays = Vec3::new(from, 0.0, 0.2 + rise * from);
        let positions = json!([[stays.x, stays.y, stays.z], [stays.x, 5.0, stays.z]]);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0,1],"positions":positions})).unwrap();
        let request = json!({"body":"Target","vertices":[0,1],"points":"control","direction":[1.0,0.0,rise],"offset":1,"clearance":false});
        let reply = pull(&mut s, request);
        let p = s.forms_prototype.as_ref().unwrap().control_positions();
        assert_eq!(p[0], stays, "{reply}");
        assert_eq!(reply["skipped_points"], json!([{"vertex":0,"reason":"offset_unreachable"}]), "{reply}");
        // (within the landing's tolerance of the offset, so within that over the rise along x)
        assert!((p[1].z - 1.0).abs() < 1e-6 && (p[1].x - 0.8 / rise).abs() < 1e-4 && p[1].y == 5.0, "{:?} {reply}", p[1]);
        assert_eq!(reply["vertices"], json!([1]), "{reply}");
        // Alone it is a pull that places no point, and says why.
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let request = json!({"body":"Target","vertices":[0],"points":"control","direction":[1.0,0.0,rise],"offset":1,"clearance":false});
        let error = s.execute("form.prototype.pull", &request).unwrap_err().to_string();
        assert!(error.contains("passes through the target"), "{error}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
    }

    /// A floor with a shelf 2 mm over it, 0.2 mm thick: a point in the gap, 0.5 mm over the floor,
    /// has no place 5 mm off the body there. Its first place, 5 mm off its foot on the floor, is
    /// above the shelf, and the walk found the place 5 mm over the shelf from there (the point
    /// was landed at z = 7.2, through the shelf). It stays; a point over the shelf goes there.
    #[test]
    fn a_point_in_a_gap_is_not_pulled_through_the_wall_over_it() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":40,"width":40,"height":5,"corner":[-20,-20,-5],"operation":"new","body_name":"Target"})).unwrap();
        s.execute("solid.box", &json!({"length":5,"width":40,"height":2.2,"corner":[-20,-20,0],"operation":"join","targets":["Target"]})).unwrap();
        s.execute("solid.box", &json!({"length":40,"width":40,"height":0.2,"corner":[-20,-20,2],"operation":"join","targets":["Target"]})).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"box","size":1,"levels":0})).unwrap();
        let stays = Vec3::new(5.0, 0.0, 0.5);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0,1],"positions":[[5.0, 0.0, 0.5], [5.0, 5.0, 10.0]]})).unwrap();
        let reply = pull(&mut s, json!({"body":"Target","vertices":[0,1],"points":"control","offset":5,"clearance":false}));
        let p = s.forms_prototype.as_ref().unwrap().control_positions();
        assert_eq!(p[0], stays, "{reply}");
        assert_eq!(reply["skipped_points"], json!([{"vertex":0,"reason":"offset_unreachable"}]), "{reply}");
        assert!(p[1].dist(Vec3::new(5.0, 5.0, 7.2)) < 1e-6, "{:?} {reply}", p[1]);
        assert_eq!(reply["vertices"], json!([1]), "{reply}");
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let error = s
            .execute("form.prototype.pull", &json!({"body":"Target","vertices":[0],"points":"control","offset":5,"clearance":false}))
            .unwrap_err()
            .to_string();
        assert_eq!(
            error,
            "no selected Form point can be placed 5 mm off the target: 1 point(s): the way passes through the target before it comes to that offset"
        );
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
    }

    /// A line that grazes the floor (it rises 0.04 a millimetre) is walked in doubled steps: from
    /// x = 5 the wall is at 15 and the place at 20, and one of the steps passed the wall (the
    /// point was landed behind it, at (20, 0, 1)).
    #[test]
    fn a_grazing_line_pull_does_not_pass_through_a_wall_of_the_target() {
        line_towards_a_wall(0.04, 5.0, 15.0);
    }

    /// A line that rises 0.1 a millimetre is walked in Newton's steps, 0.7 / 0.1 mm long where
    /// the floor is nearest: from x = 2 the wall is at 5 and the place at 8, one step on (the
    /// point was landed there).
    #[test]
    fn a_slanting_line_pull_does_not_pass_through_a_wall_of_the_target() {
        line_towards_a_wall(0.1, 2.0, 5.0);
    }

    /// The Reach is how far a point may go to where it lands, not how far it is from the target.
    /// Over the top of a box at z = 0, 2 mm off it: a point at z = 3 goes 1 mm and is within a
    /// Reach of 1.5 mm (it was skipped, being 3 mm from the box); a point at z = 4.5 would go
    /// 2.5 mm and stays. 4 mm off: a point at z = 1 would go 3 mm and stays (it was pulled, being
    /// 1 mm from the box).
    #[test]
    fn the_reach_is_how_far_a_point_goes() {
        let mut s = session_with_box([-10.0, -10.0, -20.0], 20.0);
        s.execute("form.prototype.create", &json!({"primitive":"box","size":1,"levels":0})).unwrap();
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0,1],"positions":[[0.0,0.0,3.0],[2.0,0.0,4.5]]})).unwrap();
        let request = json!({"body":"Target","vertices":[0,1],"points":"control","offset":2,"max_distance":1.5,"clearance":false});
        let reply = pull(&mut s, request);
        let p = s.forms_prototype.as_ref().unwrap().control_positions();
        assert!(p[0].dist(Vec3::new(0.0, 0.0, 2.0)) < 1e-6, "{:?} {reply}", p[0]);
        assert_eq!(p[1], Vec3::new(2.0, 0.0, 4.5), "{reply}");
        assert_eq!(reply["skipped_points"], json!([{"vertex":1,"reason":"out_of_reach"}]), "{reply}");
        assert!((reply["largest_move"].as_f64().unwrap() - 1.0).abs() < 1e-6, "{reply}");
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[0.0,0.0,1.0]]})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let request = json!({"body":"Target","vertices":[0],"points":"control","offset":4,"max_distance":1.5,"clearance":false});
        let error = s.execute("form.prototype.pull", &request).unwrap_err().to_string();
        assert!(error.contains("within 1.5 mm of where it is") && error.contains("out of reach"), "{error}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        // A point 10 mm over the box would go 8 mm to be 2 mm off it: it is not walked at all,
        // and the refusal is the same.
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[0.0,0.0,10.0]]})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let request = json!({"body":"Target","vertices":[0],"points":"control","offset":2,"max_distance":1.5,"clearance":false});
        let error = s.execute("form.prototype.pull", &request).unwrap_err().to_string();
        assert_eq!(error, "no selected Form point can be placed 2 mm off the target within 1.5 mm of where it is: 1 point(s): out of reach");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
    }

    /// A Form Surface's rim is fixed to its source face: an edit leaves those points where they
    /// are. A pull of all its points moves the one guide inside the rim and tells the eight rim
    /// points as staying (they were told as pulled, at their old places); a pull of rim points
    /// alone is refused (it was a pull of one point that moved nothing and left no undo step).
    #[test]
    fn the_fixed_rim_of_a_form_surface_is_not_pulled() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":8,"width":8,"height":1,"corner":[-4,-4,-1],"body_name":"Support"})).unwrap();
        s.execute("solid.box", &json!({"length":8,"width":8,"height":1,"corner":[-4,-4,5],"operation":"new","body_name":"Target"})).unwrap();
        let body = s.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        s.execute("form.surface", &json!({"body":"Support","face":top,"segments":[2,2],"partition":false})).unwrap();
        let rim = [0, 1, 2, 3, 5, 6, 7, 8];
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let error = s.execute("form.prototype.pull", &json!({"body":"Target","vertices":[0, 2],"points":"control"})).unwrap_err();
        assert!(error.to_string().contains("fixed rim"), "{error}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        let points = s.forms_prototype.as_ref().unwrap().control_positions();
        // A Form Surface's guides are its surface's points, with the same ids: pulled as surface
        // points (the default) they are the same points, and the rim is the same rim.
        let as_surface = s.execute("form.prototype.tool.begin", &json!({})).and_then(|_| {
            let preview = s.execute("form.prototype.tool.preview", &json!({"pull":{"body":"Target"}}));
            s.execute("form.prototype.tool.cancel", &json!({})).and(preview)
        });
        let reply = pull(&mut s, json!({"body":"Target","points":"control"}));
        assert_eq!(as_surface.unwrap()["pull"], reply);
        assert_eq!(reply["vertices"], json!([4]), "{reply}");
        assert_eq!((reply["pulled"].as_u64(), reply["skipped"].as_u64()), (Some(1), Some(8)), "{reply}");
        let told: Vec<Value> = rim.iter().map(|v| json!({"vertex":v,"reason":"locked"})).collect();
        assert_eq!(reply["skipped_points"], json!(told), "{reply}");
        // The guide in the middle goes up to the target's underside at z = 5; the rim stays.
        let after = s.forms_prototype.as_ref().unwrap().control_positions();
        assert!((after[4].z - 5.0).abs() < 1e-6 && (points[4].z).abs() < 1e-9, "{:?} -> {:?}", points[4], after[4]);
        for v in rim {
            assert_eq!(after[v], points[v], "rim point {v}");
        }
        assert_eq!(reply["clearance"]["reason"], "form_kind", "{reply}");
        // A frozen guide with rim points: both named.
        s.execute("form.prototype.freeze", &json!({"vertices":[4]})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let error = s.execute("form.prototype.pull", &json!({"body":"Target","vertices":[0, 4],"points":"control"})).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the selected Form points are frozen or on the Form Surface's fixed rim, which Pull does not move; unfreeze the frozen ones, or select guide points inside the rim"
        );
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
    }

    /// A flat 3 by 3 grid Form, 10 mm square on z = 0, under a plate whose underside is at z = 5,
    /// mirrored about its YZ plane when `mirrored`; with its points as they are.
    fn grid_under_a_plate(mirrored: bool) -> (Session, Vec<Vec3>) {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":40,"width":40,"height":2,"corner":[-20,-20,5],"operation":"new","body_name":"Target"})).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[10,10,1],"segments":[2,2,1],"levels":1})).unwrap();
        if mirrored {
            s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        }
        let points = s.forms_prototype.as_ref().unwrap().control_positions();
        assert_eq!(points.len(), 9);
        assert!(points.iter().all(|p| p.z == 0.0 && p.x.abs() <= 5.0 && p.y.abs() <= 5.0), "{points:?}");
        (s, points)
    }
    /// The point of `points` at (x, y, 0).
    fn at(points: &[Vec3], x: f64, y: f64) -> usize {
        points.iter().position(|p| p.dist(Vec3::new(x, y, 0.0)) < 1e-9).unwrap()
    }
    /// Straight up onto the plate.
    fn on_the_plate(before: Vec3, after: Vec3) -> bool {
        after.dist(Vec3::new(before.x, before.y, 5.0)) < 1e-6
    }

    /// Edits leave a frozen point where it is, so Pull leaves it out as it does the fixed rim:
    /// the others move, it stays, and it is told as staying. The rest of the reply is that of the
    /// same pull without it on a Form with nothing frozen, which installs the same Form: it tells
    /// the installed Form. (A frozen point was measured, landed and told as pulled while the edit
    /// left it; a pull of all points even placed the whole Form, the frozen point with it.)
    #[test]
    fn a_frozen_point_is_not_pulled() {
        let (mut s, points) = grid_under_a_plate(false);
        let middle = at(&points, 0.0, 0.0);
        s.execute("form.prototype.freeze", &json!({"vertices":[middle]})).unwrap();
        let others: Vec<usize> = (0..9).filter(|&i| i != middle).collect();
        let (mut plain, _) = grid_under_a_plate(false);
        let without = pull(&mut plain, json!({"body":"Target","vertices":others,"points":"control"}));
        let reply = pull(&mut s, json!({"body":"Target","points":"control"}));
        let after = s.forms_prototype.as_ref().unwrap().control_positions();
        assert_eq!(after[middle], points[middle]);
        for &i in &others {
            assert!(on_the_plate(points[i], after[i]), "{i}: {:?} -> {:?}", points[i], after[i]);
        }
        assert_eq!(reply["vertices"], json!(others), "{reply}");
        assert_eq!((reply["pulled"].as_u64(), reply["skipped"].as_u64()), (Some(8), Some(1)), "{reply}");
        assert_eq!(reply["skipped_points"], json!([{"vertex":middle,"reason":"frozen"}]), "{reply}");
        assert_eq!(after, plain.forms_prototype.as_ref().unwrap().control_positions());
        for key in ["vertices", "points", "pulled", "largest_move", "distance", "clearance"] {
            assert_eq!(reply[key], without[key], "{key}: {reply} against {without}");
        }
    }

    /// A pull of frozen points only has nothing to move: refused, with words that name
    /// unfreezing, and the Form and its Undo as they were.
    #[test]
    fn a_pull_of_frozen_points_only_is_refused() {
        let (mut s, points) = grid_under_a_plate(false);
        let ids = [at(&points, 0.0, 0.0), at(&points, 5.0, 0.0)];
        s.execute("form.prototype.freeze", &json!({"vertices":ids})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let error = s.execute("form.prototype.pull", &json!({"body":"Target","vertices":ids,"points":"control"})).unwrap_err();
        assert_eq!(error.to_string(), "the selected Form points are frozen, which Pull does not move; unfreeze them first");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
    }

    /// With symmetry a point and its mirror partner freeze together. Neither is pulled, nor
    /// chosen to lead its pair: both stay and are told as staying; the other pairs and the
    /// points of the mirror plane go onto the plate.
    #[test]
    fn with_symmetry_a_frozen_pair_is_not_pulled() {
        let (mut s, points) = grid_under_a_plate(true);
        let (left, right) = (at(&points, -5.0, 0.0), at(&points, 5.0, 0.0));
        s.execute("form.prototype.freeze", &json!({"vertices":[left]})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().frozen, [left, right].into());
        let reply = pull(&mut s, json!({"body":"Target","points":"control"}));
        let after = s.forms_prototype.as_ref().unwrap().control_positions();
        assert_eq!((after[left], after[right]), (points[left], points[right]));
        for i in (0..9).filter(|&i| i != left && i != right) {
            assert!(on_the_plate(points[i], after[i]), "{i}: {:?} -> {:?}", points[i], after[i]);
        }
        // One point of each of the two other pairs, and the three of the plane.
        assert_eq!((reply["pulled"].as_u64(), reply["skipped"].as_u64()), (Some(5), Some(2)), "{reply}");
        let pulled: Vec<usize> = serde_json::from_value(reply["vertices"].clone()).unwrap();
        assert!(!pulled.contains(&left) && !pulled.contains(&right), "{reply}");
        let mut frozen = [left, right];
        frozen.sort_unstable();
        let told: Vec<Value> = frozen.iter().map(|v| json!({"vertex":v,"reason":"frozen"})).collect();
        assert_eq!(reply["skipped_points"], json!(told), "{reply}");
    }

    /// On a refined Form an edit holds a frozen finer point that a moved coarse point would carry
    /// along. Pull leaves the frozen one out and moves the coarse one onto the plate; the frozen
    /// one stays exactly, and the reply tells where the coarse one is in the installed Form. (The
    /// Form between the points is not measured on a refined Form.)
    #[test]
    fn on_a_refined_form_a_frozen_finer_point_stays_and_the_coarse_one_is_pulled() {
        let (mut s, _) = grid_under_a_plate(false);
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let h = f.hierarchy.as_ref().unwrap();
        // A coarse control and the finer one that follows it most.
        let (coarse, fine, follows) = h
            .controls
            .iter()
            .filter(|(_, level)| **level == 0)
            .flat_map(|(&c, _)| {
                let basis = h.basis(c).unwrap();
                h.controls.iter().filter(|(_, level)| **level == 1).map(move |(&v, _)| (c, v, basis.points[v].x)).collect::<Vec<_>>()
            })
            .max_by(|a, b| a.2.total_cmp(&b.2))
            .unwrap();
        assert!(follows > 0.1, "{follows}");
        let (points, cage) = (f.control_positions(), f.cage.points.clone());
        s.execute("form.prototype.freeze", &json!({"vertices":[fine]})).unwrap();
        let reply = pull(&mut s, json!({"body":"Target","vertices":[coarse, fine],"points":"control"}));
        let f = s.forms_prototype.as_ref().unwrap();
        let after = f.control_positions();
        assert_eq!((after[fine], f.cage.points[fine]), (points[fine], cage[fine]));
        assert!(on_the_plate(points[coarse], after[coarse]), "{:?} -> {:?}", points[coarse], after[coarse]);
        assert_eq!(reply["vertices"], json!([coarse]), "{reply}");
        let landed = after[coarse];
        assert_eq!(reply["points"], json!([[landed.x, landed.y, landed.z]]), "{reply}");
        assert_eq!(reply["skipped_points"], json!([{"vertex":fine,"reason":"frozen"}]), "{reply}");
        assert_eq!(reply["clearance"]["reason"], "form_kind", "{reply}");
    }

    #[test]
    fn with_symmetry_one_point_of_each_pair_is_pulled_and_partners_follow() {
        // Mirror about the Form's YZ plane, a box off to +X: with no points given, each pair
        // follows its point nearer the box, so the +X side lands on it (not halfway).
        let lo = [4.0, -6.0, -6.0];
        let hi = [16.0, 6.0, 6.0];
        let mut s = session_with_box(lo, 12.0);
        s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"levels":3})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let rest = surface_points(&s, &(0..26).collect::<Vec<_>>());
        let reply = pull(&mut s, json!({"body":"Target","clearance":false}));
        let f = s.forms_prototype.as_ref().unwrap();
        let side: Vec<usize> = (0..f.cage.points.len()).filter(|&i| f.cage.points[i].x > 1e-6).collect();
        let plane: Vec<usize> = (0..f.cage.points.len()).filter(|&i| f.cage.points[i].x.abs() <= 1e-6).collect();
        assert_eq!((side.len(), plane.len()), (9, 8));
        let pulled: Vec<usize> = serde_json::from_value(reply["vertices"].clone()).unwrap();
        for &i in &side {
            assert!(pulled.contains(&i), "{i} not pulled: {reply}");
        }
        for p in surface_points(&s, &side) {
            assert!(box_sdf(p, lo, hi).abs() < 1e-6, "{p:?}");
        }
        // The points on the mirror plane stay on it, and the box is 4 mm off the plane. Each goes
        // as far as the plane lets it: in the plane to beside its place on the box, 4 mm from
        // the box. They are pulled (each moves), and `distance` tells how far the pulled points
        // are from the target: from 0 to those 4 mm.
        assert_eq!((reply["pulled"].as_u64(), reply["skipped"].as_u64()), (Some(17), Some(0)), "{reply}");
        for (p, &i) in surface_points(&s, &plane).into_iter().zip(&plane) {
            assert!(p.x.abs() < 1e-9 && (box_sdf(p, lo, hi) - 4.0).abs() < 1e-6 && p.dist(rest[i]) > 1.0, "{i}: {:?} -> {p:?}", rest[i]);
        }
        let reached: [f64; 2] = serde_json::from_value(reply["distance"].clone()).unwrap();
        assert!(reached[0].abs() < 1e-6 && (reached[1] - 4.0).abs() < 1e-6, "{reply}");
        let points = &s.forms_prototype.as_ref().unwrap().cage.points;
        for (i, p) in points.iter().enumerate() {
            let image = Vec3::new(-p.x, p.y, p.z);
            assert!(points.iter().map(|q| q.dist(image)).fold(f64::INFINITY, f64::min) < 1e-9, "point {i} lost its mirror image");
        }
        // A box the plane cuts in half: the nearest point of it to a point on the plane is on the
        // plane, so those points are pulled too and land on the box.
        let (lo, hi) = ([-6.0; 3], [6.0; 3]);
        let mut s = session_with_box(lo, 12.0);
        s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"levels":3})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let reply = pull(&mut s, json!({"body":"Target","clearance":false}));
        assert_eq!((reply["pulled"].as_u64(), reply["skipped"].as_u64()), (Some(17), Some(0)), "{reply}");
        for p in surface_points(&s, &plane) {
            assert!(p.x.abs() < 1e-9 && box_sdf(p, lo, hi).abs() < 1e-6, "{p:?}");
        }
    }

    #[test]
    fn a_point_the_mirror_plane_lets_go_nowhere_is_not_pulled() {
        // A box of 4 mm, mirrored about its YZ plane, beside a block that begins at x = 4. The
        // place on the block of the plane's point (0, 2, 2) is (4, 2, 2), straight off the
        // plane: the plane leaves the point nothing of that way, and the edit would leave it
        // where it is. It is told as staying, and is no pulled point (it was counted as one).
        let mut s = session_with_box([4.0, -6.0, -6.0], 12.0);
        s.execute("form.prototype.create", &json!({"primitive":"box","size":4,"segments":[2,1,1],"levels":0})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let rest = s.forms_prototype.as_ref().unwrap().cage.points.clone();
        let at = |p: [f64; 3]| rest.iter().position(|q| q.dist(Vec3::from(p)) < 1e-9).unwrap();
        let (held, free) = (at([0.0, 2.0, 2.0]), at([2.0, 2.0, 2.0]));
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let alone = json!({"body":"Target","vertices":[held],"points":"control","clearance":false});
        let error = s.execute("form.prototype.pull", &alone).unwrap_err();
        assert_eq!(
            error.to_string(),
            "no selected Form point can be placed 0 mm off the target: 1 point(s): the place at that offset is straight off the mirror plane the point stays on"
        );
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        // With a point of the +X side it stays, and that one goes to the block with its image.
        let reply = pull(&mut s, json!({"body":"Target","vertices":[held, free],"points":"control","clearance":false}));
        assert_eq!(reply["vertices"], json!([free]), "{reply}");
        assert_eq!(reply["skipped_points"], json!([{"vertex":held,"reason":"mirror_plane"}]), "{reply}");
        let after = &s.forms_prototype.as_ref().unwrap().cage.points;
        assert_eq!(after[held], rest[held]);
        assert!(after[free].dist(Vec3::new(4.0, 2.0, 2.0)) < 1e-6, "{:?}", after[free]);
        assert!(after[at([-2.0, 2.0, 2.0])].dist(Vec3::new(-4.0, 2.0, 2.0)) < 1e-6);
    }

    #[test]
    fn the_surface_point_limit_counts_partners_and_only_the_points_that_reach() {
        // 296 points (spans 7). With mirror symmetry the +X side alone is under 256, but with its
        // partners it is not: refused with its own words.
        let mut s = session_with_box([30.0, -5.0, -5.0], 10.0);
        s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"spans":7,"levels":1})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.points.len(), 296);
        let side: Vec<usize> = (0..f.cage.points.len()).filter(|&i| f.cage.points[i].x > -1e-6).collect();
        assert!(side.len() < 256);
        let error = s.execute("form.prototype.pull", &json!({"body":"Target","vertices":side})).unwrap_err();
        assert!(error.to_string().contains("symmetry partners included"), "{error}");
        // Without symmetry, all 296 selected but only those within reach move: allowed.
        let mut s = session_with_box([30.0, -5.0, -5.0], 10.0);
        s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"spans":7,"levels":1})).unwrap();
        let reply = pull(&mut s, json!({"body":"Target","max_distance":20.0,"clearance":false}));
        let pulled = reply["pulled"].as_u64().unwrap();
        assert!(pulled > 0 && pulled < 256, "{pulled}");
        assert_eq!(reply["skipped"].as_u64().unwrap() + pulled, 296);
    }

    #[test]
    fn lines_faces_and_reach_choose_where_points_land() {
        // Straight down onto the top face only: x and y stay, z becomes the top.
        let mut s = session_with_box([-30.0, -30.0, -40.0], 60.0);
        s.execute("form.prototype.create", &json!({"primitive":"box","size":20,"levels":2})).unwrap();
        let body = s.model.state().bodies[0].clone();
        let top = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().control_positions();
        pull(&mut s, json!({"body":"Target","faces":[top],"points":"control","direction":[0,0,-2],"offset":0.5,"clearance":false}));
        for (a, b) in before.iter().zip(s.forms_prototype.as_ref().unwrap().control_positions()) {
            assert!((b.x - a.x).abs() < 1e-9 && (b.y - a.y).abs() < 1e-9 && (b.z - 20.5).abs() < 1e-9, "{a:?} -> {b:?}");
        }

        // Along the Form's own normals onto a concentric sphere: every control lands on it.
        let mut s = Session::default();
        s.execute("solid.sphere", &json!({"radius":8,"operation":"new","body_name":"Target"})).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"levels":2})).unwrap();
        pull(&mut s, json!({"body":"Target","points":"control","direction":"normal","clearance":false}));
        for p in s.forms_prototype.as_ref().unwrap().control_positions() {
            assert!((p.len() - 8.0).abs() < 1e-6, "{p:?}");
        }

        // Only points within reach move; the rest stay where they were.
        let mut s = session_with_box([-10.0, -10.0, 15.0], 20.0);
        s.execute("form.prototype.create", &json!({"primitive":"box","size":20,"levels":2})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().control_positions();
        let reply = pull(&mut s, json!({"body":"Target","points":"control","max_distance":5.5,"clearance":false}));
        assert_eq!(reply["pulled"], 9);
        assert_eq!(reply["skipped_points"].as_array().unwrap().iter().filter(|p| p["reason"] == "out_of_reach").count(), 17);
        let after = s.forms_prototype.as_ref().unwrap().control_positions();
        for (a, b) in before.iter().zip(&after) {
            if a.z > 9.0 { assert!((b.z - 15.0).abs() < 1e-9, "{a:?} -> {b:?}") } else { assert_eq!(a, b) }
        }
    }

    #[test]
    fn refusals_leave_the_form_unchanged() {
        let mut s = session_with_box([100.0, 100.0, 100.0], 10.0);
        s.execute("form.prototype.create", &json!({"primitive":"box","size":20,"levels":1})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        for (bad, says) in [
            (json!({"body":"Nowhere"}), "missing"),
            (json!({"body":"Target","faces":[99]}), "faces"),
            (json!({"body":"Target","faces":[0,0]}), "faces"),
            (json!({"body":"Target","faces":[]}), "empty list of target faces"),
            (json!({"body":"Target","vertices":[]}), "empty list of Form points"),
            (json!({"body":"Target","vertices":[0,0]}), "distinct"),
            (json!({"body":"Target","vertices":[999]}), "invalid"),
            (json!({"body":"Target","offset":2000}), "offset"),
            (json!({"body":"Target","max_distance":0}), "max_distance"),
            (json!({"body":"Target","max_distance":10}), "no selected Form point"),
            (json!({"body":"Target","direction":[0,0,0]}), "direction"),
            (json!({"body":"Target","direction":[0,0,1]}), "no line"),
        ] {
            let error = s.execute("form.prototype.pull", &bad).unwrap_err().to_string();
            assert!(error.contains(says), "{bad}: {error}");
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before, "{bad}");
        }
        let mut empty = Session::default();
        assert!(empty.execute("form.prototype.pull", &json!({"body":"Target"})).is_err());
    }

    #[test]
    fn a_previewed_pull_applies_as_one_edit_and_cancels_cleanly() {
        let mut s = session_with_box([-10.0, -10.0, -10.0], 20.0);
        s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"levels":2})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"pull":{"body":"Target","offset":2,"clearance":false}})).unwrap();
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["points"], before["points"]);
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"pull":{"body":"Target","offset":2,"clearance":false}})).unwrap();
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.inspect()["undo"], before["undo"].as_u64().unwrap() + 1);
        for p in f.surface.vertices.iter() {
            assert!((box_sdf(*p, [-10.0; 3], [10.0; 3]) - 2.0).abs() < 1e-6, "{p:?}");
        }
    }
}
