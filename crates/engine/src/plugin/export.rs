//! Exporter plugins: an export slot (RFC 0015 §4) writes the open design as a file of an extension
//! it claims. The plugin reads the design through the read-only commands its manifest lists, on a
//! copy of the session that is thrown away, and returns the file's bytes; the app writes them to
//! the path the user chose, in one step, only when the whole export succeeds.
use super::import::{FormatSlot, checked_package, format_slots, slot_for};
use super::*;
use crate::schema::plugin::{ExportedFile, ImporterInfo};

/// Every installed, enabled export slot, sorted by id.
pub fn exporters(session: &Session) -> Vec<FormatSlot> {
    format_slots(session, EntryKind::Exporter)
}

/// The export slot `format` names (`plugin_id.entry`), or else the one that claims `path`'s
/// extension. Two plugins claiming one extension need `format`.
pub fn exporter_for(session: &Session, path: &str, format: Option<&str>) -> Result<Option<FormatSlot>> {
    slot_for(session, EntryKind::Exporter, path, format)
}

/// The export slots `plugin.list` and the Export menu describe.
pub fn describe(session: &Session) -> Vec<ImporterInfo> {
    exporters(session)
        .into_iter()
        .map(|e| ImporterInfo {
            id: e.id,
            name: e.name,
            label: e.label,
            extensions: e.extensions,
            input_schema: e.input_schema,
            output: Some(e.output),
        })
        .collect()
}

/// Explicitly audited design-only reads. A read effect alone does not promise file isolation:
/// drawing.inspect, for example, resolves installed fonts. New reads require review here.
fn design_only_read(command: &str) -> bool {
    matches!(
        command,
        "assembly.intended_contact.list"
            | "bend_note.list"
            | "body.print_faces"
            | "component.list"
            | "component.metadata"
            | "contact.list"
            | "document.inspect"
            | "document.list"
            | "drawing.list"
            | "explode.list"
            | "expr.evaluate"
            | "frame.end_plate.inspect"
            | "frame.joint_plate.check"
            | "inspect.classify_points"
            | "inspect.control_net_check"
            | "inspect.face_kernel_info"
            | "inspect.fastener_rationalize"
            | "inspect.hole_stacks"
            | "inspect.holes"
            | "inspect.machinability"
            | "inspect.measure"
            | "inspect.socket_reach"
            | "joint.list"
            | "model.control_net"
            | "model.edges"
            | "model.faces"
            | "model.mesh"
            | "model.select"
            | "model.threads"
            | "motion.list"
            | "named_selection.list"
            | "note.list"
            | "parameters.list"
            | "parts.hole_size"
            | "parts.seats"
            | "route.list"
            | "selection.get"
            | "sketch.chain"
            | "sketch.inspect"
            | "sketch.snap"
            | "sketch.solve"
            | "solid.loft.handles"
            | "surface.loft.handles"
            | "surface.midsurface_analyze"
            | "surface.tspline.net"
            | "timeline.inspect"
            | "weld.size_up_to"
            | "weld.status"
    )
}

/// The commands an exporter may read the design with: audited design-only reads. Checked
/// when its manifest is read, so a plugin that asks for more is refused before it is installed.
pub(super) fn refuse_unreadable(runtime: &RuntimeManifest) -> Result<()> {
    for command in &runtime.commands {
        // An unknown command is refused next, with the message every plugin gets.
        let Some(spec) = catalog_command(command) else { continue };
        let readable = spec.effect == Effect::Read && command_group(command).is_none() && design_only_read(command);
        if !readable {
            return Err(HostError::InvalidManifest {
                field: "runtime.commands".into(),
                reason: format!("an exporter reads the design: `{command}` changes it or reaches past it"),
            }
            .into());
        }
    }
    Ok(())
}

/// Write the open design to `path` with `exporter`. Nothing is written unless the whole export
/// succeeds, and then in one step: an export that fails, traps or runs out of fuel leaves the file
/// that was there (or no file) as it was. The design is never changed.
pub fn export_file(session: &mut Session, exporter: &FormatSlot, path: &str, options: &Value, overwrite: bool) -> Result<ExportedFile> {
    let file = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.into());
    let requested_limits = super::messages::format_limits(session, &exporter.folder);
    convert(session, exporter, path, options, overwrite).map_err(super::messages::named_with_limits(
        &exporter.name,
        Some(&file),
        true,
        requested_limits,
    ))
}

fn convert(session: &mut Session, exporter: &FormatSlot, path: &str, options: &Value, overwrite: bool) -> Result<ExportedFile> {
    if !options.is_object() {
        return Err(HostError::InvalidInput { field: "options".into(), reason: "the exporter's options are an object".into() }.into());
    }
    let file = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if file.is_empty() || file.starts_with('.') {
        return Err(HostError::InvalidInput { field: "path".into(), reason: "choose a named, visible file".into() }.into());
    }
    // The caller's file scope decides where the file may go; the plugin itself reaches no file.
    solidcraft_io::vfs::check(path).map_err(|e| HostError::PermissionDenied { permission: e.to_string() })?;
    let package = checked_package(session, exporter)?;
    let runtime = package.manifest.runtime.as_ref().ok_or_else(|| error("no executable runtime"))?;
    let declared = runtime.entries.iter().find(|entry| entry.name == exporter.entry).ok_or_else(|| error("unknown entry"))?;
    let prepared = if declared.dialog_hook {
        let protected = options.as_object().map(|v| v.keys().cloned().collect()).unwrap_or_default();
        let update = update_dialog(session, &package, &exporter.entry, options, &protected, true)?;
        if let Some(warning) = update.warning {
            session.echo(warning);
        }
        craft_plugin::prepare_input(&declared.input_schema, &update.values)?
    } else {
        craft_plugin::prepare_input(&declared.input_schema, options)?
    };
    let options = &prepared;
    let mut warnings = Vec::new();
    if exporter.needs_plugin_data {
        warnings.push(format!("{} asks for this design's plugin data, which exports don't pass yet; it exported without it", package.manifest.name));
    }
    #[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let host = SolidCraftHost {
            session: session.scratch(),
            input_folders: Vec::new(),
            transaction: None,
            sketch_exits: Vec::new(),
            view: None,
            groups: BTreeSet::new(),
            file_folders: Vec::new(),
            file_read_folders: Vec::new(),
            evaluation: None,
            forms: Vec::new(),
            form_source: None,
            messages: Vec::new(),
            usage: None,
            user_data: None,
        };
        // The guest's stack is on this thread's: run it on a thread with room for the stack the
        // exporter asks for and the host's own calls, as an import does.
        let stack = runtime.limits.stack_kib.map_or(512 * 1024, |kib| kib as usize * 1024).saturating_add(8 << 20);
        let progress = solidcraft_doc::progress::current();
        let result = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("plugin-export".into())
                .stack_size(stack)
                .spawn_scoped(scope, || {
                    // No command an exporter runs reaches a file, not even a font or a linked design.
                    let export = || {
                        solidcraft_io::vfs::scoped(Some(Default::default()), || {
                            let (host, exported) =
                                craft_plugin_wasm::run_export(host, &package.manifest, &package.component, &exporter.entry, options);
                            exported.map_err(|error| super::messages::with_log(error, host.messages))
                        })
                    };
                    match progress {
                        Some(progress) => solidcraft_doc::progress::watch(progress, export),
                        None => export(),
                    }
                })
                .map_err(|e| HostError::Trap { reason: format!("could not start the export: {e}") })?
                .join()
                .map_err(|_| HostError::Trap { reason: "the export stopped unexpectedly".into() })?
        });
        let bytes = result?;
        if solidcraft_doc::progress::cancelled() {
            return Err(HostError::Cancelled.into());
        }
        let files = if exporter.output == ExportOutput::Files {
            write_archive(path, &bytes, overwrite)?
        } else {
            solidcraft_io::write_atomic(Path::new(path), &bytes, false).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
            vec![path.to_string()]
        };
        Ok(ExportedFile {
            files,
            path: path.into(),
            bytes: bytes.len(),
            format: exporter.id.clone(),
            plugin: package.manifest.name.clone(),
            warnings,
            modelled_threads: None,
            param_warnings: Vec::new(),
        })
    }
    #[cfg(not(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64"))))]
    {
        let _ = (runtime, warnings, file, options, overwrite);
        Err(error("exporting with a plugin needs the desktop app"))
    }
}

/// Validate all entries before touching either destination, including a target kept as a zip.
#[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
fn write_archive(path: &str, bytes: &[u8], overwrite: bool) -> Result<Vec<String>> {
    use solidcraft_io::safe_zip::{self, Error};
    const MAX_BYTES: u64 = craft_plugin::MAX_EXPORT_FILE_BYTES as u64;
    const LIMITS: safe_zip::Limits = safe_zip::Limits { max_entries: 10_000, max_entry_bytes: MAX_BYTES, max_total_bytes: MAX_BYTES };
    let files = safe_zip::read(bytes, LIMITS).map_err(|error| match error {
        Error::TooManyEntries(_) | Error::EntryTooLarge { .. } | Error::TooLarge { .. } => HostError::LimitExceeded { limit: error.to_string() },
        _ => HostError::InvalidInput { field: "output".into(), reason: error.to_string() },
    })?;
    let path = Path::new(path);
    // A folder that already exists is a folder, whatever its name ends with.
    let folder = std::fs::metadata(path).is_ok_and(|m| m.is_dir());
    if !folder && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        solidcraft_io::write_atomic(path, bytes, false).map_err(|e| EngineError::Other(e.to_string()))?;
        Ok(vec![path.to_string_lossy().into_owned()])
    } else {
        solidcraft_io::safe_write::write_files_atomic(path, &files, overwrite).map_err(|e| EngineError::Other(e.to_string()))?;
        Ok(files.iter().map(|f| path.join(&f.path).to_string_lossy().into_owned()).collect())
    }
}
