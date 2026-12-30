//! `engine.formats`: which files this build reads and writes, from the format registry
//! ([`solidcraft_io::formats`]), so it can be asked without a network (#36653).

use serde_json::Value;
use solidcraft_io::formats::{ExportScope, FORMATS, FormatSpec, Gap, IN_BROWSER, ImportTarget, OptionSpec, Role};

use super::CommandSpec;
use crate::schema::formats::{Becomes, FormatInfo, FormatRead, FormatWrite, FormatsParams, FormatsResult, PluginFormats, WriteOf};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<FormatsParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("engine.formats", "File Formats", crate::checked!("engine.formats", list)).any_part()
    .icon("list")
    .noundo()
    .doc_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<FormatsResult>)
    .params(
        "no parameters → {version, browser: whether this is the web app, formats: [{id, label, extensions, read: {command, becomes: [design | drawing | exact_bodies | board | mesh_bodies | point_cloud | sketch], the usual first, \
         options: the parameters of the command that it takes} or null, write: {command, format?, of: everything | bodies | design | view, options} or null, left_out?: what the web app doesn't do with it, \
         and why}], plugins: [{name, extensions}]: what the installed importer plugins open besides}: the model files this build reads and writes. Drawings, sketches, flat patterns, tables, \
         pictures and motion have export commands of their own (drawing.export, sketch.export_dxf, sheet.export_dxf, …). Read-only",
    )];

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let plugins = crate::plugin::open_filters(s).into_iter().map(|(name, extensions)| PluginFormats { name, extensions }).collect();
    let reply = FormatsResult {
        version: env!("CARGO_PKG_VERSION"),
        browser: IN_BROWSER,
        formats: FORMATS.iter().map(|format| info(format, IN_BROWSER)).collect(),
        plugins,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// What is read and written of `format`, on the desktop or in a browser.
#[must_use]
pub fn info(format: &'static FormatSpec, browser: bool) -> FormatInfo {
    let options = |options: &'static [OptionSpec]| options.iter().map(|option| option.param).collect();
    // A design and a drawing are saved with their history, which the registry lists no export for.
    let saved = (format.role == Role::Design).then_some(()).and(format.import.as_ref()).map(|import| FormatWrite {
        command: if import.target == ImportTarget::Drawing { "drawing.save_file" } else { "file.save_as" },
        format: None,
        of: WriteOf::Everything,
        options: Vec::new(),
    });
    // Written with its history, so it opens as the design it was.
    let reopened = || {
        format.export.as_ref().filter(|export| export.lossless).map(|_| FormatRead {
            command: "doc.open",
            becomes: vec![Becomes::Design],
            options: Vec::new(),
        })
    };
    let exported = || {
        format.written(browser).map(|export| FormatWrite {
            command: export.command,
            format: export.format,
            of: match export.scope {
                _ if export.lossless => WriteOf::Everything,
                ExportScope::Bodies => WriteOf::Bodies,
                ExportScope::Design => WriteOf::Design,
                ExportScope::View => WriteOf::View,
            },
            options: options(export.options),
        })
    };
    FormatInfo {
        id: format.id,
        label: format.label,
        extensions: format.extensions.to_vec(),
        read: format
            .read(browser)
            .map(|import| FormatRead {
                command: match import.target {
                    ImportTarget::Sketch if format.extensions.contains(&"svg") => "sketch.insert_svg",
                    ImportTarget::Sketch => "sketch.insert_dxf",
                    _ => "doc.open",
                },
                becomes: std::iter::once(&import.target).chain(import.also_as).copied().map(becomes).collect(),
                options: options(import.options),
            })
            .or_else(reopened),
        write: saved.or_else(exported),
        left_out: format.gap(browser).map(Gap::why),
    }
}

fn becomes(target: ImportTarget) -> Becomes {
    match target {
        ImportTarget::Design => Becomes::Design,
        ImportTarget::Drawing => Becomes::Drawing,
        ImportTarget::Brep => Becomes::ExactBodies,
        ImportTarget::Kicad => Becomes::Board,
        ImportTarget::Mesh => Becomes::MeshBodies,
        ImportTarget::PointCloud => Becomes::PointCloud,
        ImportTarget::Sketch => Becomes::Sketch,
    }
}
