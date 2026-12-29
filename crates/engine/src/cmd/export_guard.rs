//! An export never takes a design's place. The commands that write a file in another format take
//! any `path`, so `timeline.export_script` or `file.export_stl` given the design's own name replaced
//! the design with the script or the mesh. A path named as a design, drawing or drawing template is
//! refused before the command does any work.

use serde_json::Value;
use solidcraft_io::Format;

use crate::{EngineError, Result, Session};

/// The commands that write `path` (`trace` for `diagnostics.profile`) in a format that is no
/// design. `file.export` is apart: without a `format` of another kind it saves a design there.
/// Left out: the commands that already take only their own extension (`drawing.export`,
/// `drawing.print`, `render.export`, `library.export`, `drawing.save_file`, `drawing.template.save`).
const EXPORTS: &[&str] = &[
    "assembly.bom",
    "diagnostics.profile",
    "file.export_3mf",
    "file.export_face_dxf",
    "file.export_mjcf",
    "file.export_obj",
    "file.export_sdf",
    "file.export_step",
    "file.export_stl",
    "file.export_urdf",
    "file.export_urdf_options",
    "file.export_view_dxf",
    "form.blend.export",
    "frame.export_cope_dxf",
    "motion.export",
    "motion.export_animation",
    "parameters.export",
    "settings.profile.export",
    "sheet.export_bend_table",
    "sheet.export_dxf",
    "sketch.export_dxf",
    "sketch.export_svg",
    "timeline.export_script",
    "weld.export",
];

/// Whether `file.export` would write a design for `format`, read as it reads it: an installed
/// exporter's id first, then a name or a file name (`json`, `.sc`, `copy.json`).
fn is_design_format(s: &Session, format: &str) -> bool {
    let plugin = format.contains('.') && crate::plugin::exporters(s).iter().any(|e| e.id == format);
    !plugin && Format::from_name(format).ok().is_some_and(|f| Format::from_name("json").is_ok_and(|design| f == design))
}

/// The extension of `path` when it names a design, drawing or drawing template.
fn design_extension(path: &str) -> Option<&str> {
    let ext = std::path::Path::new(path).extension()?.to_str()?;
    let drawings = [solidcraft_io::DRAWING_EXT, solidcraft_io::TEMPLATE_EXT];
    (solidcraft_io::is_design_ext(ext) || drawings.iter().any(|d| ext.eq_ignore_ascii_case(d))).then_some(ext)
}

/// Refuse command `id` when `params` would have it write another format over a design.
pub(crate) fn refuse(s: &Session, id: &str, params: &Value) -> Result<()> {
    let key = match id {
        "diagnostics.profile" => "trace",
        // A design `format`, or none, saves the design: only another format exports.
        "file.export" if params.get("format").and_then(Value::as_str).is_some_and(|f| !is_design_format(s, f)) => "path",
        _ if EXPORTS.contains(&id) => "path",
        _ => return Ok(()),
    };
    let Some(path) = params.get(key).and_then(Value::as_str) else { return Ok(()) };
    let Some(ext) = design_extension(path) else { return Ok(()) };
    Err(EngineError::BadParams {
        cmd: id.to_string(),
        msg: format!("`{key}`: {path} is a SolidCraft design or drawing file (.{ext}), which this export would replace; give another name"),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_export_never_takes_a_designs_place() {
        let dir = std::env::temp_dir().join(format!("solidcraft-export-guard-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5})).unwrap();
        let design = dir.join("part.sc");
        let path = design.to_str().unwrap();
        let mut cases: Vec<(&str, Value)> = EXPORTS.iter().map(|id| (*id, json!({"path": path, "trace": path, "name": "A"}))).collect();
        for format in ["stl", "step", "obj", "3mf"] {
            cases.push(("file.export", json!({"path": path, "format": format})));
        }
        for (id, params) in cases {
            std::fs::write(&design, b"the design").unwrap();
            let refused = s.execute(id, &params).map(|_| ()).unwrap_err().to_string();
            assert!(refused.contains("which this export would replace"), "{id}: {refused}");
            assert_eq!(std::fs::read(&design).unwrap(), b"the design", "{id} wrote over the design");
        }
        for name in ["a.scprt", "a.SCASM", "a.solidcraft", "a.scdwg", "a.scdwgt"] {
            assert!(refuse(&s, "timeline.export_script", &json!({"path": name})).is_err(), "{name}");
        }
        // A save, a copy of the design and an export under its own extension are as before.
        for (id, params) in [
            ("file.export", json!({"path": "copy.sc"})),
            ("file.export", json!({"path": "copy.sc", "format": "sc"})),
            ("file.export", json!({"path": "copy.sc", "format": "json"})),
            ("file.export", json!({"path": "copy.sc", "format": ".json"})),
            ("file.export", json!({"path": "copy.sc", "format": "copy.sc"})),
            ("file.save_as", json!({"path": "copy.sc"})),
            ("timeline.export_script", json!({"path": "script.json"})),
            ("timeline.export_script", json!({})),
        ] {
            assert!(refuse(&s, id, &params).is_ok(), "{id} {params}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_listed_export_is_a_command() {
        for id in EXPORTS {
            assert!(crate::find_command(id).is_some(), "{id}");
        }
    }
}
