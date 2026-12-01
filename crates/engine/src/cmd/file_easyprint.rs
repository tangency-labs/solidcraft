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
pub(super) fn export_bodies(s: &Session, cmd: &str, named: &[String], format: Format) -> Result<Exported> {
    let mut bodies = named.to_vec();
    if bodies.is_empty() {
        bodies = s.selected_items()?.into_iter().filter_map(|x| if let crate::Sel::Body { name } = x { Some(name) } else { None }).collect();
    }
    if bodies.is_empty() {
        return Err(bad(cmd, "select the bodies to send, or give `bodies`"));
    }
    let mut doc = s.doc.painted(&*s.world_state()?);
    // The design's manufacturing intent is applied like a file export does, on this copy: a send
    // is an export (print bridges in FDM mode go to the slicer too). Each added body is laid
    // with the body it belongs to.
    let added = crate::intent::apply_on_copy(&s.doc, &mut doc, &bodies, format, None).map_err(|e| bad(cmd, e))?;
    let mut written = bodies.clone();
    written.extend(added.names.iter().cloned());
    let mut laid = super::print_face::lay_on_print_faces_with(s, &mut doc, &written, &[], &added.hosts);
    laid.warnings.extend(added.warnings);
    // What meshing the bodies reported goes with the print-face warnings.
    let write = |format| {
        solidcraft_io::export_with_parts_noted(&doc, &written, &[], format, &s.doc.name, &s.doc.metadata, solidcraft_io::MeshQuality::Standard, None)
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
    let Exported { bytes, ext, fell_back, laid, .. } = export_bodies(s, cmd, &string_list(cmd, p, "bodies")?, format)?;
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

#[cfg(test)]
mod tests {
    use serde_json::json;
    use solidcraft_io::Format;

    use super::export_bodies;
    use crate::Session;

    /// A plate with a counterbore cut from below: its step at z = 4 would print unsupported.
    fn plate() -> Session {
        let mut s = Session::default();
        for (id, p) in [
            ("solid.box", json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"})),
            (
                "solid.hole",
                json!({"position": [15, 15, 0], "direction": [0, 0, 1], "diameter": 6, "type": "counterbore", "cb_diameter": 11, "cb_depth": 4}),
            ),
        ] {
            assert!(s.execute(id, &p).is_ok(), "{id}");
        }
        s
    }

    fn objects(s: &Session) -> usize {
        let sent = export_bodies(s, "file.send_to_slicer", &["Plate".to_string()], Format::ThreeMf).map(|e| e.bytes).unwrap_or_default();
        solidcraft_io::read_3mf(&sent).map(|(o, _)| o.len()).unwrap_or(0)
    }

    /// Send to App writes what a file export writes: the intent of the design's mode is applied
    /// (print bridges in FDM mode), and nothing is added while the mode is none.
    #[test]
    fn a_send_applies_the_manufacturing_intent_like_a_file_export() {
        let mut s = plate();
        assert_eq!(objects(&s), 1, "mode none: the plate alone");
        assert!(s.execute("intent.mode.set", &json!({"mode": "fdm"})).is_ok());
        assert!(objects(&s) >= 2, "FDM: the plate and the bridge of its step");
        assert!(s.execute("intent.mode.set", &json!({"mode": "cnc"})).is_ok());
        assert_eq!(objects(&s), 1, "CNC: no print bridge");
    }
}
