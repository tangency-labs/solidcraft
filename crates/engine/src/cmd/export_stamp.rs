//! An export's provenance stamp (`solidcraft_io::export_stamp`): the stamp for the design as it is
//! now, the line a drawing export draws for it, and `file.verify_export`, which checks a stamped
//! export against a design file.
//!
//! The stamp's design fingerprint is the design file's ([`solidcraft_io::design_content_sha256`])
//! when the design has no unsaved changes and its file is as it was opened or saved, so an export
//! of a saved design matches that file exactly; otherwise it is the fingerprint of what saving now
//! would write, so it matches the file once saved. The signer is named only when the newest
//! signature covers exactly the content exported: an export with unsaved changes is never stamped
//! as signed. Signing itself is unchanged (the desktop app's Save, with GnuPG); the browser stamps
//! but cannot sign.

use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_geom::Aabb2;
use solidcraft_geom::paper::text::Font;
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_io::export_stamp::{ExportStamp, StampedKind};
use solidcraft_io::{DesignStampFacts, ProvenanceStatus};
use solidcraft_kernel::api::record::Vec2;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::export_stamp::{ExportSignature, StampReport, VerifyExportParams, VerifyExportResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const VERIFY: &str = "file.verify_export";
const VERIFY_CONTRACT: TypedContract<VerifyExportParams> = TypedContract::new();
/// The stamp line's capital height on the sheet, mm: the smallest lettering ISO 3098 lists.
const LINE_HEIGHT_MM: f64 = 1.8;
/// Its distance from the drawing border (or the paper's edge), mm.
const LINE_INSET_MM: f64 = 2.0;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(VERIFY, "Verify Export", crate::checked!("file.verify_export", verify))
    .any_part()
    .icon("shield")
    .noundo()
    .contract(&VERIFY_CONTRACT)
    .output(output_schema_for::<VerifyExportResult>)
    .params("path: an exported .pdf, .svg, .step or .obj file; design? (default: the design's current file) → {path, kind, design, status: match | changed | not_stamped, stamp?: {design, drawing?, revision?, design_hash, provenance_head?, signer?, signer_fingerprint?, version}, design_hash, provenance_head?, provenance_head_matches?, revision_in_design?, newest_revision?, signature: {status: unsigned | valid | not_covered | invalid | unsupported, reason?, covers_export, record?, signer?, fingerprint?}}. Checks the provenance stamp a drawing export (stamp, on by default for PDF) or a STEP or OBJ export (stamp: true) carries against the design file: match when the export was made from exactly the file's content, changed when the design changed since; which drawing revision it shows and whether the design still lists it; and whether a verified signed save of the design signed the exported content. An unsigned design reports signature status unsigned, not an error. Reads local files only.")];

/// The design's stamp facts as it is now: its file's when nothing changed since it was opened or
/// saved, else those of what saving now would write.
fn current_facts(s: &Session) -> std::result::Result<DesignStampFacts, String> {
    if let Some(path) = s.path.as_deref()
        && !s.is_dirty()
        && !s.disk_changed()
        && let Ok(facts) = solidcraft_io::design_stamp_facts_file(path)
    {
        return Ok(facts);
    }
    let json = s.path.as_deref().is_some_and(|path| path.to_ascii_lowercase().ends_with(".json"));
    let bytes = if json {
        solidcraft_io::write_design(&s.design_saved(s.path.as_deref())).map_err(|e| e.to_string())?
    } else {
        s.container_bytes(s.path.as_deref(), solidcraft_io::DesignCompression::Fast, false, false, None, true).map_err(|e| e.to_string())?
    };
    let content = solidcraft_io::design_content_sha256(&bytes).map_err(|e| e.to_string())?;
    // Unsaved content is signed by nothing; the chain it would extend is the session's.
    let head = s.provenance_chain.as_ref().and_then(|chain| chain.records.last()).map(|record| hex_sha256(record));
    Ok(DesignStampFacts { content, provenance: None, head, signed_contents: Vec::new() })
}

fn hex_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

/// The stamp for the design as it is now. Fails only when the design's content can't be read or
/// written, which then says why.
pub(crate) fn design_stamp(s: &Session) -> std::result::Result<ExportStamp, String> {
    let facts = current_facts(s)?;
    let mut stamp = ExportStamp::new(&s.doc.name, &facts.content);
    stamp.provenance_head = facts.head;
    if let Some(newest) = facts.provenance.as_ref().filter(|report| report.status == ProvenanceStatus::Valid).and_then(|report| report.newest()) {
        stamp.signer = Some(newest.signer.label());
        stamp.signer_fingerprint = Some(newest.signer.fingerprint());
    }
    Ok(stamp)
}

/// The newest revision of `sheet`, as its title block's revision fields read it.
pub(crate) fn sheet_revision(d: &Drawing, sheet: u64) -> Option<String> {
    d.revisions.newest(d.revisions.per_sheet.then_some(sheet)).map(|row| row.revision.clone()).filter(|r| !r.trim().is_empty())
}

/// The stamp's line for one sheet, as a group to paint over the sheet and the fonts it uses: in the
/// drawing border's bottom left corner, or above what it would run into there: the title block, and
/// `tables`, the boxes round the tables the sheet drew (#40404); in the corner still where no room is
/// left above them inside the drawing space.
pub(crate) fn sheet_line(d: &Drawing, sheet: u64, line: &str, tables: &[Aabb2]) -> std::result::Result<(Group, Vec<Font>), String> {
    let record = d.sheets.iter().find(|s| s.id == sheet).ok_or("the sheet is gone")?;
    let resolved = d.resolved_sheet(record).map_err(|e| e.to_string())?;
    let space = resolved.drawing_space().map_err(|e| e.to_string())?;
    // The built-in font, in the drawing's language: the stamp reads the same on every sheet.
    let fonts = solidcraft_sketch::PaperFonts::new("", &d.language, true);
    let style = solidcraft_sketch::TextStyle::default();
    let at = Vec2::new(space.min.x + LINE_INSET_MM, space.min.y + LINE_INSET_MM);
    let set = |at: Vec2| fonts.text(line, at, LINE_HEIGHT_MM, 0.0, &style).map_err(|e| e.to_string());
    let (mut runs, mut used) = set(at)?.ok_or("the stamp sets no text")?;
    let reach = runs.iter().map(|run| run.reach()).fold(0.0_f64, f64::max);
    let block = resolved.title_block_outline().map_err(|e| e.to_string())?;
    let clear: Vec<&Aabb2> = block.iter().chain(tables).collect();
    // A line standing on `y` runs into a box it shares width with, from its baseline up.
    let hits = |b: &Aabb2, y: f64| b.min.x < at.x + reach && b.max.x > at.x && b.min.y < y + LINE_HEIGHT_MM * 2.0 && b.max.y > y;
    // Each move lifts the line above at least one box more, so one move per box settles it.
    let (mut y, mut moved) = (at.y, false);
    for _ in 0..clear.len() {
        let Some(top) = clear.iter().filter(|b| hits(b, y)).map(|b| b.max.y).reduce(f64::max) else { break };
        (y, moved) = (top + LINE_INSET_MM, true);
    }
    // A table up to the top of the drawing space leaves no room above: the line stays in its corner,
    // over the table, rather than off the paper with the export calling the sheet stamped.
    if moved && y + LINE_HEIGHT_MM * 2.0 <= space.max.y {
        (runs, used) = set(Vec2::new(at.x, y))?.ok_or("the stamp sets no text")?;
    }
    Ok((Group { object: sheet, kind: ObjectKind::Provenance, items: runs.into_iter().map(Item::Text).collect() }, used))
}

/// A stamp as a reply reports it, with the line a drawing export drew (the first page's).
pub(crate) fn report(stamp: &ExportStamp, line: Option<String>) -> StampReport {
    StampReport {
        design: stamp.design.clone(),
        drawing: stamp.drawing.clone(),
        revision: stamp.revision.clone(),
        design_hash: stamp.design_hash.clone(),
        provenance_head: stamp.provenance_head.clone(),
        signer: stamp.signer.clone(),
        signer_fingerprint: stamp.signer_fingerprint.clone(),
        version: stamp.version.clone(),
        line,
    }
}

/// `file.verify_export`.
fn verify(s: &mut Session, p: &Value) -> Result<Value> {
    let request: VerifyExportParams = crate::schema::read(VERIFY, p)?;
    let path = request.path.trim().to_owned();
    if path.is_empty() {
        return Err(bad(VERIFY, "`path` names the exported file"));
    }
    let design = match request.design.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        Some(design) => design.to_owned(),
        None => s.path.clone().ok_or_else(|| bad(VERIFY, "the design has no file yet: give `design`"))?,
    };
    let bytes =
        solidcraft_io::vfs::read(&path, solidcraft_io::export_stamp::MAX_STAMPED_BYTES).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    let (kind, stamp) = solidcraft_io::export_stamp::read(&bytes).ok_or_else(|| bad(VERIFY, format!("{path}: not a PDF, SVG, STEP or OBJ file")))?;
    let facts = solidcraft_io::design_stamp_facts_file(&design).map_err(|e| EngineError::Other(format!("{design}: {e}")))?;
    let mut signature = match &facts.provenance {
        None => ExportSignature { status: "unsigned".into(), reason: None, covers_export: false, record: None, signer: None, fingerprint: None },
        Some(report) => {
            let checked = super::file::signature_report_for(report);
            ExportSignature { status: checked.status, reason: checked.reason, covers_export: false, record: None, signer: None, fingerprint: None }
        }
    };
    let Some(stamp) = stamp else {
        let reply = VerifyExportResult {
            path,
            kind: kind.name().into(),
            design,
            status: "not_stamped".into(),
            stamp: None,
            design_hash: facts.content,
            provenance_head: facts.head,
            provenance_head_matches: None,
            revision_in_design: None,
            newest_revision: None,
            signature,
        };
        return serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()));
    };
    // The record that signed exactly the exported content, newest first.
    if let Some(report) = &facts.provenance
        && let Some(index) = facts.signed_contents.iter().rposition(|content| *content == stamp.design_hash)
        && let Some(record) = report.records.get(index)
    {
        signature.covers_export = true;
        signature.record = Some(index);
        signature.signer = Some(record.signer.label());
        signature.fingerprint = Some(record.signer.fingerprint());
    }
    let (revision_in_design, newest_revision) = drawing_revisions(&design, kind, &stamp);
    let reply = VerifyExportResult {
        path,
        kind: kind.name().into(),
        design,
        status: if stamp.design_hash == facts.content { "match" } else { "changed" }.into(),
        provenance_head_matches: stamp.provenance_head.as_ref().map(|head| facts.head.as_ref() == Some(head)),
        stamp: Some(report(&stamp, None)),
        design_hash: facts.content,
        provenance_head: facts.head,
        revision_in_design,
        newest_revision,
        signature,
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// Whether the design's drawing the stamp names still lists the stamped revision, and its newest
/// revision now. Nothing for a STEP or OBJ file or a stamp naming no drawing.
fn drawing_revisions(design: &str, kind: StampedKind, stamp: &ExportStamp) -> (Option<bool>, Option<String>) {
    let Some(name) = stamp.drawing.as_deref().filter(|_| !matches!(kind, StampedKind::Step | StampedKind::Obj)) else { return (None, None) };
    let Ok(bytes) = solidcraft_io::vfs::read(design, solidcraft_io::limits::max_design_bytes()) else { return (None, None) };
    let Ok(doc) = solidcraft_io::read_design(&bytes) else { return (None, None) };
    let Some(drawing) = doc.drawings.iter().find(|d| d.name == name) else { return (None, None) };
    let rows = drawing.revisions.rows();
    let newest = rows.last().map(|row| row.revision.clone());
    let listed = stamp.revision.as_ref().map(|revision| rows.iter().any(|row| &row.revision == revision));
    (listed, newest)
}
