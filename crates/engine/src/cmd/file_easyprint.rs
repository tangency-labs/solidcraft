//! `file.open_in_easyprint`: export the bodies and hand the file to the host to upload to
//! EasyPrint (Printables' slicer in the browser). The model leaves the machine, so the command
//! refuses unless the caller says the user agreed (`consent`). The host does the HTTP and opens the
//! answer; see [`crate::easyprint`].

use serde_json::{Value, json};
use solidcraft_io::Format;

use super::print_face::ForPrint;
use crate::easyprint::{self, MAX_BYTES};
use crate::params::{bad, bool_, str_};
use crate::{Result, Session};

/// The bodies to send as the bytes of a mesh file.
pub(super) struct Exported {
    pub bytes: Vec<u8>,
    /// `stl`, `3mf`, `step` or `sc` (a design copy).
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
/// file too: the bodies are turned before they are written, those of one placed component
/// together, as in a 3MF). A 3MF that can't be written is
/// written as an STL, and `fell_back` says so.
pub(super) fn export_bodies(s: &Session, cmd: &str, named: &[String], format: Format) -> Result<Exported> {
    export_bodies_as(s, cmd, named, format, false)
}

/// [`export_bodies`], with `separate` writing each body of a 3MF as an object of its own, laid on
/// its own print face, so the slicer can arrange the bodies of one component apart (#35939).
pub(super) fn export_bodies_as(s: &Session, cmd: &str, named: &[String], format: Format, separate: bool) -> Result<Exported> {
    export_bodies_into(s, cmd, named, format, separate, None)
}

/// [`export_bodies_as`], a 3MF written into the slicer project `project` when one is given (#34951).
///
/// A slicer puts the objects of its own project where the file has them, and arranges only what
/// another program wrote. So the objects are laid out beside each other here: each body is laid on
/// its print face with its centre over the origin, and two of them would lie in one place. An STL
/// holds no print settings, so a 3MF that can't be written is an error then, not an STL.
pub(super) fn export_bodies_into(
    s: &Session,
    cmd: &str,
    named: &[String],
    format: Format,
    separate: bool,
    project: Option<&solidcraft_io::SlicerProject>,
) -> Result<Exported> {
    let mut bodies = named.to_vec();
    if bodies.is_empty() {
        bodies = s.selected_items()?.into_iter().filter_map(|x| if let crate::Sel::Body { name } = x { Some(name) } else { None }).collect();
    }
    if bodies.is_empty() {
        return Err(bad(cmd, "select the bodies to send, or give `bodies`"));
    }
    // A slicer drops every 3MF object onto the bed on its own, so the bodies sent together from one
    // placed component are one object: they stay where they are to each other (#27495). It is one
    // mesh with each body a shell of its own, not an object with components, which SuperSlicer
    // splits into its parts and drops onto the bed one by one (#28199).
    // A STEP has no such objects, but the component's bodies are laid together there too.
    let together = !separate && (format.takes("objects") || format == Format::STEP);
    let parts = if together { sent_component_parts(s, &bodies) } else { Vec::new() };
    let mut doc = s.doc.painted(&*s.world_state()?);
    let how = ForPrint { side_by_side: project.is_some(), ..ForPrint::SLICER };
    let mut laid = super::print_face::place_for_print(s, &mut doc, &bodies, &parts, how);
    // What meshing the bodies reported goes with the print-face warnings. Only a 3MF has parts.
    let write = |format: Format| {
        let parts = if format.takes("objects") { parts.as_slice() } else { &[] };
        solidcraft_io::export_with_parts_as_noted(
            &doc,
            &bodies,
            parts,
            solidcraft_io::ThreeMfLayout { parts_as: solidcraft_io::PartsAs::OneMesh, project },
            format,
            &s.doc.name,
            &s.doc.metadata,
            solidcraft_io::MeshQuality::Standard,
            None,
        )
    };
    let mut fell_back = false;
    let ((bytes, notes), ext) = match (format, write(format)) {
        (_, Ok(b)) => (b, format.extension()),
        (f, Err(_)) if f == Format::THREE_MF && project.is_none() => {
            fell_back = true;
            (write(Format::STL_BINARY)?, "stl")
        }
        (_, Err(e)) => return Err(e.into()),
    };
    laid.warnings.extend(notes);
    Ok(Exported { bytes, ext, fell_back, bodies, laid })
}

/// The placed components with two or more of the sent `bodies`, each with those bodies: the 3MF
/// objects with parts of a sent file (as `objects: "component"` of `file.export`, #8139, less the
/// bodies that are not sent).
fn sent_component_parts(s: &Session, bodies: &[String]) -> Vec<(String, Vec<String>)> {
    super::component_parts(s)
        .into_iter()
        .filter_map(|(object, members)| {
            let members: Vec<String> = members.into_iter().filter(|m| bodies.contains(m)).collect();
            (members.len() >= 2).then_some((object, members))
        })
        .collect()
}

pub(super) fn open_in_easyprint(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.open_in_easyprint";
    let format = match str_(p, "format").map(str::to_ascii_lowercase).as_deref() {
        None | Some("3mf") => Format::THREE_MF,
        Some("stl") => Format::STL_BINARY,
        Some(other) => return Err(bad(cmd, format!("unknown mesh format `{other}` (3mf, stl)"))),
    };
    let upload = s.easyprint_upload.clone().ok_or_else(|| bad(cmd, "not supported yet: this app has no way to reach EasyPrint"))?;
    if !bool_(p, "consent").unwrap_or(false) {
        return Err(bad(cmd, "this uploads the model to Printables' servers: ask the user, then pass `consent: true`"));
    }
    let Exported { bytes, ext, fell_back, laid, .. } = export_bodies(s, cmd, &super::named_bodies(s, cmd, p)?, format)?;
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
