//! `drawing.export` (#4890 A7): one sheet of the open drawing written out from its scene
//! ([`crate::drawing_scene::build`]), the scene the sheet page draws, so a file shows what the page
//! does: SVG, PNG at a chosen dpi and colour, or a vector PDF at the sheet's paper size, which can
//! hold several sheets, one page each, or DXF in millimetres with a layer for each kind of line. A
//! sheet with a view or sketch that failed, an image that won't decode or a picture that can't be drawn isn't
//! written; the refusal names them. Without a path the reply holds an SVG's or DXF's text; a PNG or
//! PDF is a file and needs a path (the app's own print takes the PDF's bytes in-process,
//! [`print_pdf`]). Both can be on a blue paper (#10679).

use std::path::Path;

use serde_json::Value;
use solidcraft_doc::drawing::DEFAULT_DPI;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::ids;
use solidcraft_geom::Aabb2;
use solidcraft_geom::paper::line::LineKind;
use solidcraft_geom::paper::{GridReport, Group, MAX_RECORDS, ObjectKind, Pictures, Prepared, Scene};
use solidcraft_io::MAX_DRAWING_BYTES;
use solidcraft_io::paper::{DPI, Lines, MAX_PICTURE_DPI, PaperColour, PdfMetadata, PdfOptions, PdfPictures, PngColour, PngOptions};

use super::CommandSpec;
use crate::drawing_pictures::SheetPictures;
use crate::drawing_scene::{FillStatus, SheetScene, SketchStatus, Status, ViewOmission, sheet_id};
use crate::params::bad;
use crate::schema::drawing_check::Finding;
use crate::schema::drawing_export::{
    ExportColour, ExportFormat, ExportParams, ExportReport, ExportResult, PictureKind, PictureOmission, PrintParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "drawing.export";
const CONTRACT: TypedContract<ExportParams> = TypedContract::new();
const PRINT: &str = "drawing.print";
const PRINT_CONTRACT: TypedContract<PrintParams> = TypedContract::new();
/// The longest path taken, in bytes, as the view DXF's.
const MAX_PATH_BYTES: usize = 4096;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Export Sheet", crate::checked!("drawing.export", export))
    .at("DRAWING REVIEW", "OUTPUT")
    .icon("export")
    .in_drawing()
    .noundo()
    .doc_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<ExportResult>)
    .params("sheet: id or name; format?: svg (default) | png | pdf | dxf (millimetres, layers VISIBLE, THIN, HIDDEN, DASHED, TEXT and FILL, each entity at its line's weight; pictures are left out and counted in report.pictures_left_out, with one entry per picture in report.picture_omissions); pdf only: text?: text (default: real text in an embedded font, selectable and searchable, with the same look) | outlines (glyph outlines only, no text in the file), sheets?: [id or name, ...], one page each in that order (a pdf given neither sheet nor sheets holds every sheet, in the drawing's order), each page the sheet's paper size, its lines and text vector, shaded views and images embedded; path?: a file with the format's extension, required for png and pdf (else the reply holds an svg's or dxf's text, at most 64 MiB); new_file?: true refuses an existing destination (default false); png only: dpi?: 25 to 2400 (default the sheet's own), colour?: grey (default) | black_white | rgb | transparent; paper?: white (default) | blueprint | prussian_blue, whose png is rgb; lines?: black (default: one ink for every line and word, black on white paper) | kinds (on white paper, each kind in its own colour: a view's hidden lines magenta; a view's chain lines, centre marks and centre lines red; the lines, leaders and arrowheads of dimensions, notes, balloons, feature control frames and datum feature symbols green; their words, and the words of centre annotations and view labels, blue; other lines, fills and words stay black); line_colours?: {hidden?, centre?, line?, text?}, each [r, g, b] as sRGB bytes 0 to 255, your own colour for that kind in place of SolidCraft's, read only when lines is kinds (a kind not given keeps SolidCraft's; another key is refused); lines and line_colours change nothing on a blue paper, in a grey or black_white png or in a dxf; stamp?: bool (pdf, svg and png; default true for pdf, false for svg and png; refused for dxf): a small provenance line in each sheet's bottom left corner, or above its title block where the line would run into it (`<design> | Rev <revision> | ID <12 hex> | Prov <12 hex> | Signed: <signer's name> (key <last 8 hex of its fingerprint>)`, never the user id's email address; `Unsigned` for a design with no signature), on a PROVENANCE layer, and in a pdf (XMP and Info entries) or svg (<metadata>) the full design hash, provenance head, drawing, revision, signer fingerprint and SolidCraft version, which file.verify_export checks → {sheet, pages? (a pdf's sheets), format, bytes, path | svg | dxf, report: {widths_snapped, pieces_merged, pixels?: [width, height], pictures_left_out?, picture_omissions?: [{sheet, sheet_name, kind: image|shaded_view|title_block_logo, id, name?}]}, stamp?: {design, drawing?, revision?, design_hash, provenance_head?, signer?, signer_fingerprint?, version, line}, stamp_note? (why a stamp asked for is not in the file), views: [{view, status: drawn|placeholder|failed, reason?, stats?}]}. The sheet as drawing.scene draws it: its drawing border, each image on it, then each view's lines, then centre annotations, parts lists and revision tables, then its title block's lines. Refused, naming them, while any view or sketch on the sheet failed or any fill failed or lost its boundary or any image won't decode; a placeholder view draws nothing. Omitted centre annotations are listed in annotation_failures with their reasons. What lies outside a sheet written is listed in outside_sheet: [{kind: outside_sheet, sheet, object: {kind, id}, why}], as drawing.check lists it for those sheets, in page order (a view outside its sheet's drawing space or over its title block; a dimension, centre annotation, balloon, image or table off the paper); the file is written all the same. A view of another configuration evaluates a copy of the design; the design is unchanged."),
    CommandSpec::new(PRINT, "Print Drawing", crate::checked!("drawing.print", print))
        .at("DRAWING REVIEW", "OUTPUT")
        .icon("export")
        .key("Ctrl+P")
        .in_drawing()
        .noundo()
        .doc_only()
        .contract(&PRINT_CONTRACT)
        .output(output_schema_for::<ExportResult>)
        .params("path: a .pdf file; lines?: black (default) | kinds; line_colours?: {hidden?, centre?, line?, text?}, read only when lines is kinds; both as drawing.export's → as drawing.export's for a pdf. The drawing as one vector PDF for printing, one page per sheet in the drawing's order, each page its sheet's paper size and asking a viewer to print it at actual size (PrintScaling None): drawing.export with format pdf and the sheets not left out of printing (excluded.print, the sheet panel's Print this sheet). Refused when every sheet is left out. Its outside_sheet lists what lies outside any sheet, as drawing.export's does; the PDF is written all the same. The window opens it in the system's PDF viewer (a new tab in a browser) to print from there."),
];

/// A document held for the reply, refused once it passes `limit` bytes: a larger one goes to a file.
struct Held {
    bytes: Vec<u8>,
    limit: usize,
}

impl std::io::Write for Held {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.bytes.len().saturating_add(buf.len()) > self.limit {
            return Err(std::io::Error::other(format!("over {} MiB for the reply: give a path", self.limit >> 20)));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A sheet drawn for a file. Refused, naming them, while any view, sketch or fill on it failed.
fn drawn_sheet(s: &mut Session, d: &Drawing, sheet: u64) -> Result<SheetScene> {
    let built = crate::drawing_scene::as_shown(s, d, sheet)?;
    let failed: Vec<String> = built
        .views
        .iter()
        .filter_map(|v| match (&v.status, &v.left_out) {
            (Status::Failed(why), _) | (_, Some(ViewOmission::Tessellation(why))) => Some(format!("{} ({why})", ids::encode(v.view))),
            _ => None,
        })
        .collect();
    let failed_sketches: Vec<String> = built
        .sketches
        .iter()
        .filter_map(|sketch| match &sketch.status {
            SketchStatus::Failed(why) => Some(format!("{} ({why})", ids::encode(sketch.sketch))),
            SketchStatus::Drawn => None,
        })
        .collect();
    let failed_fills: Vec<String> = built
        .fills
        .iter()
        .filter_map(|fill| match &fill.status {
            FillStatus::Drawn => None,
            FillStatus::LostBoundary(reason) => Some(format!("{} (lost boundary: {reason})", ids::encode(fill.fill))),
            FillStatus::Failed(reason) => Some(format!("{} ({reason})", ids::encode(fill.fill))),
        })
        .collect();
    let mut failures = Vec::new();
    if !failed.is_empty() {
        failures.push(format!("views on the sheet failed: {}", failed.join(", ")));
    }
    if !failed_sketches.is_empty() {
        failures.push(format!("sketches on the sheet failed: {}", failed_sketches.join(", ")));
    }
    if !failed_fills.is_empty() {
        failures.push(format!("fills on the sheet failed or lost their boundary: {}", failed_fills.join(", ")));
    }
    if !failures.is_empty() {
        return Err(bad(CMD, format!("not written: {}", failures.join("; "))));
    }
    Ok(built)
}

/// The sheets a call names, in its order: `sheet`, or a PDF's `sheets`, or every sheet for a PDF
/// that names none.
fn chosen_sheets(d: &Drawing, request: &ExportParams) -> Result<Vec<u64>> {
    let pdf = request.format == ExportFormat::Pdf;
    match (&request.sheet, &request.sheets) {
        (Some(_), Some(_)) => Err(bad(CMD, "give `sheet` or `sheets`, not both")),
        (Some(sheet), None) => Ok(vec![sheet_id(d, sheet, CMD)?]),
        (None, Some(_)) if !pdf => Err(bad(CMD, "`sheets` is for pdf only: give one `sheet`")),
        (None, Some(sheets)) => {
            if sheets.is_empty() {
                return Err(bad(CMD, "`sheets` names at least one sheet"));
            }
            let mut ids = Vec::with_capacity(sheets.len().min(d.sheets.len()));
            for named in sheets {
                let id = sheet_id(d, named, CMD)?;
                if ids.contains(&id) {
                    return Err(bad(CMD, format!("`sheets` names sheet `{named}` twice")));
                }
                ids.push(id);
            }
            Ok(ids)
        }
        (None, None) if pdf => {
            if d.sheets.is_empty() {
                return Err(bad(CMD, "the drawing has no sheets"));
            }
            Ok(d.sheets.iter().map(|sheet| sheet.id).collect())
        }
        (None, None) => Err(bad(CMD, "`sheet` is needed: give its id or name")),
    }
}

/// The sheets Print puts in its PDF, as `drawing.export`'s `sheets`: every sheet not left out of
/// printing (`Excluded::print`, the sheet panel's "Print this sheet"), in the drawing's order
/// (#31807). None for a drawing with no sheet, which the export refuses in its own words.
fn printed_sheets(s: &mut Session) -> Result<Option<Value>> {
    let d = s.drawing(PRINT)?;
    if d.sheets.is_empty() {
        return Ok(None);
    }
    let printed: Vec<Value> = d.sheets.iter().filter(|sheet| !sheet.excluded.print).map(|sheet| Value::String(ids::encode(sheet.id))).collect();
    if printed.is_empty() {
        return Err(bad(PRINT, "every sheet is left out of printing: set a sheet to print, or write the sheets by name with drawing.export"));
    }
    Ok(Some(Value::Array(printed)))
}

/// `drawing.print`: the drawing's PDF, as `drawing.export` writes it for the sheets not left out
/// of printing, asking a viewer to print it at actual size.
fn print(s: &mut Session, p: &Value) -> Result<Value> {
    let request: PrintParams = crate::schema::read(PRINT, p)?;
    let mut params = serde_json::json!({"format": "pdf", "lines": request.lines, "line_colours": request.line_colours});
    if let Some(sheets) = printed_sheets(s)? {
        params["sheets"] = sheets;
    }
    if let Some(path) = request.path {
        params["path"] = Value::String(path);
    }
    reply_value(export_reply(s, &params, None, true)?)
}

/// The open drawing's PDF for the app's own print.
#[derive(Debug)]
pub struct PrintedPdf {
    /// The PDF, never as text.
    pub bytes: Vec<u8>,
    /// What lies outside its sheets, as `drawing.print`'s reply lists it.
    pub outside_sheet: Vec<Finding>,
}

/// The open drawing's PDF for printing, every printed sheet a page, as `drawing.print` writes it: its bytes,
/// for the app to hand to a viewer, and what lies outside its sheets, as the command's reply says.
pub fn print_pdf(s: &mut Session) -> Result<PrintedPdf> {
    let mut bytes = Vec::new();
    let mut params = serde_json::json!({"format": "pdf"});
    if let Some(sheets) = printed_sheets(s)? {
        params["sheets"] = sheets;
    }
    let outside_sheet = export_reply(s, &params, Some(&mut bytes), true)?.outside_sheet;
    Ok(PrintedPdf { bytes, outside_sheet })
}

/// The resolution sheet `sheet`'s pictures (its shaded views) are embedded at in an SVG or a PDF,
/// in dots per inch: the sheet's own, at most [`MAX_PICTURE_DPI`], the finest a picture is drawn
/// at, as `drawing.view.snapshot` reports a picture's grid.
fn picture_dpi(d: &Drawing, sheet: u64) -> f64 {
    d.sheets.iter().find(|s| s.id == sheet).map_or(DEFAULT_DPI, |s| s.dpi).min(MAX_PICTURE_DPI)
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    reply_value(export_reply(s, p, None, false)?)
}

fn reply_value(reply: ExportResult) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// `drawing.export`; with `bytes` and no path, the document goes there rather than to a file or the
/// reply. A PDF asks a viewer to print it at actual size when `actual_size` (Print), and leaves the
/// viewer its own choice otherwise (Export), as it always has.
fn export_reply(s: &mut Session, p: &Value, bytes_out: Option<&mut Vec<u8>>, actual_size: bool) -> Result<ExportResult> {
    let request: ExportParams = crate::schema::read(CMD, p)?;
    let d = s.drawing(CMD)?.clone();
    let sheets = chosen_sheets(&d, &request)?;
    let sheet = sheets[0];
    let paper: Option<PaperColour> = request.paper.into();
    let lines: Lines = request.lines.with(request.line_colours);
    let png = match request.format {
        ExportFormat::Svg => None,
        ExportFormat::Pdf => {
            if paper.is_some() {
                return Err(bad(CMD, "a pdf is on white paper: `paper` is for svg and png"));
            }
            None
        }
        ExportFormat::Png => {
            // The sheet's own resolution unless the call gives one.
            let own = d.sheets.iter().find(|s| s.id == sheet).map(|s| s.dpi);
            let dpi = request.dpi.or(own).unwrap_or(PngOptions::default().dpi);
            if !DPI.contains(&dpi) {
                return Err(bad(CMD, "`dpi` is 25 to 2400"));
            }
            let colour = match (paper, request.colour) {
                (None, colour) => colour.unwrap_or_default().into(),
                (Some(paper), None | Some(ExportColour::Rgb)) => PngColour::On(paper),
                (Some(_), Some(_)) => return Err(bad(CMD, "a blue `paper` is rgb: `grey`, `black_white` and `transparent` are for white paper")),
            };
            Some(PngOptions { dpi, colour })
        }
        ExportFormat::Dxf => {
            if paper.is_some() {
                return Err(bad(CMD, "a dxf has no paper: `paper` is for svg and png"));
            }
            None
        }
    };
    if request.text.is_some() && request.format != ExportFormat::Pdf {
        return Err(bad(CMD, "`text` is for pdf only"));
    }
    if request.stamp == Some(true) && request.format == ExportFormat::Dxf {
        return Err(bad(CMD, "`stamp` is for pdf, svg and png: a dxf holds only lines"));
    }
    // A PDF is stamped unless the call says not to; an SVG or PNG only when it asks.
    let wants_stamp = request.format != ExportFormat::Dxf && request.stamp.unwrap_or(request.format == ExportFormat::Pdf);
    if png.is_none() && (request.dpi.is_some() || request.colour.is_some()) {
        return Err(bad(CMD, "`dpi` and `colour` are for png only"));
    }
    let extension = request.format.extension();
    if request.new_file && request.path.is_none() {
        return Err(bad(CMD, "`new_file` needs a `path`"));
    }
    // A PNG or PDF is a file: it is written to one, never put in the reply as text.
    if request.path.is_none() && bytes_out.is_none() && matches!(request.format, ExportFormat::Png | ExportFormat::Pdf) {
        return Err(bad(CMD, format!("a {} is written to a file: give `path`", if request.format == ExportFormat::Png { "PNG" } else { "PDF" })));
    }
    if let Some(path) = &request.path {
        let named = Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case(extension));
        if path.len() > MAX_PATH_BYTES || !named {
            return Err(bad(CMD, format!("path must be a .{extension} file")));
        }
        solidcraft_io::vfs::check(path).map_err(|e| EngineError::Other(e.to_string()))?;
    }
    let mut drawn = Vec::with_capacity(sheets.len());
    // What lies outside each sheet is read before anything is written, by the check's own rule. It
    // needs the sheet's border and title block laid out, as the scene just built does, so a sheet
    // that is drawn is never refused here.
    let mut outside_sheet = Vec::new();
    for &sheet in &sheets {
        let built = drawn_sheet(s, &d, sheet)?;
        outside_sheet.extend(super::drawing_check::outside_sheet(&d, sheet, &built, CMD)?);
        drawn.push(built);
    }
    // The stamp's line goes over each sheet written, after what lies outside the sheet is read, so
    // it is never among those findings. A stamp that can't be made leaves the file unstamped and
    // says why; the file is written all the same.
    let mut stamp = None;
    let mut stamp_note = None;
    if wants_stamp {
        match stamp_sheets(s, &d, &sheets, &mut drawn) {
            Ok(made) => stamp = Some(made),
            Err(why) => stamp_note = Some(format!("not stamped: {why}")),
        }
    }
    let mut pictures = Vec::with_capacity(sheets.len());
    for &sheet in &sheets {
        pictures.push(SheetPictures::new(s, &d, sheet).map_err(|e| bad(CMD, e))?);
    }
    let mut scenes: Vec<Prepared> = Vec::with_capacity(drawn.len());
    for built in &drawn {
        scenes.push(built.scene.prepare().map_err(|e| bad(CMD, e.to_string()))?);
    }
    let prepared = &scenes[0];
    let mut pictures_left_out = None;
    let mut picture_omissions = Vec::new();
    let (document, grid, pixels) = match (request.format, png) {
        (ExportFormat::Dxf, _) => {
            // Each stroke is read against its own view's line group, or its sheet's.
            let record = d.sheets.iter().find(|s| s.id == sheet);
            let sheet_group = record.and_then(|s| s.line_group).unwrap_or(d.line_group);
            let wide = |object: u64| {
                // A placed symbol's lines are in the line group of the view it is anchored to, else the sheet's.
                let view = d.placed_symbols.by_id(object).and_then(|placed| placed.anchor.view()).unwrap_or(object);
                let group = d.resolve_view(view).map_or(sheet_group, |view| view.line_group.value);
                LineKind::Visible.width_mm(group)
            };
            let mut omitted = |group: &Group, picture: &solidcraft_geom::paper::Picture| {
                let (kind, id, name) = match group.kind {
                    ObjectKind::View => {
                        let name = d.view(group.object).filter(|v| !v.name.is_empty()).map(|v| v.name.clone());
                        (PictureKind::ShadedView, group.object, name)
                    }
                    ObjectKind::TitleBlock => {
                        // A logo's source is local to this scene. Name its file, as drawing.title_block.logo does.
                        let file = pictures[0].image_id(picture.source).unwrap_or(group.object);
                        (PictureKind::TitleBlockLogo, file, None)
                    }
                    _ => (PictureKind::Image, group.object, None),
                };
                picture_omissions.push(PictureOmission {
                    sheet: ids::encode(sheet),
                    sheet_name: record.map_or_else(|| ids::encode(sheet), |s| s.name.clone()),
                    kind,
                    id: ids::encode(id),
                    name,
                });
            };
            let (dxf, report) = solidcraft_io::paper::paper_dxf_with_omissions(prepared, &wide, &mut omitted).map_err(|e| bad(CMD, e.to_string()))?;
            pictures_left_out = Some(report.pictures_left_out);
            (dxf.into_bytes(), GridReport::default(), None)
        }
        (ExportFormat::Pdf, _) => {
            let sources: Vec<&dyn Pictures> = pictures.iter().map(|p| p as &dyn Pictures).collect();
            let resolutions: Vec<f64> = sheets.iter().map(|&sheet| picture_dpi(&d, sheet)).collect();
            let options = PdfOptions {
                title: Some(d.name.clone()).filter(|name| !name.is_empty()),
                output_time: None,
                layers: true,
                actual_size,
                text: request.text.unwrap_or_default().into(),
            };
            let xmp = stamp.as_ref().map(|(stamp, _)| stamp.xmp()).unwrap_or_default();
            let info = stamp.as_ref().map(|(stamp, _)| stamp.info()).unwrap_or_default();
            let metadata = stamp.is_some().then_some(PdfMetadata { xmp: &xmp, info: &info });
            let (pdf, reports) = solidcraft_io::paper::paper_pdf_pages_with_metadata(
                &scenes,
                &options,
                lines,
                Some(PdfPictures { pages: &sources, dpi: &resolutions }),
                metadata,
            )
            .map_err(|e| bad(CMD, e.to_string()))?;
            let mut grid = GridReport::default();
            for report in reports {
                grid.widths_snapped += report.widths_snapped;
                grid.pieces_merged += report.pieces_merged;
            }
            (pdf, grid, None)
        }
        (_, None) => {
            let (svg, grid) = solidcraft_io::paper::paper_svg_on(prepared, paper, lines, &pictures[0], picture_dpi(&d, sheet))
                .map_err(|e| bad(CMD, e.to_string()))?;
            let svg = match &stamp {
                Some((stamp, _)) => stamp.into_svg(svg),
                None => svg,
            };
            (svg, grid, None)
        }
        (_, Some(options)) => {
            // Bounded only for the reply: a file may be as large as the sheet needs.
            let limit = if request.path.is_some() { usize::MAX } else { MAX_DRAWING_BYTES };
            let mut held = Held { bytes: Vec::new(), limit };
            let written =
                solidcraft_io::paper::paper_png_with(prepared, options, lines, &pictures[0], &mut held).map_err(|e| bad(CMD, e.to_string()))?;
            (held.bytes, written.grid, Some(written.pixels))
        }
    };
    drop(pictures);
    drop(scenes);
    let bytes = document.len();
    if request.path.is_none() && bytes_out.is_none() && bytes > MAX_DRAWING_BYTES {
        return Err(bad(CMD, format!("over {} MiB for the reply: give a path", MAX_DRAWING_BYTES >> 20)));
    }
    let (path, svg) = match (request.path, bytes_out) {
        (Some(path), _) => {
            // Checked again just before writing, as the view DXF does.
            solidcraft_io::vfs::check(&path).map_err(|e| EngineError::Other(e.to_string()))?;
            let file = Path::new(&path);
            let written = if request.new_file {
                solidcraft_io::safe_write::create_atomic(file, &document)
            } else {
                solidcraft_io::write_atomic(file, &document, false)
            };
            written.map_err(|e| EngineError::Other(e.to_string()))?;
            (Some(path), None)
        }
        (None, Some(out)) => {
            *out = document;
            (None, None)
        }
        (None, None) => (None, Some(String::from_utf8(document).map_err(|e| EngineError::Other(e.to_string()))?)),
    };
    let (svg, dxf) = if request.format == ExportFormat::Dxf { (None, svg) } else { (svg, None) };
    let pages = if request.format == ExportFormat::Pdf { sheets.iter().map(|id| ids::encode(*id)).collect() } else { Vec::new() };
    let mut reply = ExportResult {
        sheet: ids::encode(sheet),
        pages,
        format: request.format,
        bytes,
        path,
        svg,
        dxf,
        report: ExportReport { widths_snapped: grid.widths_snapped, pieces_merged: grid.pieces_merged, pixels, pictures_left_out, picture_omissions },
        views: Vec::new(),
        dimensions: Vec::new(),
        notes: Vec::new(),
        annotation_failures: Vec::new(),
        outside_sheet,
        balloons: Vec::new(),
        tables: Vec::new(),
        out_of_date: Vec::new(),
        sketches: Vec::new(),
        fills: Vec::new(),
        stamp: stamp.map(|(stamp, line)| super::export_stamp::report(&stamp, Some(line))),
        stamp_note,
        param_warnings: Vec::new(),
    };
    for built in drawn {
        reply.views.extend(built.views.into_iter().map(Into::into));
        reply.dimensions.extend(super::drawing_scene::dimension_results(built.dimensions));
        reply.notes.extend(super::drawing_scene::note_results(built.notes));
        reply.annotation_failures.extend(built.annotation_failures.into_iter().map(Into::into));
        reply.balloons.extend(super::drawing_scene::balloon_results(built.balloons));
        reply.tables.extend(super::drawing_scene::table_results(built.tables));
        reply.out_of_date.extend(built.out_of_date.iter().map(|(id, _)| ids::encode(*id)));
        reply.sketches.extend(built.sketches.into_iter().map(Into::into));
        reply.fills.extend(built.fills.into_iter().map(Into::into));
    }
    Ok(reply)
}

/// Stamp the sheets written: the stamp for the design as it is now, with the drawing and its
/// revision (the first sheet's), and its line drawn over each sheet with that sheet's revision.
/// The stamp and the first sheet's line; nothing is drawn unless every sheet's line could be set.
fn stamp_sheets(
    s: &Session,
    d: &Drawing,
    sheets: &[u64],
    drawn: &mut [SheetScene],
) -> std::result::Result<(solidcraft_io::export_stamp::ExportStamp, String), String> {
    let mut stamp = super::export_stamp::design_stamp(s)?;
    stamp.drawing = Some(d.name.clone()).filter(|name| !name.is_empty());
    stamp.revision = sheets.first().and_then(|sheet| super::export_stamp::sheet_revision(d, *sheet));
    let mut lines = Vec::with_capacity(sheets.len());
    for (&sheet, built) in sheets.iter().zip(drawn.iter()) {
        let line = stamp.line(super::export_stamp::sheet_revision(d, sheet).as_deref());
        // The line keeps clear of the tables as the sheet drew them, rows read and columns fitted.
        let tables: Vec<Aabb2> = built
            .objects
            .iter()
            .filter(|object| matches!(object.kind, ObjectKind::RevisionTable | ObjectKind::PartsList))
            .map(|object| object.bounds_mm)
            .collect();
        let (group, fonts) = super::export_stamp::sheet_line(d, sheet, &line, &tables)?;
        lines.push((line, group, fonts));
    }
    // A sheet drawn up to the paper scene's record limit has no room for the line: every sheet is
    // checked before any takes it, so a file is stamped on all its pages or on none.
    for (built, (_, group, fonts)) in drawn.iter().zip(&lines) {
        let held = built.scene.groups.iter().map(Group::records).fold(0usize, usize::saturating_add);
        let font_records = Scene::new(built.scene.size_mm, Vec::new()).font_records_beyond(&built.scene.fonts);
        let more = group.records().saturating_add(built.scene.font_records_beyond(fonts));
        if held.saturating_add(font_records).saturating_add(more) > MAX_RECORDS {
            return Err(format!(
                "its line of {more} records does not fit in the sheet beside what it already holds, within the {MAX_RECORDS} records a paper scene takes"
            ));
        }
    }
    let mut first = None;
    for (built, (line, group, fonts)) in drawn.iter_mut().zip(lines) {
        built.scene.groups.push(group);
        built.scene.add_fonts(fonts);
        first.get_or_insert(line);
    }
    Ok((stamp, first.unwrap_or_default()))
}

#[cfg(test)]
#[path = "drawing_export_tests.rs"]
mod tests;
