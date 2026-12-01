//! Slice for Laser / CNC: a solid body cut into flat parts to cut from sheet wood or acrylic and
//! build the model back up (stacked layers, slices on a rod, on a base or back plate, or a waffle
//! grid), the parts finished for a laser or a CNC router and packed onto sheets, and the sheets
//! written as DXF and SVG (cuts red, engraving blue).
//!
//! An analysis and an export: neither command changes the design. The parts follow the body: run
//! again after a change and they are cut from the changed body. The geometry is solidcore's
//! (`solidcore_ops::fab` through `solidcraft_kernel::fab`); this file reads the parameters,
//! names the body, words the warnings and writes the files.

use serde_json::{Map, Value, json};
use solidcraft_kernel::fab::{self as kfab, FabResult, FabSettings, FlatError, Machine, SheetSettings, Warning};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::fab::{
    FabAxis, FabDoesNotFit, FabExportParams, FabExportResult, FabFile, FabFormat, FabLoose, FabMachine, FabPartInfo, FabSettingsParams, FabSheetInfo,
    FabSliceParams, FabSliceResult, FabStyle, FabWarning, read,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const SLICE_CONTRACT: TypedContract<FabSliceParams> = TypedContract::new();
const EXPORT_CONTRACT: TypedContract<FabExportParams> = TypedContract::new();

/// The keys every slicing reads, for the params text.
macro_rules! settings_doc {
    () => {
        "body? (name, a solid or mesh body; default the only body); style?: stacked|rod|base|back|waffle (default stacked); \
    axis?: X|Y|Z (stacked: the stacking direction, default Z; rod: the rod's direction, default X; base and back: X or Y, default X; waffle: ignored); \
    thickness? (sheet, mm, default 3); spacing? (centre to centre, 0 automatic); count? (upright or rod slices, overrides spacing); \
    play? (total play between a slot and the sheet in it, and in holes, default 0.2); rod_diameter? (default 8); dowels? (stacked, default 2, 0 none); dowel_diameter? (default 6); \
    wall? (material round holes, spacer ring width, default 4); plate_margin? (base/back, default 10); guide_outline? (stacked: engrave where the next layer goes, default true); \
    machine?: laser|cnc (default laser); kerf? (laser, default 0.15); tool_diameter? (cnc bit, default 3.175); \
    mesh_gap? (mesh bodies: open gaps up to this many mm are closed with straight lines, wider ones refuse; 0 never; default automatic, 5 % of the mesh's largest side and at least 1); \
    loose?: keep|drop_below|drop_all (pieces of a slice besides its largest that no slot or plate holds: keep them as parts, drop those under loose_area, or drop them all; default keep); \
    loose_area? (mm², needed with loose drop_below); \
    sheet_width?, sheet_height? (default 600 x 400); gap? (between the machine's paths, default 3); margin? (from the sheet edge to the machine's path, default 5); labels? (engrave part names, default true); label_height? (default 5)"
    };
}

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("fab.slice", "Slice for Laser / CNC", crate::checked!("fab.slice", slice))
        .at("INSERT", "FILES")
        .icon("fab_slice")
        .noundo()
        .contract(&SLICE_CONTRACT)
        .output(output_schema_for::<FabSliceResult>)
        .params(concat!(
            "the settings below; sheets? (also pack the parts onto sheets, default true); geometry? (each part's rings and 3D places, each sheet's lines, for a preview) \
             → parts (name, kind slice|plate|spacer, copies, area, size), warnings ({code, message, ...}), sheets (parts on each) or sheets_error. \
             Changes nothing: the parts follow the body each time it runs. Settings: ",
            settings_doc!()
        )),
    CommandSpec::new("fab.export_sheets", "Export Sheets for Laser / CNC", crate::checked!("fab.export_sheets", export_sheets))
        .icon("fab_slice")
        .noundo()
        .contract(&EXPORT_CONTRACT)
        .output(output_schema_for::<FabExportResult>)
        .params(concat!(
            "the settings: ",
            settings_doc!(),
            "; path? (without extension: writes <path>-sheet1.dxf, <path>-sheet1.svg, ... and removes that path's \
             older sheet files numbered past the last sheet; without it the texts are returned); \
             formats?: [dxf, svg] (default both) → files [{sheet, format, path|text}], removed (how many older sheet files went); the files hold only cut and engrave paths, no sheet outline: DXF layers CUT (red) and ENGRAVE (blue); SVG cuts stroked red, engraving blue",
        )),
];

fn axis(a: FabAxis) -> kfab::Axis {
    match a {
        FabAxis::X => kfab::Axis::X,
        FabAxis::Y => kfab::Axis::Y,
        FabAxis::Z => kfab::Axis::Z,
    }
}

/// The slicing and sheet settings, the recipe's defaults ([`kfab::DEFAULT_SETTINGS`],
/// [`kfab::DEFAULT_SHEETS`]) filled in; the ranges are the kernel's to check.
pub(crate) fn settings(p: &FabSettingsParams) -> (FabSettings, SheetSettings) {
    let d = kfab::DEFAULT_SETTINGS;
    let style = p.style.unwrap_or_default();
    let default_axis = match style {
        FabStyle::Stacked => kfab::Axis::Z,
        _ => kfab::Axis::X,
    };
    let fs = FabSettings {
        style: match style {
            FabStyle::Stacked => kfab::Style::Stacked,
            FabStyle::Rod => kfab::Style::Rod,
            FabStyle::Base => kfab::Style::Base,
            FabStyle::Back => kfab::Style::Back,
            FabStyle::Waffle => kfab::Style::Waffle,
        },
        axis: p.axis.map_or(default_axis, axis),
        thickness: p.thickness.unwrap_or(d.thickness),
        spacing: p.spacing.unwrap_or(d.spacing),
        count: p.count.unwrap_or(d.count),
        play: p.play.unwrap_or(d.play),
        rod_diameter: p.rod_diameter.unwrap_or(d.rod_diameter),
        dowels: p.dowels.unwrap_or(d.dowels),
        dowel_diameter: p.dowel_diameter.unwrap_or(d.dowel_diameter),
        wall: p.wall.unwrap_or(d.wall),
        plate_margin: p.plate_margin.unwrap_or(d.plate_margin),
        guide_outline: p.guide_outline.unwrap_or(d.guide_outline),
        mesh_gap: p.mesh_gap.or(d.mesh_gap),
        loose: match p.loose.unwrap_or_default() {
            FabLoose::Keep => kfab::Loose::Keep,
            // a missing area is refused before the slicing ([`run_slice`]); NaN never passes the kernel's check
            FabLoose::DropBelow => kfab::Loose::DropBelow { area: p.loose_area.unwrap_or(f64::NAN) },
            FabLoose::DropAll => kfab::Loose::DropAll,
        },
        ..d
    };
    let sd = kfab::DEFAULT_SHEETS;
    let machine = match p.machine.unwrap_or_default() {
        FabMachine::Laser => Machine::Laser { kerf: p.kerf.unwrap_or(kfab::DEFAULT_KERF) },
        FabMachine::Cnc => Machine::Router { tool_diameter: p.tool_diameter.unwrap_or(kfab::DEFAULT_TOOL_DIAMETER) },
    };
    let ss = SheetSettings {
        width: p.sheet_width.unwrap_or(sd.width),
        height: p.sheet_height.unwrap_or(sd.height),
        gap: p.gap.unwrap_or(sd.gap),
        margin: p.margin.unwrap_or(sd.margin),
        machine,
        labels: p.labels.unwrap_or(sd.labels),
        label_height: p.label_height.unwrap_or(sd.label_height),
    };
    (fs, ss)
}

/// The kernel's failure (not a refusal) as the command's error: internal for a panic it caught.
fn kernel(cmd: &str, e: solidcraft_kernel::KernelError) -> EngineError {
    match EngineError::from(e) {
        EngineError::Other(m) => EngineError::Other(format!("{cmd}: {m}")),
        other => other,
    }
}

/// The parameter a kernel setting's name stands for.
fn param_name(setting: &str) -> &str {
    match setting {
        "width" => "sheet_width",
        "height" => "sheet_height",
        "loose" => "loose_area",
        other => other,
    }
}

/// The name of the part at `index` of a slicing's parts (`part 1`, ... without the slicing).
fn part_name(res: Option<&FabResult>, index: usize) -> String {
    res.and_then(|r| r.parts.get(index)).map_or_else(|| format!("part {}", index + 1), |p| p.name.clone())
}

/// A packing's refusal for a part too big for the sheet, as data for the reply.
fn does_not_fit(e: &FlatError, res: &FabResult, ss: &SheetSettings) -> Option<FabDoesNotFit> {
    let FlatError::DoesNotFit { part, width, height } = *e else {
        return None;
    };
    Some(FabDoesNotFit {
        part: part_name(Some(res), part),
        width_mm: width,
        height_mm: height,
        sheet_width_mm: ss.width,
        sheet_height_mm: ss.height,
        margin_mm: ss.margin,
        tool_diameter_mm: bit(ss),
    })
}

/// A router's bit diameter: its path runs half of it outside the part, so a part keeps the
/// margin plus that half from the sheet's edge. None for a laser, whose path is the part's outline.
fn bit(ss: &SheetSettings) -> Option<f64> {
    match ss.machine {
        Machine::Router { tool_diameter } => Some(tool_diameter),
        Machine::Laser { .. } => None,
    }
}

/// A slicing's refusal as the command's error, in the parameters' words.
fn refusal(cmd: &str, e: &FlatError, res: Option<&FabResult>, ss: &SheetSettings) -> EngineError {
    match e {
        FlatError::Setting { name, limit } => bad(cmd, format!("`{}` is out of range: it must be {limit}", param_name(name))),
        FlatError::Nothing => bad(cmd, "nothing to cut: the slices miss the body"),
        FlatError::TooBig(what) => bad(cmd, format!("too much to cut: {what}")),
        FlatError::DoesNotFit { part, width, height } => {
            let name = part_name(res, *part);
            let edge = match bit(ss) {
                Some(d) => format!("a {} mm margin plus half the {d} mm bit at each edge", ss.margin),
                None => format!("a {} mm margin", ss.margin),
            };
            bad(
                cmd,
                format!(
                    "{name} ({width:.1} x {height:.1} mm) does not fit on a {} x {} mm sheet with {edge}: use a bigger sheet",
                    ss.width, ss.height
                ),
            )
        }
        // the kernel's words name the plane, the gap and `mesh_gap`, the setting that closes it
        FlatError::MeshOpen { .. } => bad(cmd, e.to_string()),
        FlatError::Kernel(_) | FlatError::Section { .. } | FlatError::OpenSection { .. } => {
            EngineError::Other(format!("{cmd}: slicing the body failed: {e}"))
        }
    }
}

fn axis_name(a: kfab::Axis) -> &'static str {
    match a {
        kfab::Axis::X => "X",
        kfab::Axis::Y => "Y",
        kfab::Axis::Z => "Z",
    }
}

/// A warning with its code, its English words and its details.
fn warning(w: &Warning) -> FabWarning {
    let mut d = Map::new();
    let (code, message) = match w {
        Warning::NoMaterial { axis, at } => {
            d.insert("axis".into(), json!(axis_name(*axis)));
            d.insert("at".into(), json!(at));
            ("no_material", format!("No material at {} = {at:.1} mm: that slice is left out", axis_name(*axis)))
        }
        Warning::FallsApart { part, pieces } => {
            d.insert("part".into(), json!(part));
            d.insert("pieces".into(), json!(pieces));
            ("falls_apart", format!("{part} falls apart into {pieces} pieces"))
        }
        Warning::LoosePiecesDropped { part, pieces, area } => {
            d.insert("part".into(), json!(part));
            d.insert("pieces".into(), json!(pieces));
            d.insert("area".into(), json!(area));
            let what = if *pieces == 1 { "1 loose piece".to_string() } else { format!("{pieces} loose pieces") };
            let were = if *pieces == 1 { "was" } else { "were" };
            ("loose_dropped", format!("{part}: {what} ({area:.0} mm²) {were} left out"))
        }
        Warning::DowelsShort { placed, wanted } => {
            d.insert("placed".into(), json!(placed));
            d.insert("wanted".into(), json!(wanted));
            ("dowels_short", format!("Room for {placed} of {wanted} dowel holes in every layer"))
        }
        Warning::RodHub { part } => {
            d.insert("part".into(), json!(part));
            ("rod_hub", format!("{part}: the rod misses it, so it gets a hub around the rod"))
        }
        Warning::GapsNotWhole { thickness } => {
            d.insert("thickness".into(), json!(thickness));
            (
                "gaps_not_whole",
                format!(
                    "The gaps between slices are not a whole number of sheets: use a spacing that is a multiple of {thickness} mm for exact spacers"
                ),
            )
        }
        Warning::NeverCross => ("never_cross", "The two sets of slices never cross: nothing holds them together".to_string()),
        Warning::NotCovered { axis, layers, covered, length } => {
            d.insert("axis".into(), json!(axis_name(*axis)));
            d.insert("layers".into(), json!(layers));
            d.insert("covered".into(), json!(covered));
            d.insert("length".into(), json!(length));
            d.insert("uncovered".into(), json!(length - covered));
            (
                "not_covered",
                format!(
                    "{layers} layers cover {covered:.1} of the body's {length:.1} mm along {}: {:.1} mm is left out, half at each end",
                    axis_name(*axis),
                    length - covered
                ),
            )
        }
        Warning::MeshRepaired { duplicates, degenerate, non_manifold_edges, open_edges } => {
            d.insert("duplicates".into(), json!(duplicates));
            d.insert("degenerate".into(), json!(degenerate));
            d.insert("non_manifold_edges".into(), json!(non_manifold_edges));
            d.insert("open_edges".into(), json!(open_edges));
            ("mesh_repaired", format!("The mesh has defects; slicing worked around them: {}", mesh_defects(w)))
        }
        Warning::GapsClosed { axis, at, gaps, widest } => {
            d.insert("axis".into(), json!(axis_name(*axis)));
            d.insert("at".into(), json!(at));
            d.insert("gaps".into(), json!(gaps));
            d.insert("widest".into(), json!(widest));
            let closed = if *gaps == 1 {
                format!("closed 1 gap ({widest:.2} mm) with a straight line")
            } else {
                format!("closed {gaps} gaps (widest {widest:.2} mm) with straight lines")
            };
            ("gaps_closed", format!("Slice at {} = {at:.1} mm: the mesh is open there; {closed}", axis_name(*axis)))
        }
    };
    FabWarning { code: code.into(), message, details: d }
}

/// A [`Warning::MeshRepaired`]'s counts in words, the clauses for counts of 0 left out.
fn mesh_defects(w: &Warning) -> String {
    let Warning::MeshRepaired { duplicates, degenerate, non_manifold_edges, open_edges } = w else {
        return String::new();
    };
    [
        (*duplicates, "duplicate triangles ignored"),
        (*degenerate, "degenerate triangles ignored"),
        (*non_manifold_edges, "edges shared by more than two triangles"),
        (*open_edges, "open edges"),
    ]
    .iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, what)| format!("{n} {what}"))
    .collect::<Vec<_>>()
    .join(", ")
}

fn kind_name(k: kfab::PartKind) -> &'static str {
    match k {
        kfab::PartKind::Slice => "slice",
        kfab::PartKind::Plate => "plate",
        kfab::PartKind::Spacer => "spacer",
    }
}

fn frame_json(f: &kfab::Frame) -> Value {
    json!({"origin": f.origin, "u": f.u, "v": f.v, "n": f.n})
}

/// The body to slice: the one named, else the design's only body (a solid or a mesh body).
fn body_of(s: &Session, p: &FabSettingsParams, cmd: &str) -> Result<(String, solidcraft_kernel::Body)> {
    let world = s.world_state()?;
    let body = match p.body.as_deref().filter(|b| !b.trim().is_empty()) {
        Some(name) => world.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?,
        None => match world.bodies.as_slice() {
            [b] => b,
            [] => return Err(bad(cmd, "the design has no body to slice")),
            _ => return Err(bad(cmd, "the design has several bodies: give `body`")),
        },
    };
    Ok((body.name.clone(), body.body.clone()))
}

/// The body cut into parts.
fn run_slice(s: &Session, p: &FabSettingsParams, cmd: &str) -> Result<(String, FabResult, SheetSettings)> {
    let (name, body) = body_of(s, p, cmd)?;
    if p.loose == Some(FabLoose::DropBelow) && p.loose_area.is_none() {
        return Err(bad(cmd, "`loose` drop_below needs `loose_area`, the area (mm²) under which a loose piece is left out"));
    }
    let (fs, ss) = settings(p);
    let res = kfab::slice_body(&body, &fs).map_err(|e| kernel(cmd, e))?.map_err(|e| refusal(cmd, &e, None, &ss))?;
    Ok((name, res, ss))
}

fn slice(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "fab.slice";
    let args: FabSliceParams = read(cmd, p)?;
    let (name, res, ss) = run_slice(s, &args.settings, cmd)?;
    let geometry = args.geometry.unwrap_or(false);
    let parts = res
        .parts
        .iter()
        .map(|part| {
            let [width_mm, height_mm] = kfab::part_size(&part.shape).map_err(|e| kernel(cmd, e))?.unwrap_or([0.0; 2]);
            Ok(FabPartInfo {
                name: part.name.clone(),
                kind: kind_name(part.kind).into(),
                copies: part.copies,
                area_mm2: kfab::part_area(&part.shape).map_err(|e| kernel(cmd, e))?,
                width_mm,
                height_mm,
                rings: geometry.then(|| part.shape.rings().cloned().collect()),
                places: geometry
                    .then(|| if part.places.is_empty() { vec![frame_json(&part.frame)] } else { part.places.iter().map(frame_json).collect() }),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let (sheets, sheets_error, does_not_fit) = if args.sheets.unwrap_or(true) {
        match kfab::layout_sheets(&res, &ss).map_err(|e| kernel(cmd, e))? {
            Ok(sheets) => (
                sheets
                    .iter()
                    .map(|sh| FabSheetInfo {
                        parts: sh.parts.clone(),
                        cuts: sh.cuts.len(),
                        engraved: sh.engrave.len(),
                        cut_rings: geometry.then(|| sh.cuts.clone()),
                        engrave_lines: geometry.then(|| sh.engrave.clone()),
                    })
                    .collect(),
                None,
                None,
            ),
            Err(e @ (FlatError::DoesNotFit { .. } | FlatError::TooBig(_))) => {
                (Vec::new(), Some(refusal(cmd, &e, Some(&res), &ss).to_string()), does_not_fit(&e, &res, &ss))
            }
            Err(e) => return Err(refusal(cmd, &e, Some(&res), &ss)),
        }
    } else {
        (Vec::new(), None, None)
    };
    let reply = FabSliceResult {
        body: name,
        style: args.settings.style.unwrap_or_default(),
        thickness: res.thickness,
        count: res.count(),
        parts,
        warnings: res.warnings.iter().map(warning).collect(),
        sheet_size: [ss.width, ss.height],
        sheets,
        sheets_error,
        does_not_fit,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn export_sheets(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "fab.export_sheets";
    let args: FabExportParams = read(cmd, p)?;
    let formats = args.formats.clone().unwrap_or_else(|| vec![FabFormat::Dxf, FabFormat::Svg]);
    if formats.is_empty() {
        return Err(bad(cmd, "`formats` must name dxf and/or svg"));
    }
    let path = args.path.as_deref().map(str::trim).filter(|x| !x.is_empty()).map(str::to_string);
    let (name, res, ss) = run_slice(s, &args.settings, cmd)?;
    let sheets = kfab::layout_sheets(&res, &ss).map_err(|e| kernel(cmd, e))?.map_err(|e| refusal(cmd, &e, Some(&res), &ss))?;
    // every file is made before the first is written
    let mut made = Vec::new();
    for (i, sh) in sheets.iter().enumerate() {
        let drawing =
            solidcraft_io::fab_out::SheetDrawing { width: ss.width, height: ss.height, cuts: &sh.cuts, engrave: &sh.engrave, parts: &sh.parts };
        for f in &formats {
            let text = match f {
                FabFormat::Dxf => solidcraft_io::fab_out::sheet_dxf(&drawing),
                FabFormat::Svg => solidcraft_io::fab_out::sheet_svg(&drawing),
            }
            .map_err(|e| EngineError::Other(format!("{cmd}: {e}")))?;
            made.push((i + 1, *f, text));
        }
    }
    let mut files = Vec::new();
    for (sheet, format, text) in made {
        let ext = extension(format);
        match &path {
            Some(stem) => {
                let file = format!("{stem}-sheet{sheet}.{ext}");
                solidcraft_io::vfs::check(&file).map_err(|e| EngineError::Other(format!("{file}: {e}")))?;
                solidcraft_io::write_atomic(std::path::Path::new(&file), text.as_bytes(), false)
                    .map_err(|e| EngineError::Other(format!("{file}: {e}")))?;
                files.push(FabFile { sheet, format, path: Some(file), text: None });
            }
            None => files.push(FabFile { sheet, format, path: None, text: Some(text) }),
        }
    }
    let removed = match &path {
        Some(stem) => remove_older_sheets(stem, &formats, sheets.len()).map_err(|e| EngineError::Other(format!("{cmd}: {e}")))?,
        None => 0,
    };
    let reply = FabExportResult {
        body: name,
        count: res.count(),
        sheets: sheets.len(),
        files,
        removed,
        warnings: res.warnings.iter().map(warning).collect(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// A sheet file's extension.
fn extension(format: FabFormat) -> &'static str {
    match format {
        FabFormat::Dxf => "dxf",
        FabFormat::Svg => "svg",
    }
}

/// Removes `<stem>-sheet{n}.<ext>` of each format for n past `last`, up to the first number with
/// no file: only names this command's own scheme makes, so an earlier, longer export to the same
/// path leaves no sheet behind. Returns how many it removed.
fn remove_older_sheets(stem: &str, formats: &[FabFormat], last: usize) -> std::io::Result<usize> {
    let mut removed = 0;
    for &f in formats {
        let ext = extension(f);
        for n in last + 1.. {
            match std::fs::remove_file(format!("{stem}-sheet{n}.{ext}")) {
                Ok(()) => removed += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => return Err(e),
            }
        }
    }
    Ok(removed)
}

#[cfg(test)]
#[path = "fab_tests.rs"]
mod tests;
