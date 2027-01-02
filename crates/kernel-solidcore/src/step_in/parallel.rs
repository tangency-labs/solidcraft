//! Bounded desktop preparation of independent imported bodies, collected in file order.
use cad_geom::det::DetMath;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use solidcore_step::tessellated;

use super::p21::{Entity, Param};
use super::{Body, Exchange, IDENTITY, KernelError, M4, Units};

pub(super) struct Job {
    pub source: Source,
    /// Where the body goes (its instance's placement in the assembly).
    pub placement: M4,
    pub check_mesh: bool,
    /// The import's one solid, with cores to spare: its read may share its own work out
    /// ([`smlib_part`]). Off where solids are shared out between the workers already: a large one's
    /// read then takes only the cores the others leave free ([`Spare`]).
    pub alone: bool,
}

/// What a job places: a solid item to read from the file (and orient), or a part an earlier
/// instance of the same item already read and oriented.
pub(super) enum Source {
    Item {
        item: u64,
        units: Units,
    },
    /// Same as [`Self::Item`], keeping `0.69.0`'s solid reading of closed-shell
    /// `SHELL_BASED_SURFACE_MODEL` entities for designs saved before #35269.
    LegacyItem {
        item: u64,
        units: Units,
    },
    Oriented(Arc<Part>),
}

impl Source {
    /// The solid item to read from the file; `None` for a part already read.
    fn item(&self) -> Option<u64> {
        match self {
            Self::Item { item, .. } | Self::LegacyItem { item, .. } => Some(*item),
            Self::Oriented(_) => None,
        }
    }
}

/// A solid item read and oriented where the file defines it, placed by each of its instances.
#[derive(Clone)]
pub(super) struct Part {
    pub body: Body,
    /// The shells are closed.
    pub closed: bool,
    /// Faces the file had.
    pub file_faces: usize,
    /// The file face of each kernel face.
    pub face_origin: Vec<u64>,
    /// The number each kernel face has in the order the file lists the shells in, where that is
    /// another one than the body's ([`crate::ImportedBody::face_numbers`]).
    pub face_numbers: Option<Vec<usize>>,
    /// No B-rep could be made of the whole solid, and this is why: the body is a surface body of
    /// the faces that read ([`surface_part`]).
    pub refused: Option<String>,
    /// SMLib edges the export split because only sheet faces use them more than twice (each once).
    pub split_edges: usize,
}

/// A prepared instance.
pub(super) struct Made {
    /// The part, placed.
    pub body: Body,
    /// Faces the mesher missed (counted when the job asked).
    pub missing: usize,
    pub part: Arc<Part>,
    /// This job read the item: what the read repaired and the faces it left out.
    pub read: Option<Vec<Note>>,
}

/// What reading an item noted.
pub(super) enum Note {
    /// Repaired on the way (the reader's notes).
    Repaired(String),
    /// A face left out, with the reason.
    LeftOut(String),
    /// The part's faces, sewn, fail SMLib's check: why.
    NeedsRepair(String),
    /// A face the sewing left out of a body it made of the others, a solid too (#41762).
    NotSewn(String),
}

/// What `part`'s body says of itself in its notes when it is not the whole solid, so it is never
/// open without saying why: the import's warning is cut short in the timeline. A solid says so
/// only of the faces the sewing closed it without.
fn missing_note(part: &Part, read: &[Note]) -> Option<String> {
    // Sewing can close a shell whose original topology was refused. Describe the final body.
    if let Some(why) = part.refused.as_ref().filter(|_| !part.closed) {
        return Some(format!("imported as surfaces: {why}"));
    }
    let mut left = read.iter().filter_map(|n| match n {
        Note::NotSewn(why) => Some(why),
        Note::LeftOut(why) if !part.closed => Some(why),
        Note::LeftOut(_) | Note::Repaired(_) | Note::NeedsRepair(_) => None,
    });
    let first = left.next()?;
    Some(match left.count() {
        0 => format!("faces left out: {first}"),
        more => format!("faces left out, the first of {} reasons: {first}", more + 1),
    })
}

/// Why a job made no body: the item could not be read (`read`), or its body not made.
pub(super) struct Failure {
    pub read: bool,
    pub msg: String,
}

type Prepared = std::result::Result<Made, Failure>;

/// The most threads an import reads and orients its solids on. On many-core servers the kernel's
/// own pool measured its best at or below 32 threads and slower at 64 and more (#34241), and one
/// thread per core there would start a hundred or more import threads per process.
pub(super) const MOST_WORKERS: usize = 32;

/// Threads that read and orient an import's solids: one per hardware thread, up to
/// [`MOST_WORKERS`] (one in the browser). The solids in memory at once stay bounded whatever the
/// count, by the batch of at most `MAX_WINDOW` jobs and the queue's two-window work-ahead limit.
pub(super) fn workers() -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::available_parallelism().map_or(1, |n| n.get().min(MOST_WORKERS))
    }
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
}

/// Control-point weight of a B-spline curve entity (simple or complex), or 0 for other curves.
fn bspline_curve_weight(ex: &Exchange, e: &Entity) -> u64 {
    const MAX_CURVE_NESTING: usize = 32;
    let mut target = e;
    for _ in 0..MAX_CURVE_NESTING {
        if target.is_complex() {
            break;
        }
        match target.name() {
            "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "BOUNDED_SURFACE_CURVE" | "TRIMMED_CURVE" => {
                let Some(next) = target.params().get(1).and_then(Param::as_ref_id).and_then(|id| ex.get(id)) else {
                    break;
                };
                target = next;
            }
            _ => break,
        }
    }
    let pts = if target.is_complex() {
        target.record("B_SPLINE_CURVE").and_then(|r| r.get(1)).and_then(Param::as_list)
    } else if matches!(
        target.name(),
        "B_SPLINE_CURVE" | "B_SPLINE_CURVE_WITH_KNOTS" | "BEZIER_CURVE" | "UNIFORM_CURVE" | "QUASI_UNIFORM_CURVE" | "RATIONAL_B_SPLINE_CURVE"
    ) {
        target.params().get(2).and_then(Param::as_list)
    } else {
        None
    };
    pts.map_or(0, |list| (list.len() as u64).saturating_mul(4))
}

/// Control-point weight of a B-spline surface entity (simple or complex), or 0 for other surfaces.
fn bspline_surface_weight(e: &Entity, steps: &mut usize, max_walk: usize) -> u64 {
    let rows = if e.is_complex() {
        e.record("B_SPLINE_SURFACE").and_then(|r| r.get(2)).and_then(Param::as_list)
    } else if matches!(
        e.name(),
        "B_SPLINE_SURFACE"
            | "B_SPLINE_SURFACE_WITH_KNOTS"
            | "BEZIER_SURFACE"
            | "UNIFORM_SURFACE"
            | "QUASI_UNIFORM_SURFACE"
            | "RATIONAL_B_SPLINE_SURFACE"
    ) {
        e.params().get(3).and_then(Param::as_list)
    } else {
        None
    };
    let Some(rows) = rows else { return 0 };
    let mut count = 0u64;
    for row in rows {
        if *steps >= max_walk {
            break;
        }
        *steps += 1;
        count = count.saturating_add(row.as_list().map_or(0, |r| r.len() as u64));
    }
    count.saturating_mul(4)
}

/// Cheap, bounded estimate of the conversion cost of STEP item `#item`, used to schedule the
/// heaviest parts first on parallel workers (#25383). Accounts for face count, void count,
/// edge/loop count, B-spline curve/surface control-point counts, and tessellated facet counts.
/// Hostile or cyclic STEP references stop at a fixed visit budget and never panic.
pub(super) fn item_weight(ex: &Exchange, item: u64) -> u64 {
    const MAX_WALK: usize = 65_536;
    let Some(root) = ex.get(item) else { return 0 };
    if tessellated::is_item(root) {
        let size =
            |e: &Entity| e.params().iter().take(MAX_WALK).fold(0u64, |acc, param| acc.saturating_add(param.as_list().map_or(1, |l| l.len() as u64)));
        if !tessellated::is_faced(root) {
            return size(root);
        }
        let faces = root.params().get(1).and_then(Param::as_list).unwrap_or_default().iter().take(MAX_WALK);
        return faces.filter_map(Param::as_ref_id).filter_map(|id| ex.get(id)).map(size).fold(0, u64::saturating_add);
    }
    let mut steps = 0usize;
    let mut shells: Vec<u64> = Vec::new();
    let mut direct_faces: Vec<u64> = Vec::new();
    let mut is_voids = false;
    let p = root.params();
    fn push_shell_list(shells: &mut Vec<u64>, steps: &mut usize, list: &[Param], max_walk: usize) {
        for param in list {
            if *steps >= max_walk {
                break;
            }
            *steps += 1;
            if let Some(id) = param.as_ref_id() {
                shells.push(id);
            }
        }
    }
    match root.name() {
        "MANIFOLD_SOLID_BREP" | "FACETED_BREP" => {
            if let Some(s) = p.get(1).and_then(Param::as_ref_id) {
                shells.push(s);
            }
        }
        "BREP_WITH_VOIDS" => {
            is_voids = true;
            if let Some(s) = p.get(1).and_then(Param::as_ref_id) {
                shells.push(s);
            }
            if let Some(list) = p.get(2).and_then(Param::as_list) {
                push_shell_list(&mut shells, &mut steps, list, MAX_WALK);
            }
        }
        "SHELL_BASED_SURFACE_MODEL" => {
            if let Some(list) = p.get(1).and_then(Param::as_list) {
                push_shell_list(&mut shells, &mut steps, list, MAX_WALK);
            }
        }
        "CLOSED_SHELL" | "ORIENTED_CLOSED_SHELL" | "OPEN_SHELL" | "ORIENTED_OPEN_SHELL" => {
            shells.push(item);
        }
        _ => direct_faces.push(item),
    }

    let mut weight = 0u64;
    let mut seen_curves = std::collections::HashSet::new();
    let mut seen_surfaces = std::collections::HashSet::new();

    let mut visit_face = |face_id: Option<u64>| -> bool {
        if steps >= MAX_WALK {
            return false;
        }
        steps += 1;
        let Some(face) = face_id.and_then(|id| ex.get(id)) else { return steps < MAX_WALK };
        weight = weight.saturating_add(16);
        let fp = face.params();
        if let Some(surf_id) = fp.get(2).and_then(Param::as_ref_id)
            && seen_surfaces.insert(surf_id)
            && let Some(surf) = ex.get(surf_id)
        {
            weight = weight.saturating_add(bspline_surface_weight(surf, &mut steps, MAX_WALK));
            if steps >= MAX_WALK {
                return false;
            }
        }
        if let Some(bounds) = fp.get(1).and_then(Param::as_list) {
            for bound_ref in bounds {
                if steps >= MAX_WALK {
                    return false;
                }
                steps += 1;
                let Some(bound_id) = bound_ref.as_ref_id() else { continue };
                let Some(bound) = ex.get(bound_id) else { continue };
                let Some(loop_id) = bound.params().get(1).and_then(Param::as_ref_id) else { continue };
                let Some(eloop) = ex.get(loop_id) else { continue };
                let Some(edges) = eloop.params().get(1).and_then(Param::as_list) else { continue };
                weight = weight.saturating_add(edges.len() as u64);
                for oe_ref in edges {
                    if steps >= MAX_WALK {
                        return false;
                    }
                    steps += 1;
                    let Some(oe_id) = oe_ref.as_ref_id() else { continue };
                    let Some(oe) = ex.get(oe_id) else { continue };
                    let Some(ec_id) = oe.params().get(3).and_then(Param::as_ref_id) else { continue };
                    let Some(ec) = ex.get(ec_id) else { continue };
                    let Some(curve_id) = ec.params().get(3).and_then(Param::as_ref_id) else { continue };
                    if seen_curves.insert(curve_id)
                        && let Some(curve) = ex.get(curve_id)
                    {
                        weight = weight.saturating_add(bspline_curve_weight(ex, curve));
                    }
                }
            }
        }
        steps < MAX_WALK
    };

    for face_id in direct_faces {
        if !visit_face(Some(face_id)) {
            break;
        }
    }
    let mut outer_faces = 0u64;
    'shells: for (idx, shell_id) in shells.iter().copied().enumerate() {
        let Some(shell) = ex.get(shell_id) else {
            if !visit_face(None) {
                break 'shells;
            }
            continue;
        };
        let faces = match shell.name() {
            "CLOSED_SHELL" | "OPEN_SHELL" => shell.params().get(1).and_then(Param::as_list),
            "ORIENTED_CLOSED_SHELL" | "ORIENTED_OPEN_SHELL" => shell
                .params()
                .get(2)
                .and_then(Param::as_ref_id)
                .and_then(|inner| ex.get(inner))
                .and_then(|inner| inner.params().get(1))
                .and_then(Param::as_list),
            _ => None,
        };
        if let Some(faces) = faces {
            if idx == 0 {
                outer_faces = faces.len() as u64;
            }
            for f in faces {
                if !visit_face(f.as_ref_id()) {
                    break 'shells;
                }
            }
        }
    }
    if is_voids && shells.len() > 1 {
        let voids = (shells.len() - 1) as u64;
        weight = weight.saturating_add(voids.saturating_mul(outer_faces).saturating_mul(4));
    }
    weight
}

fn job_weight(ex: &Exchange, job: &Job) -> u64 {
    match &job.source {
        Source::Item { item, .. } | Source::LegacyItem { item, .. } => item_weight(ex, *item),
        Source::Oriented(_) => 0,
    }
}

/// Read and place one job's body. A file reads the same for every design: always certified,
/// whatever the design being evaluated on this thread asks for. The recent reads
/// ([`super::recent`]) are shared between designs, and the queue's threads never had a design's
/// rigor. Read with [`crate::rigor::Rigor::Fast`], a very inaccurate part got edge tolerances
/// over the most a body may have, and could then not be measured or worked on.
///
/// `spare`: the cores the import's other solids leave free, for the read of a large one
/// ([`LARGE_SOLID`]).
pub(super) fn prepare(ex: &Exchange, job: &Job, spare: Option<&Spare>) -> Prepared {
    crate::rigor::with_rigor(crate::rigor::Rigor::Certified, || prepare_certified(ex, job, spare))
}

fn prepare_certified(ex: &Exchange, job: &Job, spare: Option<&Spare>) -> Prepared {
    // On a worker thread: the span says which item of the file it reads (#22473); a part read
    // before is placed again, and the import's own span names the file's feature.
    let span = solidcraft_profile::span("import", "step.body");
    let _span = match &job.source {
        Source::Item { item, .. } | Source::LegacyItem { item, .. } => span.arg("item", format_args!("#{item}")),
        Source::Oriented(_) => span,
    };
    let (part, read) = match &job.source {
        Source::Oriented(part) => (part.clone(), None),
        Source::Item { item, units } | Source::LegacyItem { item, units } => {
            let closed_surface_models = matches!(job.source, Source::Item { .. });
            // AP242 triangles (#3924): a mesh body, as STL and 3MF bring in.
            if ex.get(*item).is_some_and(tessellated::is_item) {
                let tessellated::Tessellation { positions, triangles, left_out } =
                    tessellated::read(ex, *item, units.units.len).map_err(|msg| Failure { read: true, msg })?;
                let body = crate::mesh_body(&positions, &triangles).map_err(|e| Failure { read: true, msg: e.to_string() })?;
                let closed = body.is_closed_mesh();
                let mut part = Part { body, closed, file_faces: 0, face_origin: Vec::new(), face_numbers: None, refused: None, split_edges: 0 };
                let read: Vec<Note> = left_out.into_iter().map(|why| Note::LeftOut(format!("left out: {why}"))).collect();
                if let Some(note) = missing_note(&part, &read) {
                    part.body = part.body.with_import_note(note);
                }
                (Arc::new(part), Some(read))
            } else {
                let beside = if job.alone {
                    Some(OnKernelThread(None))
                } else {
                    spare.filter(|_| item_weight(ex, *item) >= LARGE_SOLID).map(|spare| OnKernelThread(Some(spare)))
                };
                let read = || {
                    smlib_part_mode(ex, *item, *units, closed_surface_models, beside.as_ref()).or_else(|refused| {
                        if solidcore_ops::cancel::is_cancelled() {
                            return Err(refused);
                        }
                        surface_part(ex, *item, *units, refused)
                    })
                };
                let (mut part, read) = match solidcraft_smlib::stop::token() {
                    Some(token) => solidcore_ops::cancel::within(&token, read),
                    None => read(),
                }?;
                if let Some(note) = missing_note(&part, &read) {
                    part.body = part.body.with_import_note(note);
                }
                (Arc::new(part), Some(read))
            }
        }
    };
    let body = solidcraft_profile::scope("import", "step.place", || placed(&part.body, &job.placement))
        .map_err(|e| Failure { read: false, msg: e.to_string() })?;
    // The body is planned where its instance puts it, at display tolerance, and keeps the plan:
    // its display, and that of every later instance showing it, takes that plan. Planned only
    // for this check, a part away from the origin was planned again for its display.
    let (body, missing) = if job.check_mesh {
        let body = body.keeping_plans();
        let span = solidcraft_profile::span("import", "step.mesh_check");
        let _span = match &job.source {
            Source::Item { item, .. } | Source::LegacyItem { item, .. } => span.arg("item", format_args!("#{item}")),
            Source::Oriented(_) => span,
        };
        let missing = body.unmeshed_display_faces();
        drop(_span);
        (body, missing)
    } else {
        (body, 0)
    };
    // The reader asks the box of each part it takes in ([`super::too_large_to_measure`]), one part
    // after another. Measured here, several parts' boxes are worked out at once and the body keeps
    // its own; a box that fails or is stopped here is not kept, and the reader asks again.
    if read.is_some() {
        let _ = body.exact_bounds();
    }
    Ok(Made { body, missing, part, read })
}

/// What [`heal`] did with a part.
pub(super) enum Healed {
    /// Healed: the part with its body and file faces replaced, what the import says of it, and
    /// SMLib's check of the body kept ([`crate::ToleranceHeal::check`]: `None` when it passes),
    /// and for each face of it the face of the part it was ([`crate::ToleranceHeal::face_source`]).
    Kept(Box<Part>, String, Option<crate::CheckFailure>, Vec<usize>),
    /// Nothing the heal could prove, or a result whose check is not better: the part as it was.
    NotKept,
    /// The heal could not run (the part as it was): never a reason to change it.
    CouldNotRun(KernelError),
    /// The token over the import's work stopped it (the part as it was).
    Stopped,
}

/// A part whose check fails, healed of its tolerance-scale defects
/// ([`crate::heal_tolerance_defects`]) when that can be proved and leaves the check failing
/// fewer tests: a new part, with its body and its faces' file faces (the heal only removes
/// faces) replaced. Otherwise [`Healed`] says why not. `own` is SMLib's check of `part.body`
/// when the import already ran it ([`crate::tolerance_heal::heal_given_check`]; `None`: the heal
/// runs it when it needs it).
pub(super) fn heal(part: &Part, item: u64, own: Option<&crate::CheckFailure>, ahead: Option<crate::tolerance_heal::OpsHeal>) -> Healed {
    let mut current_body = part.body.clone();
    let mut current_origin = part.face_origin.clone();
    let mut current_source: Vec<usize> = (0..part.face_origin.len()).collect();
    let mut summaries = Vec::new();
    let mut latest_check: Option<crate::CheckFailure> = own.cloned();
    let mut any_kept = false;

    let mut cusps = None;
    match crate::tolerance_heal::heal_given_check_ahead(&current_body, own, ahead, &mut cusps) {
        Ok(Some((body, heal))) => {
            let Some(origin) = heal.face_source.iter().map(|&f| current_origin.get(f).copied()).collect::<Option<Vec<u64>>>() else {
                return Healed::CouldNotRun(KernelError::Heal(crate::HealFailure::CouldNotRun(format!(
                    "the heal of item #{item} named a face the part does not have"
                ))));
            };
            summaries.push(heal.summary());
            current_body = body;
            current_origin = origin;
            current_source = heal.face_source;
            latest_check = heal.check;
            any_kept = true;
        }
        Ok(None) => {}
        Err(KernelError::Heal(crate::HealFailure::Stopped)) => return Healed::Stopped,
        Err(e) => return Healed::CouldNotRun(e),
    }

    if !any_kept || latest_check.is_some() {
        match crate::tolerance_heal::heal_curve_cusps_given_check_ahead(&current_body, latest_check.as_ref(), cusps.take()) {
            Ok(Some((body, cusp))) => {
                let Some(origin) = cusp.face_source.iter().map(|&f| current_origin.get(f).copied()).collect::<Option<Vec<u64>>>() else {
                    return Healed::CouldNotRun(KernelError::Heal(crate::HealFailure::CouldNotRun(format!(
                        "the curve cusp heal of item #{item} named a face the part does not have"
                    ))));
                };
                let Some(mapped_source) = cusp.face_source.iter().map(|&f| current_source.get(f).copied()).collect::<Option<Vec<usize>>>() else {
                    return Healed::CouldNotRun(KernelError::Heal(crate::HealFailure::CouldNotRun(format!(
                        "the curve cusp heal of item #{item} lost source face mapping"
                    ))));
                };
                summaries.push(cusp.summary());
                current_body = body;
                current_origin = origin;
                current_source = mapped_source;
                latest_check = cusp.check;
                any_kept = true;
            }
            Ok(None) => {}
            Err(KernelError::Heal(crate::HealFailure::Stopped)) => return Healed::Stopped,
            Err(e) => {
                if !any_kept {
                    return Healed::CouldNotRun(e);
                }
                if matches!(e, KernelError::Internal(_)) {
                    log::warn!(target: "step", "the curve cusp heal of item #{item} failed after stage-1 heal: {e}");
                } else {
                    log::debug!(target: "step", "the curve cusp heal of item #{item} could not run after stage-1 heal: {e}");
                }
            }
        }
    }

    if latest_check.is_some() {
        match crate::tolerance_heal::heal_periodic_seams(&current_body, latest_check.as_ref()) {
            Ok(crate::tolerance_heal::SeamHealOutcome::Healed(body, seam)) => {
                let Some(origin) = seam.face_source.iter().map(|&f| current_origin.get(f).copied()).collect::<Option<Vec<u64>>>() else {
                    return Healed::CouldNotRun(KernelError::Heal(crate::HealFailure::CouldNotRun(format!(
                        "the seam heal of item #{item} named a face the part does not have"
                    ))));
                };
                let Some(mapped_source) = seam.face_source.iter().map(|&f| current_source.get(f).copied()).collect::<Option<Vec<usize>>>() else {
                    return Healed::CouldNotRun(KernelError::Heal(crate::HealFailure::CouldNotRun(format!(
                        "the seam heal of item #{item} lost source face mapping"
                    ))));
                };
                summaries.push(seam.summary());
                current_body = *body;
                current_origin = origin;
                current_source = mapped_source;
                latest_check = seam.check;
                any_kept = true;
            }
            Ok(crate::tolerance_heal::SeamHealOutcome::Unchanged) => {}
            Err(KernelError::Heal(crate::HealFailure::Stopped)) => return Healed::Stopped,
            Err(e @ KernelError::Internal(_)) => {
                if !any_kept {
                    return Healed::CouldNotRun(e);
                }
                log::warn!(target: "step", "the periodic-seam heal of item #{item} failed after earlier heal: {e}");
            }
            Err(e) => {
                if !any_kept {
                    return Healed::CouldNotRun(e);
                }
                log::debug!(target: "step", "the periodic-seam heal of item #{item} could not run after earlier heal: {e}");
            }
        }
    }

    // What still fails may be a side narrower than twice its edge's gap, which no heal above can take:
    // they grow no tolerance.
    if let Some(own) = &latest_check {
        match crate::tolerance_heal::heal_narrow_sides(&current_body, own) {
            Ok(Some((body, narrow))) => {
                let of = |faces: &[usize]| -> Option<(Vec<u64>, Vec<usize>)> {
                    faces.iter().map(|&f| Some((*current_origin.get(f)?, *current_source.get(f)?))).collect()
                };
                let Some((origin, mapped_source)) = of(&narrow.face_source) else {
                    return Healed::CouldNotRun(KernelError::Heal(crate::HealFailure::CouldNotRun(format!(
                        "the narrow side heal of item #{item} named a face the part does not have"
                    ))));
                };
                summaries.push(narrow.summary());
                current_body = body;
                current_origin = origin;
                current_source = mapped_source;
                latest_check = narrow.check;
                any_kept = true;
            }
            Ok(None) => {}
            Err(KernelError::Heal(crate::HealFailure::Stopped)) => return Healed::Stopped,
            Err(e @ KernelError::Internal(_)) => {
                if !any_kept {
                    return Healed::CouldNotRun(e);
                }
                log::warn!(target: "step", "the narrow side heal of item #{item} failed after earlier heal: {e}");
            }
            // the part stands as the heals before left it
            Err(e) => log::debug!(target: "step", "the narrow side heal of item #{item} could not run: {e}"),
        }
    }

    // Or a short edge the first heal left, an edge beside it holding too little for its end to move.
    if let Some(own) = &latest_check {
        match crate::tolerance_heal::heal_short_edges(&current_body, own) {
            Ok(Some((body, short))) => {
                let of = |faces: &[usize]| -> Option<(Vec<u64>, Vec<usize>)> {
                    faces.iter().map(|&f| Some((*current_origin.get(f)?, *current_source.get(f)?))).collect()
                };
                let Some((origin, mapped_source)) = of(&short.face_source) else {
                    return Healed::CouldNotRun(KernelError::Heal(crate::HealFailure::CouldNotRun(format!(
                        "the short edge heal of item #{item} named a face the part does not have"
                    ))));
                };
                summaries.push(short.summary());
                current_body = body;
                current_origin = origin;
                current_source = mapped_source;
                latest_check = short.check;
                any_kept = true;
            }
            Ok(None) => {}
            Err(KernelError::Heal(crate::HealFailure::Stopped)) => return Healed::Stopped,
            Err(e @ KernelError::Internal(_)) => {
                if !any_kept {
                    return Healed::CouldNotRun(e);
                }
                log::warn!(target: "step", "the short edge heal of item #{item} failed after earlier heal: {e}");
            }
            // the part stands as the heals before left it
            Err(e) => log::debug!(target: "step", "the short edge heal of item #{item} could not run: {e}"),
        }
    }

    if !any_kept {
        return Healed::NotKept;
    }
    let healed = Part {
        body: current_body,
        closed: part.closed,
        file_faces: part.file_faces,
        face_origin: current_origin,
        face_numbers: None,
        refused: part.refused.clone(),
        split_edges: part.split_edges,
    };
    Healed::Kept(Box::new(healed), format!("healed SMLib's check failures: {}", summaries.join("; ")), latest_check, current_source)
}

/// The part's body where its instance goes: the very same body at the identity (it keeps the
/// SMLib body the read made), else its record moved there.
pub(super) fn placed(body: &Body, m: &M4) -> crate::Result<Body> {
    if *m == IDENTITY {
        return Ok(body.clone());
    }
    let mut moved = crate::ops::transform_matrix(body, *m)?.without_history();
    // A scaled copy is a new body, with no note of what the read left out.
    if let Some(note) = body.import_note.as_deref() {
        moved = moved.with_import_note(note.to_owned());
    }
    // A move keeps which shell encloses the others: a part whose SMLib form has that order proven
    // gives its copy the form at once, on this worker, rather than have it proven again by casting
    // rays when the copy is first sent to SMLib.
    let proven = body.smlib.get().is_some_and(|b| b.enclosing_shell_order_proven());
    // Shell counts are invariant under placement. Inspect the source so this test does not
    // materialize every single-shell instance's lazy record just to find it needs no form.
    if proven && body.record().regions.iter().any(|r| r.shells.len() > 1) {
        let _span = solidcraft_profile::span("import", "step.place_form");
        if let Ok(form) = solidcraft_smlib::Brep::from_record_enclosing_first(moved.record(), true) {
            moved.smlib.keep(form, moved.smlib.releases());
        }
    }
    Ok(moved)
}

/// The weight ([`item_weight`]) from which a solid of a file of several shares its read out over
/// the cores the other solids leave free ([`Spare`]). Most solids under it read in less than about
/// 40 ms on one core, and sharing their reads out gained nothing measurable (#45878).
const LARGE_SOLID: u64 = 1000;

/// The cores an import's solids leave free: its workers less its solids handed to them and not
/// done yet, less the cores taken here. Below zero while solids still wait for a worker, so a
/// large solid's read takes no core another solid could have.
pub(super) struct Spare {
    free: Mutex<isize>,
    changed: Condvar,
    /// How many times a core was taken.
    #[cfg(test)]
    pub(super) taken: std::sync::atomic::AtomicUsize,
    /// A read's own part ends only once a core was taken, however late its helpers start.
    #[cfg(test)]
    pub(super) until_taken: AtomicBool,
}

/// A core in use, free again when dropped (also by a panic).
struct InUse<'s>(&'s Spare);

impl Drop for InUse<'_> {
    fn drop(&mut self) {
        self.0.done();
    }
}

impl Spare {
    pub(super) fn new(workers: usize) -> Self {
        Self {
            free: Mutex::new(isize::try_from(workers).unwrap_or(isize::MAX)),
            changed: Condvar::new(),
            #[cfg(test)]
            taken: Default::default(),
            #[cfg(test)]
            until_taken: Default::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn free(&self) -> isize {
        *self.free.lock().unwrap()
    }

    /// `solids` more were handed to the workers.
    pub(super) fn handed(&self, solids: usize) {
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        *free = free.saturating_sub_unsigned(solids);
    }

    /// A solid is done, or a core taken is given back.
    pub(super) fn done(&self) {
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        *free = free.saturating_add(1);
        if *free > 0 {
            self.changed.notify_all();
        }
    }

    /// Runs `own`, the part of a read its own thread does, then lets go of whoever waits in
    /// [`Self::beside`] under `over` (also where `own` panics).
    fn own(&self, over: &AtomicBool, own: impl FnOnce()) {
        struct Over<'s>(&'s Spare, &'s AtomicBool);
        impl Drop for Over<'_> {
            fn drop(&mut self) {
                let _free = self.0.free.lock().unwrap_or_else(PoisonError::into_inner);
                self.1.store(true, Ordering::Relaxed);
                self.0.changed.notify_all();
            }
        }
        let _over = Over(self, over);
        own();
        #[cfg(test)]
        if self.until_taken.load(Ordering::Relaxed) {
            let free = self.free.lock().unwrap();
            let none = |_: &mut isize| self.taken.load(Ordering::Relaxed) == 0;
            drop(self.changed.wait_timeout_while(free, std::time::Duration::from_secs(60), none).unwrap());
        }
    }

    /// Waits for a free core and runs `work` on it; not at all once the read's own part is `over`.
    /// Whether it ran.
    fn beside(&self, over: &AtomicBool, work: impl FnOnce()) -> bool {
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        while *free <= 0 && !over.load(Ordering::Relaxed) {
            free = self.changed.wait(free).unwrap_or_else(PoisonError::into_inner);
        }
        if over.load(Ordering::Relaxed) {
            return false;
        }
        *free -= 1;
        #[cfg(test)]
        {
            self.taken.fetch_add(1, Ordering::Relaxed);
            self.changed.notify_all();
        }
        drop(free);
        let _core = InUse(self);
        work();
        true
    }
}

/// A read's second read and its faces' trims run on kernel threads of their own, under the
/// import's stop ([`crate::par::join_beside`]): for a file's one solid at once, for a solid of
/// several only on the cores the others leave free ([`Spare`]).
pub(super) struct OnKernelThread<'s>(pub(super) Option<&'s Spare>);

impl solidcore_step::topology::Beside for OnKernelThread<'_> {
    fn join(&self, here: &mut dyn FnMut(), there: &mut (dyn FnMut() + Send)) {
        let Some(spare) = self.0 else { return crate::par::join_beside(here, there) };
        let over = AtomicBool::new(false);
        crate::par::join_beside(
            || spare.own(&over, here),
            || {
                spare.beside(&over, there);
            },
        );
    }

    /// One after another where the stop counts its polls (polls on several threads would count
    /// in another order), else on kernel threads ([`crate::par::map_on_threads`]).
    fn each(&self, count: usize, work: &(dyn Fn(usize) + Sync)) {
        if solidcraft_smlib::stop::token().is_some_and(|t| t.counts_polls()) {
            (0..count).for_each(work);
            return;
        }
        let items: Vec<usize> = (0..count).collect();
        let over = AtomicBool::new(false);
        crate::par::map_on_threads(&items, READ_THREADS, |&i| match self.0 {
            None => work(i),
            // The first runs on the core the solid has already, and does whatever no other did:
            // one that got no core by then finds nothing left to do.
            Some(spare) if i == 0 => spare.own(&over, || work(i)),
            Some(spare) => {
                if !spare.beside(&over, || work(i)) {
                    work(i);
                }
            }
        });
    }
}

/// Whether a solid's read shares its own work out ([`OnKernelThread`]): `asked` to, with workers
/// to spare, under a stop that does not count its polls.
pub(super) fn reads_beside(asked: bool) -> bool {
    asked && workers() >= 2 && !solidcraft_smlib::stop::token().is_some_and(|t| t.counts_polls())
}

/// The most threads a read makes its faces' trims on ([`OnKernelThread::each`]).
const READ_THREADS: usize = 8;

/// A solid item read with the STEP reader into its schema 4 record, then into SMLib as given,
/// and brought back as a body: the part SMLib made of the file. A solid the reader or SMLib
/// refuses fails with the reason ([`surface_part`] then imports what it can of it).
///
/// `beside`: its second read and its faces' trims are worked out together on kernel threads
/// ([`OnKernelThread`]); without it, and where the stop counts its polls, one after another, so
/// nothing is worked out ahead that no core is free for.
#[cfg(test)]
pub(super) fn smlib_part(ex: &Exchange, item: u64, units: Units, alone: bool) -> std::result::Result<(Part, Vec<Note>), Failure> {
    smlib_part_mode(ex, item, units, true, alone.then_some(&OnKernelThread(None)))
}

/// [`smlib_part`] choosing whether closed-shell `SHELL_BASED_SURFACE_MODEL` entities stay closed
/// surface bodies (`closed_surface_models == true`) or keep the legacy solid reading (`false`)
/// for designs saved before #35269.
pub(super) fn smlib_part_mode(
    ex: &Exchange,
    item: u64,
    units: Units,
    closed_surface_models: bool,
    beside: Option<&OnKernelThread<'_>>,
) -> std::result::Result<(Part, Vec<Note>), Failure> {
    let _span = solidcraft_profile::span("import", "step.read_solid").arg("item", format_args!("#{item}"));
    let mut solid = match beside.filter(|_| reads_beside(true)) {
        None => solidcore_step::topology::read_solid_with(ex, item, units, &solidcraft_smlib::pcurves::SmlibImportTrims),
        Some(beside) => solidcore_step::topology::read_solid_with_beside(ex, item, units, &solidcraft_smlib::pcurves::SmlibImportTrims, beside),
    }
    .map_err(|msg| Failure { read: true, msg })?;
    drop(_span);
    if !closed_surface_models
        && solid.sheet
        && ex.get(item).is_some_and(|e| e.name() == "SHELL_BASED_SURFACE_MODEL")
        && solid.brep.regions.len() > 1
        && solid.brep.regions.iter().skip(1).all(|reg| reg.void)
    {
        for reg in solid.brep.regions.iter_mut().skip(1) {
            reg.void = false;
        }
        solid.sheet = false;
    }
    let part = solid_part(&solid)?;
    Ok((part, solid.notes.into_iter().map(Note::Repaired).collect()))
}

/// The part SMLib makes of a solid (or sheet) record the reader made.
///
/// SMLib holds both sides of a sheet's faces and gives each back facing its surface's natural
/// normal, so a sheet whose file uses some faces the other way is given to SMLib with those faces
/// turned over (exactly, on the record) and they are turned back on SMLib's body: the body faces
/// as the file does, and each of its faces is known to be the record's face it was.
///
/// Flat faces written as B-splines are made planes first ([`super::flat::with_planes`]); a solid
/// SMLib does not take with them is made as the file has it.
pub(super) fn solid_part(solid: &solidcore_step::topology::Solid) -> std::result::Result<Part, Failure> {
    if let Some(flat) = super::flat::with_planes(&solid.brep)
        && let Ok(part) = record_part_with(&flat, &solid.face_origin, solid.sheet, solid.enclosing_shell_first, &solid.shell_as_listed)
    {
        return Ok(part);
    }
    record_part_with(&solid.brep, &solid.face_origin, solid.sheet, solid.enclosing_shell_first, &solid.shell_as_listed)
}

/// [`solid_part`] of a record given as plain data: the record, the file face each of its faces
/// is, and whether it is a sheet.
pub(super) fn record_part(record: &solidcore_record::brep::Brep, face_origin: &[u64], sheet: bool) -> std::result::Result<Part, Failure> {
    record_part_with(record, face_origin, sheet, false, &[])
}

/// [`record_part`] of a record whose regions list their enclosing shell first
/// (`enclosing_first`, [`solidcore_step::topology::Solid::enclosing_shell_first`]), or whose shells
/// the file lists in another order (`listed`, [`solidcore_step::topology::Solid::shell_as_listed`]).
fn record_part_with(
    record: &solidcore_record::brep::Brep,
    face_origin: &[u64],
    sheet: bool,
    enclosing_first: bool,
    listed: &[u32],
) -> std::result::Result<Part, Failure> {
    let failed = |e: KernelError| Failure { read: false, msg: e.to_string().trim_start_matches("the operation failed: ").to_string() };
    let r = record;
    let mut reversed = vec![false; r.faces.len()];
    if sheet {
        for s in &r.shells {
            if let solidcore_record::brep::Shell::Faces { faces, .. } = s {
                for f in faces.iter().filter(|f| !f.forward) {
                    if let Some(slot) = reversed.get_mut(f.face as usize) {
                        *slot = true;
                    }
                }
            }
        }
    }
    let (body, of_record, split_edges) = if reversed.iter().any(|r| *r) {
        let turn = |body: &Body, by: &dyn Fn(usize) -> bool| -> crate::Result<(Body, Vec<usize>)> {
            let picked: Vec<(usize, bool)> = (0..body.face_count()).map(|f| (f, by(f))).collect();
            let turned = crate::surfaces::taken(body, body.record(), &picked)?;
            let from = kept_faces(&turned).ok_or_else(|| KernelError::Failed("a face turned over from no one face".into()))?;
            Ok((turned, from))
        };
        let as_read = Body::from_record(r.clone()).map_err(failed)?;
        // `natural`'s face j is the record's `to_record[j]`; SMLib's body's face k is `natural`'s
        // `of_natural[k]`; the body turned back's face i is SMLib's `back[i]`.
        let (natural, to_record) = turn(&as_read, &|f| reversed.get(f).copied().unwrap_or(false)).map_err(failed)?;
        // SMLib names a face it refuses by its index in the record it was given, `natural`'s.
        let natural_origin: Vec<u64> = to_record.iter().map(|f| face_origin.get(*f).copied()).collect::<Option<_>>().unwrap_or_default();
        let (smlib, of_natural, split) =
            smlib_body(natural.record(), false).map_err(|f| Failure { msg: name_record_face(&f.msg, &natural_origin), ..f })?;
        let record_of = |k: usize| of_natural.get(k).and_then(|j| to_record.get(*j)).copied();
        let (back, from) = turn(&smlib, &|k| record_of(k).and_then(|f| reversed.get(f)).copied().unwrap_or(false)).map_err(failed)?;
        let of_record = from.iter().map(|k| record_of(*k)).collect::<Option<Vec<usize>>>().ok_or_else(renumbered)?;
        // Turning faces through `taken` builds a material region for any closed shell; preserve
        // all-void closed surface bodies (#35269).
        let all_void = r.regions.len() > 1 && r.regions.iter().skip(1).all(|reg| reg.void);
        let back = if all_void && !back.is_surface() { back.as_closed_surface().map_err(failed)? } else { back.without_history() };
        (back, of_record, split)
    } else {
        let (body, of_record, split) = smlib_body(r, enclosing_first).map_err(|f| Failure { msg: name_record_face(&f.msg, face_origin), ..f })?;
        (body, of_record, split)
    };
    // Conversion may split a face, but losing one must enter the existing named
    // face recovery path so the import warning carries its STEP entity id.
    let retained: std::collections::HashSet<usize> = of_record.iter().copied().collect();
    for (face, origin) in face_origin.iter().enumerate() {
        if !retained.contains(&face) {
            return Err(Failure { read: false, msg: format!("face #{origin}: kernel conversion did not retain the face") });
        }
    }
    // The file's faces are the record's, however many faces SMLib's body has.
    let file_faces = face_origin.len();
    let face_origin = of_record.iter().map(|f| face_origin.get(*f).copied()).collect::<Option<Vec<u64>>>().ok_or_else(renumbered)?;
    Ok(Part { body, closed: !sheet, file_faces, face_origin, face_numbers: numbers_as_listed(&of_record, listed), refused: None, split_edges })
}

/// The number each face of a body has when its shells are taken in the order the file lists them
/// (`listed`, for each record face; `of_record` is the record face each of the body's faces is).
/// A body's faces go shell by shell, so within a shell their order stays. `None` where the body
/// has the shells in that order.
fn numbers_as_listed(of_record: &[usize], listed: &[u32]) -> Option<Vec<usize>> {
    if listed.is_empty() {
        return None;
    }
    let mut order: Vec<(u32, usize)> = of_record.iter().enumerate().map(|(k, f)| Some((*listed.get(*f)?, k))).collect::<Option<_>>()?;
    order.sort_unstable();
    let mut numbers = vec![0; order.len()];
    for (number, (_, k)) in order.into_iter().enumerate() {
        *numbers.get_mut(k)? = number;
    }
    Some(numbers)
}

fn renumbered() -> Failure {
    Failure { read: false, msg: "not supported yet: SMLib renumbered the solid's faces".into() }
}

/// The body SMLib makes of `record` as given, and the record's face each of its faces is.
fn smlib_body(record: &solidcore_record::brep::Brep, enclosing_first: bool) -> std::result::Result<(Body, Vec<usize>, usize), Failure> {
    let failed = |e: KernelError| Failure { read: false, msg: e.to_string().trim_start_matches("the operation failed: ").to_string() };
    let brep = crate::native::import_record(record, enclosing_first).map_err(failed)?;
    let (mut canonical, body_order, prepared, exported) = brep.to_native_prepared().map_err(|e| failed(KernelError::Failed(e.to_string())))?;
    let smlib_order = crate::native::exported_numbering(record, &canonical, &body_order);
    // The kernel may answer with a tolerance past the most a record may carry, which would refuse the
    // whole part for one loose vertex.
    let raised = canonical.vertices.iter_mut().map(|v| &mut v.tolerance).chain(canonical.edges.iter_mut().map(|e| &mut e.tolerance));
    for tolerance in raised {
        *tolerance = tolerance.min(solidcraft_smlib::flat::MAX_TOLERANCE);
    }
    let body = Body::from_smlib_record(canonical).map_err(failed)?;
    if let Some(prepared) = prepared {
        // Kept as the body's SMLib form, as its first use would make it.
        body.smlib.keep(prepared, body.smlib.releases());
    }
    // SMLib's face i is the record's `smlib_order` face and the body's `body_order` face (an
    // empty order is the same one).
    // SMLib's export may number the edges and vertices otherwise than the record (a surface model
    // whose open shell uses faces against their surfaces beside closed shells: SMLib walks those
    // faces as their surfaces face). An import still lists SMLib's faces in the record's order;
    // that is taken where each face is checked to be the record's face it would be.
    let smlib_order = match smlib_order {
        Some(order) => order,
        None if faces_in_record_order(record, body.record(), &body_order.faces) => Default::default(),
        None => return Err(renumbered()),
    };
    let at = |order: &[usize], i: usize| if order.is_empty() { Some(i) } else { order.get(i).copied() };
    let faces = brep.counts().map_err(|e| failed(KernelError::Failed(format!("SMLib: {e}"))))?[0];
    let mut of_record = vec![usize::MAX; body.face_count()];
    for i in 0..faces {
        match (at(&body_order.faces, i).and_then(|b| of_record.get_mut(b)), at(&smlib_order.faces, i).filter(|r| *r < record.faces.len())) {
            (Some(slot), Some(r)) => *slot = r,
            _ => return Err(renumbered()),
        }
    }
    if of_record.contains(&usize::MAX) {
        return Err(renumbered());
    }
    Ok((body, of_record, exported.split_edges))
}

/// Whether SMLib's face `i` of a body made from `record` (the body's face `body_order[i]`, or `i`
/// for an empty order) is the record's face `i`, face by face: the same kind of surface, the same
/// loops of the same lengths, each loop through the same corners (within the vertices' and the
/// records' tolerances, whichever way and from wherever SMLib walks it).
fn faces_in_record_order(record: &solidcore_record::brep::Brep, body: &solidcore_record::brep::Brep, body_order: &[usize]) -> bool {
    use solidcore_record::brep::{Brep, Loop};
    if record.faces.len() != body.faces.len() || !(body_order.is_empty() || body_order.len() == body.faces.len()) {
        return false;
    }
    // Each loop's corners: the start of each of its edges as the loop walks them, with its tolerance.
    let corners = |b: &Brep, l: &Loop| -> Option<Vec<([f64; 3], f64)>> {
        let vertex = |v: u32| b.vertices.get(usize::try_from(v).ok()?).map(|x| (x.point, x.tolerance));
        match l {
            Loop::Vertex { vertex: v } => Some(vec![vertex(*v)?]),
            Loop::Edges { edges } => edges
                .iter()
                .map(|e| {
                    let edge = b.edges.get(usize::try_from(e.edge).ok()?)?;
                    vertex(if e.forward { edge.vertices[0] } else { edge.vertices[1] })
                })
                .collect(),
        }
    };
    let slack = record.tolerance + body.tolerance;
    (0..record.faces.len()).all(|i| {
        let at = if body_order.is_empty() { Some(i) } else { body_order.get(i).copied() };
        let (Some(a), Some(b)) = (record.faces.get(i), at.and_then(|k| body.faces.get(k))) else { return false };
        if std::mem::discriminant(&a.surface) != std::mem::discriminant(&b.surface) || a.loops.len() != b.loops.len() {
            return false;
        }
        a.loops.iter().zip(&b.loops).all(|(x, y)| {
            let (Some(p), Some(q)) = (corners(record, x), corners(body, y)) else { return false };
            p.len() == q.len()
                && p.iter().all(|(u, tu)| q.iter().any(|(w, tw)| (0..3).map(|k| (u[k] - w[k]).det_powi(2)).sum::<f64>().sqrt() <= tu + tw + slack))
        })
    })
}

/// The face of its one operand each face of `body` is, from its history.
fn kept_faces(body: &Body) -> Option<Vec<usize>> {
    let h = body.history()?;
    let from: Vec<usize> = h
        .faces
        .iter()
        .map(|f| match f.origins.as_slice() {
            [crate::history::FaceOrigin::Face { operand: 0, face }] => Some(*face),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (from.len() == body.face_count()).then_some(from)
}

/// Most loops of a face that a solid over the record's size limit keeps: a face with more is left
/// out of it, as every such face was before #8873.
const MAX_LOOPS_OVER_LIMIT: usize = 10_000;

/// Whether `refused` says that a solid has more geometry than the record of a file of its size
/// may hold.
fn over_the_limit(refused: &str) -> bool {
    refused.contains("the file is valid but too large")
}

/// What is said of a solid [`over_the_limit`] of the file `ex`.
fn too_large(ex: &Exchange) -> String {
    let limit = solidcore_record::brep::item_limit(ex.source_bytes as u64);
    format!("too large to import: more than the {limit} points, edges and other items a file of this size may bring in")
}

/// Most reads of a refused solid without faces, each leaving out the face the refusal before names.
const MAX_LEFT_OUT_ROUNDS: usize = 8;

/// A solid the reader or SMLib refuses, imported as an open surface body of its exact faces, the
/// faces that make it refused left out and named in the notes; `refused` says why the solid was.
/// Each face is read on its own first ([`solidcore_step::topology::read_faces_with`]); then:
/// 1. the solid is read again without the faces that cannot be read alone and the face the
///    refusal names, as one sheet whose faces share their edges as the file has them, and made
///    by SMLib; a refusal of that naming another face of the solid leaves it out too (up to
///    [`MAX_LEFT_OUT_ROUNDS`] reads). A face is only ever left out where a refusal names it.
///    A shell the file leaves open is read this way with no face left out, when sewing its faces
///    (step 2) does not close it.
/// 2. Where a refusal names no face of the solid: the faces that read alone, stitched by SMLib
///    into one surface body (their edges sewn at ten times their tolerance).
///
/// Faces a stitch joins whose body SMLib's check fails come in as that body, noted to need repair,
/// as a part read whole does. An open shell so sewn is read as the sheet the file has instead.
///
/// Where SMLib cannot stitch them either, or there is no face to import, the solid stays refused
/// with the reason it was: a B-rep SMLib refuses is never kept as a mesh of its faces.
///
/// Where a read is over the record's size limit, the faces of more than [`MAX_LOOPS_OVER_LIMIT`]
/// loops (the top and bottom of a perforated plate) are left out of the next (#8873).
fn surface_part(ex: &Exchange, item: u64, units: Units, refused: Failure) -> std::result::Result<(Part, Vec<Note>), Failure> {
    let _span = solidcraft_profile::span("import", "step.refused_surfaces").arg("item", format_args!("#{item}"));
    let trims = &solidcraft_smlib::pcurves::SmlibImportTrims;
    let Ok(faces) = solidcore_step::topology::read_faces_with(ex, item, units, trims) else { return Err(refused) };
    let of_solid: std::collections::HashSet<u64> = faces.iter().map(|f| f.face).collect();
    // The faces as the file's shells list them, a face listed again counted again.
    let listed = faces.iter().fold(0usize, |n, f| n.saturating_add(1).saturating_add(f.again));
    // The faces left out, each with the refusal that names it, in the order they were found.
    let mut left_out: Vec<(u64, String)> = faces.iter().filter_map(|f| f.record.as_ref().err().map(|m| (f.face, m.clone()))).collect();
    let perforated = solidcore_step::topology::faces_with_more_bounds(ex, item, MAX_LOOPS_OVER_LIMIT);
    // The faces that read alone, each a one-face surface body.
    let mut notes = Vec::new();
    let mut pieces = Vec::with_capacity(faces.len());
    for f in &faces {
        // A face the solid's shells use more than once (an outer shell and its voids written
        // with one face) is one piece, once.
        // One that can't be read is said below, with its reason, for all its uses.
        match f.again {
            _ if f.record.is_err() => {}
            0 => {}
            1 => notes.push(Note::LeftOut(format!("left out: face #{}: a further use of it by another shell of the solid", f.face))),
            n => notes.push(Note::LeftOut(format!("left out: face #{}: {n} further uses of it by the solid's shells", f.face))),
        }
        match f.record.clone().map_err(KernelError::Failed).and_then(Body::from_record) {
            Ok(b) => pieces.push((f.face, b)),
            Err(e) => {
                notes.push(Note::LeftOut(format!("left out: face #{}: {}", f.face, e.to_string().trim_start_matches("the operation failed: "))))
            }
        }
    }
    let mut why = refused.msg.clone();
    let mut rounds = 0;
    loop {
        // The face the last refusal names, if it is one of the solid's still in, is left out too.
        let named = solidcore_step::topology::named_face(&why).filter(|f| of_solid.contains(f) && !left_out.iter().any(|(g, _)| g == f));
        let before = left_out.len();
        if over_the_limit(&why) {
            for (f, loops) in &perforated {
                if !left_out.iter().any(|(g, _)| g == f) {
                    let why = format!("face #{f} with {loops} loops (its outline and holes): with it the solid is {}", too_large(ex));
                    notes.push(Note::LeftOut(format!("left out: {why}")));
                    left_out.push((*f, why));
                    pieces.retain(|(g, _)| g != f);
                }
            }
        }
        match named {
            Some(f) => left_out.push((f, why.clone())),
            None if rounds > 0 && left_out.len() == before => break,
            None => {}
        }
        // A shell the file leaves open (an edge only one face uses) is one sheet of all its faces,
        // which share the edges they do: read without leaving any out.
        let open_shell = rounds == 0 && left_out.is_empty() && refused.msg.contains("shell is not closed");
        // Its faces are sewn first, at ten times their tolerance: where that closes the shell it is
        // the solid, and only a shell the sewing leaves open is read as the sheet the file has.
        // (Not where it has perforated faces: sewing so many faces takes minutes.)
        if open_shell
            && perforated.is_empty()
            && let Ok((mut part, None)) = stitched_part(&pieces, listed, &refused.msg)
            && part.closed
        {
            let apart: Vec<Note> = not_sewn(&pieces, &part).collect();
            // All its faces, sewn into a solid the check passes: the part itself, not surfaces of
            // it (#17730).
            if apart.is_empty() && pieces.len() == listed {
                part.refused = None;
                notes.push(Note::Repaired(format!(
                    "its {} faces sewn into a closed solid: they meet, but the file writes an edge where two of them meet once for each",
                    faces.len()
                )));
            }
            notes.extend(apart);
            notes.extend(repaired_alone(&faces, &part.face_origin));
            return Ok((part, notes));
        }
        if (left_out.is_empty() && !open_shell) || left_out.len() >= faces.len() || rounds >= MAX_LEFT_OUT_ROUNDS {
            break;
        }
        rounds += 1;
        let skip: std::collections::HashSet<u64> = left_out.iter().map(|(f, _)| *f).collect();
        let read = solidcraft_profile::scope("import", "step.read_without", || {
            if open_shell {
                solidcore_step::topology::read_solid_as_sheets(ex, item, units, trims)
            } else {
                solidcore_step::topology::read_solid_without(ex, item, units, trims, &skip)
            }
        });
        match read.map_err(|msg| Failure { read: true, msg }).and_then(|solid| {
            let part = solid_part(&solid)?;
            Ok((part, solid.notes.into_iter().map(Note::Repaired).collect::<Vec<_>>()))
        }) {
            Ok((mut part, mut notes)) => {
                part.file_faces = listed;
                part.refused = Some(refused.msg);
                notes.extend(left_out.iter().map(|(_, m)| Note::LeftOut(format!("left out: {m}"))));
                return Ok((part, notes));
            }
            Err(e) => {
                log::debug!(target: "step", "item #{item}: read without {} faces, refused: {}", skip.len(), e.msg);
                why = e.msg;
            }
        }
    }
    // A solid of one face that cannot be made has nothing else to give: the refusal says it is the
    // only face, which face, and why (an edge's distance from the surface, a vertex's from its
    // curve), never only that the import failed.
    let distinct: std::collections::HashSet<u64> = faces.iter().map(|f| f.face).collect();
    if pieces.is_empty()
        && distinct.len() == 1
        && let Some(f) = faces.first()
    {
        let why = left_out.iter().find(|(g, _)| *g == f.face).map_or(refused.msg.as_str(), |(_, m)| m.as_str());
        let why = why.split_once("first: ").map_or(why, |(_, rest)| rest);
        return Err(Failure { msg: format!("the solid's only face, #{}, cannot be made: {why}", f.face), ..refused });
    }
    // Where SMLib cannot stitch them either, the solid is refused with the reason it was.
    let (part, fails) = stitched_part(&pieces, listed, &refused.msg).map_err(|e| {
        log::debug!(target: "step", "item #{item}: its faces not stitched ({e})");
        if over_the_limit(&refused.msg) { Failure { msg: format!("the solid is {}", too_large(ex)), ..refused } } else { refused }
    })?;
    notes.extend(not_sewn(&pieces, &part));
    notes.extend(repaired_alone(&faces, &part.face_origin));
    notes.extend(fails);
    Ok((part, notes))
}

/// A note for each of `pieces` that `part`, sewn from them, has no face of: a face that divides a
/// solid in two finds each of its edges taken by the two faces that close the solid there, and
/// the sewing drops it (#41762).
fn not_sewn<'a>(pieces: &'a [(u64, Body)], part: &Part) -> impl Iterator<Item = Note> + use<'a> {
    let sewn: std::collections::HashSet<u64> = part.face_origin.iter().copied().collect();
    let without = if part.closed { "the solid's other faces close without it" } else { "it could not be sewn to the solid's other faces" };
    pieces.iter().filter(move |(face, _)| !sewn.contains(face)).map(move |(face, _)| Note::NotSewn(format!("left out: face #{face}: {without}")))
}

/// The notes for what was repaired in the faces `returned`, of those read one by one: the splines
/// carried on to their vertices, and the chords read as their arcs. An edge two faces share is
/// counted once.
pub(super) fn repaired_alone(faces: &[solidcore_step::topology::FaceRead], returned: &[u64]) -> Vec<Note> {
    use solidcore_step::topology::{carried_note, chords_note};
    let returned: Vec<_> = faces.iter().filter(|f| returned.contains(&f.face)).collect();
    let carried: Vec<(u64, f64)> = returned.iter().flat_map(|f| f.carried.iter().copied()).collect();
    let chords: Vec<u64> = returned.iter().flat_map(|f| f.chords.iter().copied()).collect();
    [carried_note(&carried), chords_note(&chords)].into_iter().flatten().map(Note::Repaired).collect()
}

/// A refusal of SMLib's that names a face of the record it was given by its index there
/// ("flat arrays: face 12: …"), with that face named as the file's entity too ("face #1167"), so
/// the face can be left out and the import say which it was.
pub(super) fn name_record_face(msg: &str, face_origin: &[u64]) -> String {
    let Some(at) = msg.find("flat arrays: face ") else { return msg.to_string() };
    let Some(rest) = msg.get(at + "flat arrays: face ".len()..) else { return msg.to_string() };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    match digits.parse::<usize>().ok().and_then(|i| face_origin.get(i)) {
        Some(step) => format!("face #{step}: {msg}"),
        None => msg.to_string(),
    }
}

/// What [`surface_part`] makes of a solid refused with `refused`: how many faces came in and what
/// was left out, or why nothing came in.
#[cfg(test)]
pub(super) fn refused_part(ex: &Exchange, item: u64, refused: &str) -> std::result::Result<(usize, Vec<String>), String> {
    let refused = Failure { read: true, msg: refused.to_string() };
    let (part, notes) = surface_part(ex, item, Units::default(), refused).map_err(|f| f.msg)?;
    let left_out = notes.into_iter().filter_map(|n| if let Note::LeftOut(why) = n { Some(why) } else { None });
    Ok((part.body.face_count(), left_out.collect()))
}

/// The one-face surface bodies `pieces` (each with its file face) stitched by SMLib into one
/// surface body, where their edges coincide within ten times the pieces' tolerance, and what to
/// note when SMLib's check fails that body.
fn stitched_part(pieces: &[(u64, Body)], file_faces: usize, refused: &str) -> crate::Result<(Part, Option<Note>)> {
    if pieces.is_empty() {
        return Err(KernelError::Failed("no face read".into()));
    }
    // One face read alone is the sheet: nothing to stitch it to.
    if let [(face, body)] = pieces {
        let part = Part {
            body: body.clone(),
            closed: false,
            file_faces,
            face_origin: vec![*face],
            face_numbers: None,
            refused: Some(refused.to_string()),
            split_edges: 0,
        };
        return Ok((part, None));
    }
    let tol = 10.0 * pieces.iter().map(|(_, b)| b.tolerance()).fold(0.0, f64::max);
    let bodies: Vec<&Body> = pieces.iter().map(|(_, b)| b).collect();
    let (body, fails) = crate::surfaces::stitch_as_read(&bodies, tol)?;
    let fails = fails.map(|check| {
        let why = crate::validation::check_failure_of(&check).map_or_else(|| check.to_string(), |failure| failure.to_string());
        Note::NeedsRepair(format!("needs repair before it can be modelled: SMLib's check fails it: {why}"))
    });
    // Each stitched face is the one face of the piece it was sewn from.
    let history = body.history().ok_or_else(|| KernelError::Failed("the stitch kept no history".into()))?;
    let face_origin = history
        .faces
        .iter()
        .map(|f| match f.origins.as_slice() {
            [crate::history::FaceOrigin::Face { operand, .. }] => pieces.get(*operand).map(|(face, _)| *face),
            _ => None,
        })
        .collect::<Option<Vec<u64>>>()
        .filter(|o| o.len() == body.face_count())
        .ok_or_else(|| KernelError::Failed("a stitched face from no one face".into()))?;
    let closed = !body.is_surface();
    Ok((Part { body, closed, file_faces, face_origin, face_numbers: None, refused: Some(refused.to_string()), split_edges: 0 }, fails))
}

/// Distinct parts each thread weighing an assembly's parts on its first fill is given at least.
const PARTS_PER_WEIGHING_THREAD: usize = 64;

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct QueuedJob {
    weight: u64,
    order: usize,
    item: u64,
    job: Job,
    reply: std::sync::mpsc::Sender<Prepared>,
}

#[derive(Default)]
struct SharedQueue {
    queued: Vec<QueuedJob>,
    closed: bool,
}

impl SharedQueue {
    #[cfg(not(target_arch = "wasm32"))]
    fn pop_heaviest(&mut self) -> Option<QueuedJob> {
        let best = self
            .queued
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.weight.cmp(&b.weight).then_with(|| b.order.cmp(&a.order)))
            .map(|(idx, _)| idx)?;
        Some(self.queued.swap_remove(best))
    }

    fn steal(&mut self, item: u64) -> bool {
        let Some(pos) = self.queued.iter().position(|q| q.item == item) else { return false };
        self.queued.swap_remove(pos);
        true
    }
}

/// Completed jobs as well as running ones take a slot. A slow early part can hold up
/// publication, but cannot make the reader keep the rest of a whole assembly in memory.
/// Workers pull the heaviest queued part first so a slow part written late in the file starts
/// alongside the rest instead of running alone at the end (#25383).
pub(super) struct Queue {
    shared: Arc<(Mutex<SharedQueue>, Condvar)>,
    pending: std::collections::HashMap<u64, std::sync::mpsc::Receiver<Prepared>>,
    submitted: std::collections::HashSet<u64>,
    weights: std::collections::HashMap<u64, u64>,
    seeded: bool,
    workers: usize,
    /// The cores the queued and running jobs leave free.
    pub(super) spare: Arc<Spare>,
    next: usize,
    /// For the distinct-solid fixture: peak jobs submitted but not yet published as bodies.
    #[cfg(test)]
    pub(super) peak_ahead: usize,
    /// For scheduler tests: the order in which worker threads popped queued items.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) dispatched: Arc<Mutex<Vec<u64>>>,
}

impl Queue {
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn test_queue(workers: usize, first: usize) -> Self {
        Self {
            shared: Arc::new((Mutex::new(SharedQueue::default()), Condvar::new())),
            pending: Default::default(),
            submitted: Default::default(),
            weights: Default::default(),
            seeded: false,
            workers,
            spare: Arc::new(Spare::new(workers)),
            next: first,
            peak_ahead: 0,
            dispatched: Arc::new(Mutex::new(Vec::new())),
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn pending_contains(&self, item: u64) -> bool {
        self.pending.contains_key(&item)
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn pending_len(&self) -> usize {
        self.pending.len()
    }

    fn enqueue_plan_index(&mut self, reader: &super::Reader, plan_idx: usize, batch: &mut Vec<QueuedJob>) {
        let Some(p) = reader.plan.get(plan_idx).filter(|_| !reader.set_aside.contains(&plan_idx)) else { return };
        if !self.submitted.insert(p.item) || reader.oriented.contains_key(&p.item) || reader.unreadable.contains_key(&p.item) {
            return;
        }
        let weight = self.weights.get(&p.item).copied().unwrap_or_else(|| item_weight(&reader.ex, p.item));
        let placement = reader.batches.get(p.batch).map_or(IDENTITY, |b| b.m);
        let source = if reader.closed_surface_models {
            Source::Item { item: p.item, units: p.units }
        } else {
            Source::LegacyItem { item: p.item, units: p.units }
        };
        let job = Job { source, placement, check_mesh: true, alone: false };
        let (send, receive) = std::sync::mpsc::channel();
        self.pending.insert(p.item, receive);
        batch.push(QueuedJob { weight, order: plan_idx, item: p.item, job, reply: send });
    }

    pub fn fill(&mut self, reader: &super::Reader) {
        let limit = 2 * super::MAX_WINDOW - 1;
        let mut batch = Vec::new();
        // On the first fill, compute weights for the remaining distinct items and seed up to
        // `workers` heaviest parts from anywhere in the assembly so slow tail parts start right
        // away without exceeding the two-window memory bound (#25383).
        if !self.seeded {
            // The threads `map_on_threads` starts run under this thread's stop token and watch.
            let stopped = || crate::watch::cancelled() || solidcraft_smlib::stop::current().is_some_and(|stop| stop.is_stopped());
            if stopped() {
                return;
            }
            let mut seen = std::collections::HashSet::new();
            let distinct: Vec<(usize, u64)> = reader
                .plan
                .iter()
                .enumerate()
                .skip(self.next)
                .filter(|(idx, p)| {
                    !reader.set_aside.contains(idx)
                        && seen.insert(p.item)
                        && !self.submitted.contains(&p.item)
                        && !reader.oriented.contains_key(&p.item)
                        && !reader.unreadable.contains_key(&p.item)
                })
                .map(|(idx, p)| (idx, p.item))
                .collect();
            // The workers are idle until the first batch is queued: weigh the parts on up to as
            // many threads as there are workers rather than one after another on the reader, with
            // enough parts for each thread to be worth starting.
            let ex: &Exchange = &reader.ex;
            let threads = self.workers.min(distinct.len() / PARTS_PER_WEIGHING_THREAD).max(1);
            let weighed = crate::par::map_on_threads(&distinct, threads, |&(_, item)| (!stopped()).then(|| item_weight(ex, item)));
            let mut heavy: Vec<(usize, u64, u64)> = Vec::new();
            for (&(idx, item), weight) in distinct.iter().zip(weighed) {
                // `Some(None)`: the read was stopped before this part was weighed. `None`: its
                // weighing panicked under the threads' guard, so it is weighed again here, where
                // the panic reaches the reader as it did when every part was weighed here.
                let weight = match weight {
                    Some(Some(weight)) => weight,
                    Some(None) => return,
                    None => item_weight(ex, item),
                };
                self.weights.insert(item, weight);
                heavy.push((idx, item, weight));
            }
            self.seeded = true;
            heavy.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
            // Seed up to `workers` heaviest items while reserving at least a prefix slice inside
            // the two-window pending limit so file-order publication keeps moving on high-core
            // machines too.
            let heavy_budget = self.workers.min(limit.saturating_sub(super::MAX_WINDOW / 2).max(1));
            for (plan_idx, _, _) in heavy.into_iter().take(heavy_budget) {
                if self.pending.len() >= limit {
                    break;
                }
                self.enqueue_plan_index(reader, plan_idx, &mut batch);
            }
        }
        // Leave a slot for the instance being published, including a copy prepared by the reader.
        while self.pending.len() < limit {
            let plan_idx = self.next;
            if plan_idx >= reader.plan.len() {
                break;
            }
            self.next += 1;
            self.enqueue_plan_index(reader, plan_idx, &mut batch);
        }
        if !batch.is_empty() {
            let (lock, cvar) = &*self.shared;
            if let Ok(mut shared) = lock.lock()
                && !shared.closed
            {
                self.spare.handed(batch.len());
                shared.queued.extend(batch);
                cvar.notify_all();
            }
        }
        #[cfg(test)]
        {
            self.peak_ahead = self.peak_ahead.max(self.submitted.len().saturating_sub(reader.bodies.len()));
        }
    }

    pub fn take(&mut self, ex: &Exchange, job: &Job) -> Prepared {
        if let Some(item) = job.source.item()
            && let Some(reply) = self.pending.remove(&item)
        {
            // If no worker has started this item yet (e.g. workers are busy on heavier tail
            // parts), steal it from the queue and prepare it here rather than waiting behind them.
            let stolen = self.shared.0.lock().ok().is_some_and(|mut shared| shared.steal(item));
            if stolen {
                self.spare.done();
            } else if let Ok(made) = reply.recv() {
                return made;
            }
        }
        guarded_prepare(ex, job, &self.spare)
    }
}

fn guarded_prepare(ex: &Exchange, job: &Job, spare: &Spare) -> Prepared {
    crate::guard("STEP body worker", || Ok(prepare(ex, job, Some(spare))))
        .unwrap_or_else(|_| Err(Failure { read: false, msg: "STEP body worker panicked".into() }))
}

/// A pool scoped to one complete desktop read. File order is imposed by the receiving reader.
/// Closing the queue ends every worker. Cancelled reads discard queued jobs without running them.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn with_queue(ex: &Exchange, count: usize, first: usize, read: impl FnOnce(Option<&mut Queue>)) {
    let shared = Arc::new((Mutex::new(SharedQueue::default()), Condvar::new()));
    let validation = crate::validation::current();
    let traced = solidcraft_smlib::trace::current();
    let parent = solidcraft_smlib::stop::current();
    let stop = solidcraft_smlib::stop::Stop::new();
    let watch = crate::watch::current();
    let count = count.min(workers());
    let spare = Arc::new(Spare::new(count));
    #[cfg(test)]
    let dispatched = Arc::new(Mutex::new(Vec::new()));
    let run_jobs = || {
        loop {
            // Release the lock before preparing the body, so every worker can take a job.
            let next = {
                let (lock, cvar) = &*shared;
                let Ok(mut guard) = lock.lock() else { break };
                loop {
                    if let Some(job) = guard.pop_heaviest() {
                        break Some(job);
                    }
                    if guard.closed {
                        break None;
                    }
                    match cvar.wait(guard) {
                        Ok(next_guard) => guard = next_guard,
                        Err(_) => break None,
                    }
                }
            };
            let Some(queued) = next else { break };
            #[cfg(test)]
            if let Ok(mut log) = dispatched.lock() {
                log.push(queued.item);
            }
            let made = if stop.is_stopped() || crate::watch::cancelled() || parent.as_ref().is_some_and(|p| p.is_stopped()) {
                Err(Failure { read: true, msg: "STEP import cancelled".into() })
            } else {
                guarded_prepare(ex, &queued.job, &spare)
            };
            spare.done();
            let _ = queued.reply.send(made);
        }
    };
    let work = || {
        crate::watch::scoped(watch.clone(), || {
            solidcraft_smlib::trace::scoped(traced.clone(), || {
                solidcraft_smlib::stop::scoped(parent.clone(), || stop.within(|| crate::validation::within(validation.clone(), run_jobs)))
            })
        })
    };
    std::thread::scope(|scope| {
        struct ShutdownGuard<'a> {
            shared: &'a (Mutex<SharedQueue>, Condvar),
            stop: &'a solidcraft_smlib::stop::Stop,
        }
        impl Drop for ShutdownGuard<'_> {
            fn drop(&mut self) {
                if let Ok(mut guard) = self.shared.0.lock() {
                    guard.closed = true;
                    guard.queued.clear();
                    self.shared.1.notify_all();
                }
                self.stop.stop();
            }
        }
        let started = (0..count).filter_map(|_| crate::par::kernel_thread("solidcraft-step").spawn_scoped(scope, work).ok()).count();
        if started == 0 {
            read(None);
        } else {
            let _shutdown = ShutdownGuard { shared: &shared, stop: &stop };
            let mut queue = Queue {
                shared: shared.clone(),
                pending: Default::default(),
                submitted: Default::default(),
                weights: Default::default(),
                seeded: false,
                workers: started,
                spare: spare.clone(),
                next: first,
                #[cfg(test)]
                peak_ahead: 0,
                #[cfg(test)]
                dispatched: dispatched.clone(),
            };
            read(Some(&mut queue));
        }
    });
}

/// Prepare `jobs`, the results in the jobs' order. Solids still to read and orient (the slow
/// part) are shared out between up to `workers` threads, heaviest parts first, each taking the
/// next job when it is done with one, so one large late part does not run alone at the tail
/// (#25383).
pub(super) fn bodies(ex: &Exchange, jobs: &[Job], workers: usize) -> Vec<Prepared> {
    // No more threads run than there are cores, whatever the caller asks for.
    let workers = workers.min(self::workers());
    bodies_with(ex, jobs, workers, &Spare::new(workers))
}

/// [`bodies`], the cores the jobs leave free counted in `spare` (made for `workers`).
pub(super) fn bodies_with(ex: &Exchange, jobs: &[Job], workers: usize, spare: &Spare) -> Vec<Prepared> {
    let to_orient = jobs.iter().filter(|j| j.source.item().is_some()).count();
    if to_orient > 1 && workers > 1 {
        let weights: Vec<u64> = jobs.iter().map(|job| job_weight(ex, job)).collect();
        let mut order: Vec<usize> = (0..jobs.len()).collect();
        order.sort_by(|&a, &b| weights[b].cmp(&weights[a]).then_with(|| a.cmp(&b)));
        spare.handed(jobs.len());
        let prepared = crate::par::map_on_threads(&order, workers.min(to_orient), |&idx| {
            let _core = InUse(spare);
            jobs.get(idx).map_or_else(|| Err(Failure { read: false, msg: "missing STEP job".into() }), |job| prepare(ex, job, Some(spare)))
        });
        let mut out: Vec<Option<Prepared>> = (0..jobs.len()).map(|_| None).collect();
        for (&idx, res) in order.iter().zip(prepared) {
            if let Some(slot) = out.get_mut(idx) {
                *slot = Some(res.unwrap_or_else(|| Err(Failure { read: false, msg: "STEP body worker panicked".into() })));
            }
        }
        return out.into_iter().map(|r| r.unwrap_or_else(|| Err(Failure { read: false, msg: "missing STEP result".into() }))).collect();
    }
    // One after another on this thread, which takes one core.
    spare.handed(1);
    jobs.iter().map(|job| prepare(ex, job, (workers > 1).then_some(spare))).collect()
}
