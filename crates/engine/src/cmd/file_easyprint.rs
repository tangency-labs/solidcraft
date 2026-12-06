//! `file.open_in_easyprint`: export the bodies and hand the file to the host to upload to
//! EasyPrint (Printables' slicer in the browser). The model leaves the machine, so the command
//! refuses unless the caller says the user agreed (`consent`). The host does the HTTP and opens the
//! answer; see [`crate::easyprint`].

use serde_json::{Value, json};
use solidcraft_io::Format;

use crate::easyprint::{self, MAX_BYTES};
use crate::params::{bad, bool_, str_, string_list};
use crate::{Result, Session};

/// The bodies to send as the bytes of a mesh file.
pub(super) struct Exported {
    pub bytes: Vec<u8>,
    /// `stl` or `3mf`.
    pub ext: &'static str,
    /// A 3MF was asked for and couldn't be written, so this is an STL.
    pub fell_back: bool,
    /// The bodies that went in: the ones named, else the selected ones (read by `file.send`, which
    /// the browser build doesn't have).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub bodies: Vec<String>,
    /// The bodies laid on their print face, and the ones that couldn't be.
    pub laid: super::print_face::Laid,
}

/// Export the bodies (the selected ones when none are named), each laid on its print face (a STEP
/// file too: the bodies are turned before they are written). A 3MF that can't be written is
/// written as an STL, and `fell_back` says so.
pub(super) fn export_bodies(s: &Session, cmd: &str, named: &[String], format: Format, ix: super::IntentOpt) -> Result<Exported> {
    let mut bodies = named.to_vec();
    if bodies.is_empty() {
        bodies = s.selected_items()?.into_iter().filter_map(|x| if let crate::Sel::Body { name } = x { Some(name) } else { None }).collect();
    }
    if bodies.is_empty() {
        return Err(bad(cmd, "select the bodies to send, or give `bodies`"));
    }
    let world = s.world_state()?;
    let mut doc = s.doc.painted(&world);
    // The bodies asked for; `listed` also holds what the intent added to the copy.
    let mut listed = bodies.clone();
    let note = crate::cmd::intent::for_export(s, cmd, ix.on, ix.anyway, &world, &mut doc, format, &mut listed)?;
    let mut laid = super::print_face::lay_on_print_faces_with(s, &mut doc, &listed, &[], &note.hosts);
    laid.warnings.extend(note.warnings);
    // What meshing the bodies reported goes with the print-face warnings.
    let write = |format| {
        solidcraft_io::export_with_parts_noted(&doc, &listed, &[], format, &s.doc.name, &s.doc.metadata, solidcraft_io::MeshQuality::Standard, None)
    };
    let mut fell_back = false;
    let ((bytes, notes), ext) = match (format, write(format)) {
        (_, Ok(b)) => (b, extension(format)),
        (Format::ThreeMf, Err(_)) => {
            fell_back = true;
            (write(Format::StlBinary)?, "stl")
        }
        (_, Err(e)) => return Err(e.into()),
    };
    laid.warnings.extend(notes);
    Ok(Exported { bytes, ext, fell_back, bodies, laid })
}

/// The file extension a sent file gets.
fn extension(format: Format) -> &'static str {
    match format {
        Format::StlBinary | Format::StlAscii => "stl",
        Format::Step => "step",
        _ => "3mf",
    }
}

pub(super) fn open_in_easyprint(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.open_in_easyprint";
    let format = match str_(p, "format").map(str::to_ascii_lowercase).as_deref() {
        None | Some("3mf") => Format::ThreeMf,
        Some("stl") => Format::StlBinary,
        Some(other) => return Err(bad(cmd, format!("unknown mesh format `{other}` (3mf, stl)"))),
    };
    let upload = s.easyprint_upload.clone().ok_or_else(|| bad(cmd, "not supported yet: this app has no way to reach EasyPrint"))?;
    if !bool_(p, "consent").unwrap_or(false) {
        return Err(bad(cmd, "this uploads the model to Printables' servers: ask the user, then pass `consent: true`"));
    }
    let Exported { bytes, ext, fell_back, laid, .. } = export_bodies(s, cmd, &string_list(cmd, p, "bodies")?, format, super::IntentOpt::default())?;
    if bytes.len() > MAX_BYTES {
        let mb = bytes.len().div_ceil(1_000_000);
        return Err(bad(cmd, format!("the model is {mb} MB and EasyPrint takes {} MB at most: send fewer bodies", MAX_BYTES / 1_000_000)));
    }
    let name = easyprint::file_name(&s.doc.name, ext);
    let size = bytes.len();
    upload(&name, bytes).map_err(|e| bad(cmd, e))?;
    let mut out = json!({"file_name": name, "bytes": size, "format": ext, "stl_fallback": fell_back, "uploading": true});
    laid.report(&mut out);
    Ok(out)
}
