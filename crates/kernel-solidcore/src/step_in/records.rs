//! Imports kept as B-rep records instead of STEP text: what a file read through cadmpeg's neutral
//! model (CADIR, `solidcore_cadir`) becomes. Each body is the record the reader assembled, with
//! the faces of the file it came from and where it goes; the bodies are made from the records as
//! a STEP import makes them from the records its reader assembles (SMLib takes each one as given,
//! [`super::parallel`]), so both kinds of import give the same bodies for the same solid.
//!
//! The records are saved in the design: it reopens without the original file, as a STEP import
//! does. They come back from a file, so they are checked as hostile input before any is used.

use std::collections::HashMap;
use std::sync::Arc;

use solidcore_record::brep::Brep;

use super::parallel::{Note, Part, placed, record_part, workers};
use super::{ImportIssue, ImportReport, ImportedBody, IssueKind, LeftOut, M4, StepImport, StepMetadata, StepNode};
use crate::{Body, KernelError, Result};

/// The records, their bodies and the cache of their digest are kernel-api's values; making the
/// bodies and computing the digest are this kernel's.
pub use solidcraft_kernel_api::import_records::{ImportRecords, KernelForm, RecordBody, RecordMesh, RecordsDigest, SharedRecords};

/// One evaluated body packaged directly as an import record, over this kernel's body.
pub type NativeRecordBody<'a> = solidcraft_kernel_api::import_records::NativeRecordBody<'a, crate::Body>;

/// The records' hash, byte length and SHA-256, computed once by streaming their JSON through a
/// zero-allocation `std::io::Write` hasher, and kept on the records until they change
/// ([`ImportRecords::invalidate_digest`]).
pub fn records_digest(records: &ImportRecords) -> Result<&RecordsDigest> {
    records.digest_with(stream_records_digest)
}

/// Most vertices of a mesh kept as a record (as an AP242 tessellated part read from STEP text).
const MAX_MESH_VERTICES: usize = 1_000_000;
/// Most triangles of a mesh kept as a record.
const MAX_MESH_TRIANGLES: usize = 2_000_000;

/// The pcurves an importer gives the shared assembly stage for edge uses with no closed form:
/// SMLib's own, as a STEP import's are. Readers outside the kernel (cadmpeg's neutral model, in
/// `solidcraft-io`) pass this, so only the kernel uses SMLib.
pub fn import_trims() -> &'static (dyn solidcore_ops::pcurve::Trims + Sync) {
    &solidcraft_smlib::pcurves::SmlibImportTrims
}

/// The bodies an import kept as records makes, with its tree and warnings: what a STEP import
/// gives, so a design uses either the same way.
pub fn records_import(records: &ImportRecords) -> Result<StepImport> {
    records_import_with_workers(records, workers())
}

/// [`records_import`] with at most `workers` threads preparing independent original bodies and
/// placements in parallel while assembling the import in exact file order.
pub(crate) fn records_import_with_workers(records: &ImportRecords, workers: usize) -> Result<StepImport> {
    let _span = solidcraft_profile::span("import", "records.import");
    if records.bodies.len() > super::MAX_BODIES {
        return Err(KernelError::Invalid(format!("an import of {} bodies (at most {})", records.bodies.len(), super::MAX_BODIES)));
    }
    check_tree(&records.tree, records.bodies.len(), 0, &mut 0)?;
    if crate::watch::cancelled() {
        return Err(crate::watch::cancelled_error("import"));
    }
    let mut bodies = Vec::with_capacity(records.bodies.len());
    // A part placed again is one part: its copies are not counted again. One root product: the
    // first name of every issue's path is the import's own component.
    let mut report = ImportReport {
        parts: records.bodies.iter().filter(|r| r.copy_of.is_none()).count(),
        single_root: records.tree.len() == 1,
        ..ImportReport::default()
    };
    let mut warnings = Vec::with_capacity(records.warnings.len());
    for w in &records.warnings {
        if let Some((item, kind, faces, part, detail)) = decode_issue(w, &records.bodies) {
            warnings.push(detail.to_string());
            report.issues.push(ImportIssue { kind, item, part, paths: Vec::new(), faces, times: 1, detail: detail.to_string() });
        } else {
            warnings.push(w.clone());
            report.issues.push(ImportIssue {
                kind: IssueKind::File,
                item: None,
                part: String::new(),
                paths: Vec::new(),
                faces: 0,
                times: 1,
                detail: w.clone(),
            });
        }
    }
    // Why a body came in as surfaces, by the body's item, for the import's own list of them.
    let surfaced: HashMap<u64, String> =
        report.issues.iter().filter(|i| i.kind == IssueKind::ImportedAsSurfaces).filter_map(|i| Some((i.item?, i.detail.clone()))).collect();
    // Pass 1: build every distinct original body (`copy_of.is_none()`) in parallel.
    let native = records.native;
    // What a record's item cap rises with: the length of the whole record set (every body, the
    // warnings and the tree) as SolidCraft writes it again. Measured here, never a size a file
    // states. It is not the length of the text read, which can be shorter.
    let bytes = u64::try_from(records_digest(records)?.bytes).unwrap_or(u64::MAX);
    let build_part = |r: &RecordBody| match &r.own_form {
        Some(form) => own_part_of(r, form),
        None if native => native_part_of(r, bytes),
        None => part_of(r, bytes),
    };
    let original_jobs: Vec<(usize, &RecordBody)> = records.bodies.iter().enumerate().filter(|(_, r)| r.copy_of.is_none()).collect();
    let built_originals: Vec<std::result::Result<Part, String>> = if original_jobs.len() > 1 && workers > 1 {
        let made = crate::par::map_on_threads(&original_jobs, workers.min(original_jobs.len()), |(_, r)| {
            if crate::watch::cancelled() {
                return Err(String::new());
            }
            build_part(r)
        });
        if crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("import"));
        }
        made.into_iter().map(|r| r.unwrap_or_else(|| Err("record body worker panicked".into()))).collect()
    } else {
        let mut made = Vec::with_capacity(original_jobs.len());
        for (_, r) in &original_jobs {
            if crate::watch::cancelled() {
                return Err(crate::watch::cancelled_error("import"));
            }
            made.push(build_part(r));
        }
        made
    };
    // An original's part is kept for its copies whatever its own placement: a copy placed where
    // it can be still comes in when the original's placement is refused.
    let originals: HashMap<usize, std::result::Result<Part, String>> =
        original_jobs.into_iter().zip(built_originals).map(|((k, _), res)| (k, res)).collect();

    // Resolve each body's part and validate its placement; collect non-identity placements for
    // Pass 2 while identity placements clone the built body directly.
    let mut resolved_parts: Vec<std::result::Result<&Part, String>> = Vec::with_capacity(records.bodies.len());
    let mut placed_bodies: Vec<Option<std::result::Result<Body, String>>> = vec![None; records.bodies.len()];
    let mut place_jobs: Vec<(usize, &Body, M4)> = Vec::new();
    for (k, r) in records.bodies.iter().enumerate() {
        let part = match r.copy_of {
            None => match originals.get(&k) {
                Some(Ok(part)) => Ok(part),
                Some(Err(why)) => Err(why.clone()),
                None => Err("no record".into()),
            },
            Some(j) => copy_part(records, &originals, k, j),
        };
        if let Ok(part) = part {
            if let Err(why) = finite_placement(r) {
                placed_bodies[k] = Some(Err(why));
            } else {
                let m = r.placement.unwrap_or(super::IDENTITY);
                if m == super::IDENTITY {
                    placed_bodies[k] = Some(Ok(part.body.clone()));
                } else {
                    place_jobs.push((k, &part.body, m));
                }
            }
        }
        resolved_parts.push(part);
    }

    // Pass 2: run non-identity placements in parallel.
    let transformed: Vec<std::result::Result<Body, String>> = if place_jobs.len() > 1 && workers > 1 {
        let made = crate::par::map_on_threads(&place_jobs, workers.min(place_jobs.len()), |&(_, body, m)| {
            if crate::watch::cancelled() {
                return Err(String::new());
            }
            placed(body, &m).map_err(|e| e.to_string())
        });
        if crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("import"));
        }
        made.into_iter().map(|r| r.unwrap_or_else(|| Err("record placement worker panicked".into()))).collect()
    } else {
        let mut made = Vec::with_capacity(place_jobs.len());
        for &(_, body, m) in &place_jobs {
            if crate::watch::cancelled() {
                return Err(crate::watch::cancelled_error("import"));
            }
            made.push(placed(body, &m).map_err(|e| e.to_string()));
        }
        made
    };
    for ((k, _, _), res) in place_jobs.into_iter().zip(transformed) {
        placed_bodies[k] = Some(res);
    }

    // A body SMLib refuses is left out, as a STEP import leaves out a solid it cannot make, and
    // the others still come in: `kept[k]` is where record body `k` is among the bodies made.
    let mut kept = vec![None; records.bodies.len()];
    // The parts counted among the import's solids.
    let mut counted = std::collections::HashSet::new();
    for ((k, r), (part, body)) in records.bodies.iter().enumerate().zip(resolved_parts.into_iter().zip(placed_bodies)) {
        if crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("import"));
        }
        let label = if r.name.is_empty() { format!("body {}", k + 1) } else { r.name.clone() };
        // The record body whose part this is: itself, or the one it is a copy of.
        let source = r.copy_of.unwrap_or(k);
        let made = part.and_then(|part| match body {
            Some(Ok(body)) => Ok((part, body)),
            Some(Err(why)) => Err(why),
            None => Err("no record".into()),
        });
        let (part, body) = match made {
            Ok(made) => made,
            Err(why) => {
                let detail = format!("{label}: not imported: {why}");
                report.issues.push(ImportIssue {
                    kind: IssueKind::NotImported,
                    item: Some(k as u64),
                    part: r.name.clone(),
                    paths: paths_of(r),
                    faces: 0,
                    times: 1,
                    detail: detail.clone(),
                });
                warnings.push(detail);
                continue;
            }
        };
        if let Some(note) = part.body.import_note.as_deref().filter(|_| r.own_form.is_some()) {
            let detail = format!("{label}: {note}");
            report.issues.push(ImportIssue {
                kind: IssueKind::File,
                item: Some(k as u64),
                part: r.name.clone(),
                paths: paths_of(r),
                faces: 0,
                times: 1,
                detail: detail.clone(),
            });
            warnings.push(detail);
        }
        // Each face known by its record body and its face in the file (from 1: a certificate
        // takes no 0), as a STEP import knows its faces by their entities.
        let item = source as u64 + 1;
        let sources: Option<Vec<_>> = part
            .face_origin
            .iter()
            .map(|f| Some(Some(crate::FaceSource::Imported { item, face: f.checked_add(1)?, payload_sha256: None, producer: None })))
            .collect();
        let Some(sources) = sources else {
            let detail = format!("{label}: not imported: a face origin out of range");
            report.issues.push(ImportIssue {
                kind: IssueKind::NotImported,
                item: Some(k as u64),
                part: r.name.clone(),
                paths: paths_of(r),
                faces: 0,
                times: 1,
                detail: detail.clone(),
            });
            warnings.push(detail);
            continue;
        };
        // The body's colour too is from a file: kept in 0..1, as its faces' are.
        let color = r.color.map(|c| c.map(unit));
        // A mesh body has no faces from the file to know.
        let body = if sources.is_empty() { body.with_color(color) } else { body.with_color(color).with_face_sources(Some(Arc::new(sources))) };
        let body = match &r.paint {
            Some(paint) => body.with_paint(Some(body_paint(paint, &part.face_origin))),
            None => body,
        };
        // A part is counted once, by the first of its bodies that comes in.
        if part.closed && counted.insert(source) {
            report.solids += 1;
        }
        kept[k] = Some(bodies.len());
        bodies.push(ImportedBody {
            source_item: source as u64,
            face_origin: part.face_origin.clone(),
            face_numbers: None,
            name: r.name.clone(),
            common_face_name: None,
            body,
            color,
            path: r.path.clone(),
            instance: r.instance.clone(),
            closed: part.closed,
            file_faces: part.file_faces,
            refused: surfaced.get(&item).cloned(),
            hidden: r.hidden,
            layer: None,
            material: None,
        });
    }
    if crate::watch::cancelled() {
        return Err(crate::watch::cancelled_error("import"));
    }
    // A note that a body came in as surfaces was made before the body was: it goes when neither the
    // body nor a copy of it came in. Each issue has its warning at the same place.
    let came_in: std::collections::HashSet<u64> = records
        .bodies
        .iter()
        .zip(&kept)
        .enumerate()
        .filter(|(_, (_, at))| at.is_some())
        .map(|(k, (r, _))| r.copy_of.unwrap_or(k) as u64 + 1)
        .collect();
    let untrue: Vec<bool> =
        report.issues.iter().map(|i| i.kind == IssueKind::ImportedAsSurfaces && i.item.is_some_and(|item| !came_in.contains(&item))).collect();
    let mut drop = untrue.iter();
    report.issues.retain(|_| !drop.next().is_some_and(|d| *d));
    let mut drop = untrue.iter();
    warnings.retain(|_| !drop.next().is_some_and(|d| *d));
    Ok(StepImport {
        tree: renumbered(&records.tree, &kept, &bodies),
        bodies,
        warnings,
        report,
        step_tasks: Vec::new(),
        representations: Vec::new(),
        schema: String::new(),
        system: records.system.clone(),
        preprocessor: String::new(),
        description: String::new(),
        author: String::new(),
        organization: String::new(),
        authors: Vec::new(),
        organizations: Vec::new(),
        file_name: String::new(),
        time_stamp: String::new(),
        authorization: String::new(),
    })
}

/// `nodes` with each body index `k` the made body `kept[k]` is, with that body's file item, and
/// the bodies left out at their place among the node's solids, as a STEP import's tree keeps a
/// solid it could not read: a stored body name stays with its body. A node's stored left-out
/// solids (`left_out`, each at its place among the node's solids in file order) are kept where
/// they are, and the bodies take the places between them, so a body left out now is at the place
/// it had. An index past the records names no body and is dropped.
fn renumbered(nodes: &[StepNode], kept: &[Option<usize>], made: &[ImportedBody]) -> Vec<StepNode> {
    nodes
        .iter()
        .map(|n| {
            let (mut bodies, mut items) = (Vec::new(), Vec::new());
            let mut left_out = n.left_out.clone();
            let taken: std::collections::HashSet<usize> = n.left_out.iter().map(|l| l.at).collect();
            let mut at = 0usize;
            for k in &n.bodies {
                while taken.contains(&at) {
                    at = at.saturating_add(1);
                }
                match kept.get(*k) {
                    Some(Some(b)) => {
                        bodies.push(*b);
                        items.push(made.get(*b).map_or(*k as u64, |b| b.source_item));
                    }
                    Some(None) => left_out.push(LeftOut { at, item: *k as u64 }),
                    None => {}
                }
                at = at.saturating_add(1);
            }
            left_out.sort_by_key(|l| l.at);
            StepNode {
                name: n.name.clone(),
                occurrence: n.occurrence.clone(),
                transform: n.transform,
                metadata: n.metadata.clone(),
                bodies,
                items,
                left_out,
                children: renumbered(&n.children, kept, made),
            }
        })
        .collect()
}

/// [`records_import`] through the recent imports' cache ([`super::step_import_shared`]'s), keyed
/// by the records' serialised form.
pub fn records_import_shared(records: &ImportRecords) -> Result<Arc<StepImport>> {
    records_import_shared_with_workers(records, workers())
}

/// [`records_import_shared`] with at most `workers` inner worker threads, bounding nested
/// parallelism when multiple independent imports decode concurrently.
pub fn records_import_shared_with_workers(records: &ImportRecords, workers: usize) -> Result<Arc<StepImport>> {
    let digest = records_digest(records)?;
    let key = recent_key(records, digest);
    // Records are made into bodies as they are, whatever the heal preference
    // ([`crate::heals_tolerance_defects`]): never healed, so cached as a read that does not heal.
    if let Some(imp) = super::recent(key, false) {
        return Ok(imp);
    }
    let imp = Arc::new(records_import_with_workers(records, workers)?);
    super::remember(key, false, &imp, digest.bytes <= super::KEEP_SMALL_BYTES);
    Ok(imp)
}

/// The recent imports' key of `records`. Bodies in a kernel's own form come out as the kernel this
/// thread asks reads them, or not at all, so the key of such records names it.
fn recent_key(records: &ImportRecords, digest: &RecordsDigest) -> super::ImportKey {
    use std::hash::{Hash, Hasher};
    if records.bodies.iter().all(|b| b.own_form.is_none()) {
        return (digest.hash, digest.bytes, None);
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (digest.hash, solidcraft_kernel_api::asked::route_for_a_cache()).hash(&mut h);
    (h.finish(), digest.bytes, None)
}

/// Build [`SharedRecords`] and its ready [`StepImport`] directly from SolidCraft's own evaluated
/// B-rep bodies (e.g. a linked design), registering the import in the recent-reads cache so the
/// timeline evaluates it without re-parsing or re-importing through SMLib.
///
/// The records' streaming digest (hash, byte length, SHA-256) is populated eagerly without
/// allocating a full serialised JSON string.
pub fn records_from_bodies(root_name: &str, bodies: &[NativeRecordBody<'_>]) -> Result<(SharedRecords, Arc<StepImport>)> {
    let _span = solidcraft_profile::span("import", "records.from_bodies");
    if bodies.len() > super::MAX_BODIES {
        return Err(KernelError::Invalid(format!("an import of {} bodies (at most {})", bodies.len(), super::MAX_BODIES)));
    }
    let product_name = if root_name.trim().is_empty() { "Part" } else { root_name };
    let path = vec![product_name.to_string()];
    let mut record_bodies = Vec::with_capacity(bodies.len());
    let mut imported_bodies = Vec::with_capacity(bodies.len());
    let mut record_warnings = Vec::new();
    let mut imp_warnings = Vec::new();
    let mut issues = Vec::new();
    let mut solids = 0usize;
    for (k, entry) in bodies.iter().enumerate() {
        let named = |why: String| KernelError::Invalid(format!("{}: {why}", entry.name));
        let own_form = write_own_form(entry.body).map_err(|e| match e {
            // The person's own Cancel is no fault of the body.
            KernelError::Stopped(_) => e,
            e => named(e.to_string()),
        })?;
        if own_form.is_none() {
            entry.body.require_brep("linked design body")?;
        }
        // One copy for the record, one for the body: two owners, and the body is checked only where
        // its own record was not ([`crate::Body::own_record_and_body`]). A body kept in its
        // kernel's own form is the one that form gives back.
        let (brep, imported) = match &own_form {
            Some(form) => (None, read_own_form(form).map_err(named)?),
            None => entry.body.own_record_and_body().map(|(brep, body)| (Some(brep), body))?,
        };
        let face_count = brep.as_ref().map_or_else(|| imported.face_count(), |brep| brep.faces.len());
        let face_origin: Vec<u64> = (0..face_count as u64).collect();
        let sheet = brep.as_ref().is_some_and(|brep| brep.regions.len() <= 1) || entry.body.is_surface();
        let color = entry.body.color().map(|c| c.map(unit));
        let paint = entry.body.paint().cloned();
        let item = k as u64 + 1;
        let sources: Vec<_> =
            face_origin.iter().map(|f| Some(crate::FaceSource::Imported { item, face: f + 1, payload_sha256: None, producer: None })).collect();
        // The source body already named these. Do not infer blend faces here: this import is
        // cached by the records' digest, which does not include the thread's rigor.
        let unchecked: Vec<usize> = entry.body.unchecked_faces().into_iter().filter(|f| *f < face_count).collect();
        let body = imported.with_color(color).with_face_sources(Some(Arc::new(sources)));
        let body = match &paint {
            Some(paint) => body.with_paint(Some(body_paint(paint, &face_origin))),
            None => body,
        };
        let body = body.with_unchecked_faces(unchecked.clone());
        if !sheet {
            solids += 1;
        }
        for issue in &entry.issues {
            let detail =
                if issue.detail.is_empty() { format!("solid '{}': {}", entry.name, issue_kind_tag(issue.kind)) } else { issue.detail.clone() };
            record_warnings.push(record_note(Some(item), "", issue.kind, issue.faces, &detail));
            imp_warnings.push(detail.clone());
            issues.push(ImportIssue {
                kind: issue.kind,
                item: Some(item),
                part: entry.name.clone(),
                paths: Vec::new(),
                faces: issue.faces,
                times: 1,
                detail,
            });
        }
        // As [`records_import`] reads it back from the note.
        let refused = issues.iter().rfind(|i| i.kind == IssueKind::ImportedAsSurfaces && i.item == Some(item)).map(|i| i.detail.clone());
        record_bodies.push(RecordBody {
            name: entry.name.clone(),
            path: path.clone(),
            instance: None,
            color,
            paint,
            hidden: false,
            placement: None,
            brep,
            face_origin: face_origin.clone(),
            mesh: None,
            copy_of: None,
            sheet,
            unchecked_faces: unchecked,
            own_form,
        });
        imported_bodies.push(ImportedBody {
            source_item: k as u64,
            face_origin,
            face_numbers: None,
            name: entry.name.clone(),
            common_face_name: None,
            body,
            color,
            path: path.clone(),
            instance: None,
            closed: !sheet,
            file_faces: face_count,
            refused,
            hidden: false,
            layer: None,
            material: None,
        });
    }
    let tree = vec![StepNode {
        name: product_name.to_string(),
        occurrence: None,
        transform: super::IDENTITY,
        metadata: StepMetadata::default(),
        bodies: (0..imported_bodies.len()).collect(),
        items: (0..imported_bodies.len()).map(|k| k as u64).collect(),
        left_out: Vec::new(),
        children: Vec::new(),
    }];
    let report = ImportReport { parts: imported_bodies.len(), solids, issues, single_root: true, ..ImportReport::default() };
    let mut records = ImportRecords::new(record_bodies, tree.clone(), record_warnings, String::new());
    records.native = true;
    let records = SharedRecords::new(records);
    let digest = records_digest(&records)?;
    let key = recent_key(&records, digest);
    let imp = Arc::new(StepImport {
        tree,
        bodies: imported_bodies,
        warnings: imp_warnings,
        report,
        step_tasks: Vec::new(),
        representations: Vec::new(),
        schema: String::new(),
        system: String::new(),
        preprocessor: String::new(),
        description: String::new(),
        author: String::new(),
        organization: String::new(),
        authors: Vec::new(),
        organizations: Vec::new(),
        file_name: String::new(),
        time_stamp: String::new(),
        authorization: String::new(),
    });
    super::remember(key, false, &imp, digest.bytes <= super::KEEP_SMALL_BYTES);
    Ok((records, imp))
}

/// `records` with `notes` about the file added to its warnings (what a check of the bodies its
/// import `imp` made found: `imp` is [`records_import`]'s of `records`), and that import with
/// them as file issues after the records' own, as [`records_import`] makes it of the new records.
/// It is kept in the recent imports under the new records, so the design's evaluation of them
/// does not make the bodies again.
pub fn records_noted(mut records: ImportRecords, imp: &StepImport, notes: Vec<String>) -> Result<(ImportRecords, Arc<StepImport>)> {
    if notes.is_empty() {
        let imp = records_import_shared(&records)?;
        return Ok((records, imp));
    }
    // The records' own warnings come first among the import's warnings and its issues.
    let at = records.warnings.len();
    let mut noted = imp.clone();
    let issues = notes.iter().map(|w| ImportIssue {
        kind: IssueKind::File,
        item: None,
        part: String::new(),
        paths: Vec::new(),
        faces: 0,
        times: 1,
        detail: w.clone(),
    });
    let issue_at = at.min(noted.report.issues.len());
    noted.report.issues.splice(issue_at..issue_at, issues);
    let warning_at = at.min(noted.warnings.len());
    noted.warnings.splice(warning_at..warning_at, notes.iter().cloned());
    records.warnings.extend(notes);
    records.invalidate_digest();
    let digest = records_digest(&records)?;
    let noted = Arc::new(noted);
    super::remember(recent_key(&records, digest), false, &noted, digest.bytes <= super::KEEP_SMALL_BYTES);
    Ok((records, noted))
}

/// Join the faces of `record`, a surface body of faces its file writes one by one, where they meet
/// within `accuracy` mm (what the file gives for their edges and vertices), or the record's own
/// tolerance where that is more, as a STEP import joins them ([`super::apart`]). Returns what
/// there is to say of the body, for [`record_note`]; the record stays as it is where nothing is
/// joined.
pub fn record_faces_joined(record: &mut RecordBody, accuracy: f64) -> Vec<(IssueKind, String)> {
    let Some(brep) = &record.brep else { return Vec::new() };
    let tolerance = 2.0 * accuracy.max(brep.tolerance);
    // The edges are as accurate as the file says, no more: that is the tolerance they get.
    let mut brep = brep.clone();
    brep.edges.iter_mut().for_each(|e| e.tolerance = e.tolerance.max(accuracy));
    brep.vertices.iter_mut().for_each(|v| v.tolerance = v.tolerance.max(accuracy));
    let pieces = record_part(&brep, &record.face_origin, true).ok().and_then(|part| {
        let piece = |(k, face): (usize, &u64)| Some((*face, crate::surfaces::face_sheet(&part.body, k).ok()?));
        part.face_origin.iter().enumerate().map(piece).collect::<Option<Vec<(u64, Body)>>>()
    });
    let groups = super::apart::groups(&brep);
    let Some(sewn) = pieces.and_then(|pieces| super::apart::sewn(&pieces, groups, tolerance)) else { return Vec::new() };
    if let Some(part) = sewn.part {
        record.brep = Some(part.body.record().clone());
        record.sheet = !part.closed;
        record.face_origin = part.face_origin;
    }
    let said = |note| match note {
        Note::Open(why) => Some((IssueKind::OpenBody, why)),
        Note::NeedsRepair(why) => Some((IssueKind::NeedsRepair, why)),
        Note::LeftOut(_) | Note::NotSewn(_) | Note::Repaired(_) => None,
    };
    sewn.notes.into_iter().filter_map(said).collect()
}

/// `records` with the tolerance of each edge raised to a proved bound of the gap its record
/// really has between the edge and a face it bounds, where that is more than its tolerance and at
/// most `most` mm, and the edge's vertices raised with it
/// ([`solidcore_ops::curve_gap::state_pcurve_gaps`]). For a body an earlier version built and saved
/// with such a gap (#39228): the reader ([`checked_record_brep`]) takes a gap the record states,
/// and refuses one it does not. `None` where nothing is to be raised, and where something else is
/// wrong with the records, a gap has no proved bound or a larger one, or a vertex would reach its
/// limit.
#[must_use]
pub fn records_stating_their_gaps(records: &ImportRecords, most: f64) -> Option<SharedRecords> {
    let mut stated = records.clone();
    let mut raised = 0usize;
    for brep in stated.bodies.iter_mut().filter_map(|b| b.brep.as_mut()) {
        raised = raised.saturating_add(solidcore_ops::curve_gap::state_pcurve_gaps(brep, most).ok()??);
    }
    (raised > 0).then(|| SharedRecords::new(stated))
}

/// Zero-allocation streaming sink that computes the `DefaultHasher` key, exact byte length and
/// SHA-256 digest of serialised [`ImportRecords`] JSON in a single pass.
struct DigestWriter {
    hasher: std::collections::hash_map::DefaultHasher,
    sha: sha2::Sha256,
    bytes: usize,
}

impl std::io::Write for DigestWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use sha2::Digest;
        use std::hash::Hasher;
        self.hasher.write(buf);
        self.sha.update(buf);
        self.bytes = self.bytes.saturating_add(buf.len());
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn stream_records_digest(records: &ImportRecords) -> Result<RecordsDigest> {
    use sha2::Digest;
    use std::hash::{Hash, Hasher};
    let mut w = DigestWriter { hasher: std::collections::hash_map::DefaultHasher::new(), sha: sha2::Sha256::new(), bytes: 0 };
    serde_json::to_writer(&mut w, records).map_err(|e| KernelError::Invalid(format!("import records: {e}")))?;
    // Match `str::hash`, which terminates the UTF-8 byte stream with `0xff`.
    "".hash(&mut w.hasher);
    Ok(RecordsDigest { hash: w.hasher.finish(), bytes: w.bytes, sha256: format!("{:x}", w.sha.finalize()) })
}

/// The records' serialised form: what an import kept as records is, as STEP text is what a STEP
/// import is (its cache key and its bodies' certificates are of this).
pub fn records_text(records: &ImportRecords) -> Result<String> {
    serde_json::to_string(records).map_err(|e| KernelError::Invalid(format!("import records: {e}")))
}

fn issue_kind_tag(kind: IssueKind) -> &'static str {
    match kind {
        IssueKind::NotImported => "not_imported",
        IssueKind::Refused => "refused",
        IssueKind::ImportedAsSurfaces => "imported_as_surfaces",
        IssueKind::FaceLeftOut => "face_left_out",
        IssueKind::OpenBody => "open_body",
        IssueKind::FacesNotShown => "faces_not_shown",
        IssueKind::NeedsRepair => "needs_repair",
        IssueKind::Repaired => "repaired",
        IssueKind::UnitAssumed => "unit_assumed",
        IssueKind::PositionUnitAssumed => "position_unit_assumed",
        IssueKind::File => "file",
    }
}

fn parse_issue_kind_tag(tag: &str) -> Option<IssueKind> {
    match tag {
        "not_imported" => Some(IssueKind::NotImported),
        "refused" => Some(IssueKind::Refused),
        "imported_as_surfaces" => Some(IssueKind::ImportedAsSurfaces),
        "face_left_out" => Some(IssueKind::FaceLeftOut),
        "open_body" => Some(IssueKind::OpenBody),
        "faces_not_shown" => Some(IssueKind::FacesNotShown),
        "needs_repair" => Some(IssueKind::NeedsRepair),
        "repaired" => Some(IssueKind::Repaired),
        "unit_assumed" => Some(IssueKind::UnitAssumed),
        "position_unit_assumed" => Some(IssueKind::PositionUnitAssumed),
        "file" => Some(IssueKind::File),
        _ => None,
    }
}

/// A note for [`ImportRecords::warnings`] that the import's report reads back as an
/// [`ImportIssue`] of `kind`, not as one more line about the file: about the body `item` (its
/// place among the records' bodies, from 1), or with `None` about a file: the one called `file`,
/// for an import made of several, else the whole import (`file` empty). The `.sc` JSON schema stays
/// as it is.
pub fn record_note(item: Option<u64>, file: &str, kind: IssueKind, faces: usize, detail: &str) -> String {
    let tag = issue_kind_tag(kind);
    match item {
        None if file.is_empty() => format!("[file: {tag}] {detail}"),
        None => format!("[file \"{file}\": {tag}] {detail}"),
        Some(item) if faces == 0 => format!("[body #{item}: {tag}] {detail}"),
        Some(item) => format!("[body #{item}: {tag}, {faces} faces] {detail}"),
    }
}

/// What a [`record_note`] says: its body, kind, faces, the name of the body or the file, and the detail.
/// `None` for any other warning.
fn decode_issue<'a>(warning: &'a str, bodies: &[RecordBody]) -> Option<(Option<u64>, IssueKind, usize, String, &'a str)> {
    if let Some(rest) = warning.strip_prefix("[file: ") {
        let (tag, detail) = rest.split_once("] ")?;
        return Some((None, parse_issue_kind_tag(tag)?, 0, String::new(), detail));
    }
    if let Some(rest) = warning.strip_prefix("[file \"") {
        let (file, rest) = rest.split_once("\": ")?;
        let (tag, detail) = rest.split_once("] ")?;
        return Some((None, parse_issue_kind_tag(tag)?, 0, file.to_string(), detail));
    }
    let rest = warning.strip_prefix("[body #")?;
    let (item_str, rest) = rest.split_once(": ")?;
    let item: u64 = item_str.parse().ok()?;
    let idx = usize::try_from(item.checked_sub(1)?).ok()?;
    let body = bodies.get(idx)?;
    let (meta, detail) = rest.split_once("] ")?;
    let (tag, faces) = match meta.split_once(", ") {
        Some((tag, faces_str)) => {
            let faces_num = faces_str.strip_suffix(" faces")?;
            (tag, faces_num.parse::<usize>().ok()?)
        }
        None => (meta, 0),
    };
    let kind = parse_issue_kind_tag(tag)?;
    Some((Some(item), kind, faces, body.name.clone(), detail))
}

/// Where a record body left out would have been, as [`ImportIssue::paths`] (none outside any
/// product).
fn paths_of(r: &RecordBody) -> Vec<Vec<String>> {
    if r.path.is_empty() { Vec::new() } else { vec![r.path.clone()] }
}

/// `paint` with each face colour on the body's faces that come from its file face (`face_origin`,
/// the file face of each body face), as a STEP import paints them; a colour on a face the body
/// does not have is dropped. Colours and opacities from a file are hostile: each is kept in 0..1.
fn body_paint(paint: &crate::Paint, face_origin: &[u64]) -> crate::Paint {
    let by_file: std::collections::HashMap<u64, &crate::FacePaint> = paint.faces.iter().map(|f| (f.face as u64, f)).collect();
    let faces = face_origin
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let p = by_file.get(f)?;
            Some(crate::FacePaint { face: i, color: p.color.map(unit), opacity: unit(p.opacity), name: p.name.clone() })
        })
        .collect();
    crate::Paint { opacity: unit(paint.opacity), faces, name: paint.name.clone(), layer: paint.layer.clone() }
}

/// A colour channel or an opacity from a file, kept in 0..1 (1 when it is not a number).
fn unit(x: f32) -> f32 {
    if x.is_finite() { x.clamp(0.0, 1.0) } else { 1.0 }
}

/// Validate a record body from a file before turning it into a [`Part`]: structural checks and
/// geometric agreement run identically whether or not `native` is set. `bytes` is the length of
/// the whole record set `r` is one of, as SolidCraft writes it again: it raises the item cap as a
/// STEP file's length does ([`solidcore_ops::record_check::validate_file`]), so a large body
/// SolidCraft wrote can read back, up to that cap's ceiling.
fn checked_record_brep(r: &RecordBody, bytes: u64) -> std::result::Result<&Brep, String> {
    let brep = r.brep.as_ref().ok_or("no record")?;
    if r.face_origin.len() != brep.faces.len() {
        return Err(format!("{} face origins for {} faces", r.face_origin.len(), brep.faces.len()));
    }
    solidcore_ops::record_check::validate_file(brep, bytes).map_err(|e| format!("the record is invalid: {e}"))?;
    solidcore_ops::record_check::agreement(brep).map_err(|e| format!("the record's geometry disagrees: {e}"))?;
    Ok(brep)
}

/// A native SolidCraft record restored directly without an SMLib round-trip, keeping exact face
/// numbering. Records from a file are still hostile input and pass structural and geometric checks.
fn native_part_of(r: &RecordBody, bytes: u64) -> std::result::Result<Part, String> {
    if let (None, Some(mesh)) = (&r.brep, &r.mesh) {
        return mesh_part(mesh);
    }
    let brep = checked_record_brep(r, bytes)?;
    // The stored list only. Inferring blend faces from this thread's rigor would be cached under
    // the records' digest and later served to a thread with the other rigor.
    let unchecked: Vec<usize> = r.unchecked_faces.iter().copied().filter(|f| *f < brep.faces.len()).collect();
    let (brep, note) = crate::native::within_tolerance_limit(brep.clone());
    let sheet = r.sheet || brep.regions.len() <= 1;
    let body = crate::Body::from_record(brep).map_err(|e| e.to_string())?.with_unchecked_faces(unchecked);
    let body = match note {
        Some(note) => body.with_import_note(note),
        None => body,
    };
    let sheet = sheet || body.is_surface();
    Ok(Part {
        body,
        closed: !sheet,
        file_faces: r.face_origin.len(),
        face_origin: r.face_origin.clone(),
        face_numbers: None,
        refused: None,
        split_edges: 0,
    })
}

/// `body` in the form of the kernel holding it, in work held to that kernel. `None` for any other: on
/// the program's route the design has no kernel of its own, and a build without this one could not
/// read the body back.
fn write_own_form(body: &Body) -> Result<Option<KernelForm>> {
    let Some(held) = body.held_body().filter(|_| body.its_kernels_alone()) else { return Ok(None) };
    let form = crate::guard("keep a body", || Ok(solidcraft_kernel_api::asked::bypassed(|| held.write_form()).transpose()?))?;
    let Some(form) = form else { return Ok(None) };
    let measured = measures_of(held)?;
    Ok(Some(KernelForm { measured, ..form }))
}

/// What the kernel holding `held` measures of it. A body it can't measure is kept without; only a
/// Cancel is an error.
fn measures_of(held: &dyn solidcraft_kernel_api::HeldBody) -> Result<Option<solidcraft_kernel_api::FormMeasures>> {
    match crate::guard("measure a kept body", || Ok(solidcraft_kernel_api::asked::bypassed(|| held.measures()).transpose()?)) {
        Err(e) if !matches!(e, KernelError::Stopped(_)) => {
            log::info!("a kept body is not measured: {e}");
            Ok(None)
        }
        measured => Ok(measured?.map(solidcraft_kernel_api::FormMeasures::sound)),
    }
}

/// What `body`, read back from `form`, measures otherwise than when it was saved.
fn otherwise_than_saved(form: &KernelForm, body: &Body) -> std::result::Result<Option<String>, String> {
    let (Some(was), Some(held)) = (&form.measured, body.held_body()) else { return Ok(None) };
    let now = measures_of(held).map_err(|e| e.to_string())?;
    Ok(now.and_then(|now| was.otherwise_than(&now)))
}

/// A kernel's name or version from a file, which may name anything.
fn short(name: &str) -> String {
    name.chars().take(40).collect()
}

/// The body another kernel wrote as `form`, held by that kernel again. Only the kernel this thread
/// asks is asked: a design never gets a body its own kernel can't take.
fn read_own_form(form: &KernelForm) -> std::result::Result<Body, String> {
    let KernelForm { kernel, version, .. } = form;
    let kept = format!("it is kept in the form of the kernel {} ({})", short(kernel), short(version));
    let Some(asked) = solidcraft_kernel_api::asked::active().filter(|k| k.backend().0 == *kernel) else {
        return Err(format!("{kept}, which this design does not run on"));
    };
    let read = crate::guard("read a kept body", || Ok(solidcraft_kernel_api::asked::bypassed(|| asked.read_form(form)).transpose()?));
    match read {
        Ok(Some(held)) => Ok(Body::held(held)),
        Ok(None) => Err(format!("{kept}, which it does not read")),
        Err(e) => Err(format!("{kept}, which can't be read: {e}")),
    }
}

/// The part of a body kept in its kernel's own form. The faces it names in the file are that
/// kernel's, so there are as many.
fn own_part_of(r: &RecordBody, form: &KernelForm) -> std::result::Result<Part, String> {
    let body = read_own_form(form)?;
    let body = match otherwise_than_saved(form, &body)? {
        Some(note) => body.with_import_note(format!("kept by {} ({}), it now reads with {note}", short(&form.kernel), short(&form.version))),
        None => body,
    };
    let faces = body.face_count();
    if r.face_origin.len() != faces {
        return Err(format!("a body of {faces} faces that names {}", r.face_origin.len()));
    }
    let unchecked = r.unchecked_faces.iter().copied().filter(|f| *f < faces).collect();
    let closed = !r.sheet && !body.is_surface();
    Ok(Part {
        body: body.with_unchecked_faces(unchecked),
        closed,
        file_faces: faces,
        face_origin: r.face_origin.clone(),
        face_numbers: None,
        refused: None,
        split_edges: 0,
    })
}

/// The body SMLib makes of one record, checked first: a record from a file is hostile input.
fn part_of(r: &RecordBody, bytes: u64) -> std::result::Result<Part, String> {
    if let (None, Some(mesh)) = (&r.brep, &r.mesh) {
        return mesh_part(mesh);
    }
    let brep = checked_record_brep(r, bytes)?;
    // A sheet is what its record is, whatever the file says: no bounded region but the
    // infinite one's.
    let sheet = r.sheet || brep.regions.len() <= 1;
    let (brep, note) = crate::native::within_tolerance_limit(brep.clone());
    let mut part = record_part(&brep, &r.face_origin, sheet).map_err(|f| f.msg)?;
    if let Some(note) = note {
        part.body = part.body.with_import_note(note);
    }
    // A record with a closed region can have open shells beside it: the body is then a surface.
    let closed = part.closed && !part.body.is_surface();
    Ok(Part { closed, ..part })
}

/// The mesh body of a body kept as triangles, checked first: no more vertices and triangles than
/// a STEP import reads of a tessellated part, every position finite and within 10⁹ mm, and every
/// index a vertex.
fn mesh_part(mesh: &RecordMesh) -> std::result::Result<Part, String> {
    let (nv, nt) = (mesh.positions.len(), mesh.triangles.len());
    if !(1..=MAX_MESH_VERTICES).contains(&nv) || !(1..=MAX_MESH_TRIANGLES).contains(&nt) {
        return Err(format!("a mesh of {nv} vertices and {nt} triangles (at most {MAX_MESH_VERTICES} and {MAX_MESH_TRIANGLES})"));
    }
    let mut positions = Vec::with_capacity(nv);
    for p in &mesh.positions {
        if p.iter().any(|x| !(x.abs() < 1e9)) {
            return Err("a mesh vertex that is not finite or is too far out".into());
        }
        positions.push(solidcore_record::Vec3::new(p[0], p[1], p[2]));
    }
    if mesh.triangles.iter().flatten().any(|&i| usize::try_from(i).map_or(true, |i| i >= nv)) {
        return Err("a mesh triangle that names a vertex the mesh does not have".into());
    }
    let body = crate::mesh_body(&positions, &mesh.triangles).map_err(|e| e.to_string())?;
    let closed = body.is_closed_mesh();
    Ok(Part { body, closed, file_faces: 0, face_origin: Vec::new(), face_numbers: None, refused: None, split_edges: 0 })
}

/// The part of body `k`, a copy of body `j`: `j`'s, which must be an earlier original that
/// imported.
fn copy_part<'a>(
    records: &ImportRecords,
    originals: &'a HashMap<usize, std::result::Result<Part, String>>,
    k: usize,
    j: usize,
) -> std::result::Result<&'a Part, String> {
    if j >= k {
        return Err(format!("a copy of body {}, which does not come before it", j.saturating_add(1)));
    }
    if records.bodies.get(j).is_none_or(|o| o.copy_of.is_some()) {
        return Err(format!("a copy of body {}, which is itself a copy", j + 1));
    }
    originals.get(&j).and_then(|res| res.as_ref().ok()).ok_or_else(|| format!("a copy of body {}, which was not imported", j + 1))
}

/// The body's placement, when it has one, is finite.
fn finite_placement(r: &RecordBody) -> std::result::Result<(), String> {
    match r.placement {
        Some(m) if m.iter().flatten().any(|x| !x.is_finite()) => Err("a placement that is not finite".into()),
        _ => Ok(()),
    }
}

/// Every node's bodies index one of `count` bodies, and the tree is no deeper and has no more
/// nodes ([`super::MAX_VISITS`], counted in `visits` over every root) than an assembly the STEP
/// reader reads.
fn check_tree(nodes: &[StepNode], count: usize, depth: usize, visits: &mut usize) -> Result<()> {
    if depth > super::MAX_ASSEMBLY_DEPTH {
        return Err(KernelError::Invalid("an import's product tree nested too deeply".into()));
    }
    for n in nodes {
        *visits += 1;
        if *visits > super::MAX_VISITS {
            return Err(KernelError::Invalid(format!("an import's product tree of more than {} products", super::MAX_VISITS)));
        }
        if n.bodies.iter().any(|b| *b >= count) {
            return Err(KernelError::Invalid(format!("product `{}` names a body the import does not have", n.name)));
        }
        if n.transform.iter().flatten().any(|x| !x.is_finite()) {
            return Err(KernelError::Invalid(format!("product `{}` has a placement that is not finite", n.name)));
        }
        check_tree(&n.children, count, depth + 1, visits)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "records_tests.rs"]
mod tests;
