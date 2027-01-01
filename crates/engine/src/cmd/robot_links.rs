//! The designs linked components name, read for a robot export (#24246): URDF, MJCF and SDF with
//! `expand_linked` put the links, joints, motion links and physical overrides of a linked design
//! into the robot instead of one welded block.
//!
//! The file is read as every other link's is: through [`read_link`], so a network location that is
//! not allowed, a device and what lies outside the folders an agent may use are refused with the
//! reason, and the design is opened as a linked design opens ([`Session::opened_at_validating_with_repairs`]),
//! which reads the bodies a design saved without them leaves out under the same folder rule. The
//! export hands this reader the files of the designs it is expanding, so a link back to one of them
//! is refused before anything is read.

use std::path::Path;

use serde_json::json;
use solidcraft_doc::DesignLink;
use solidcraft_io::urdf::{LinkedDesign, LinkedDesigns};

use super::{Source, absolute, parse_design_bytes, read_link, resolve, same_file, selected_configuration};
use crate::Session;

/// Reads the linked designs of a robot export.
pub(crate) struct RobotDesigns {
    /// How the designs are checked as they are evaluated, as the session that exports has it.
    pub validation: solidcraft_kernel::Validation,
}

impl LinkedDesigns for RobotDesigns {
    fn load(&self, from: Option<&str>, chain: &[String], link: &DesignLink) -> Result<LinkedDesign, String> {
        if link.path.is_empty() {
            return Err("the link names no file: its design was held in memory".to_string());
        }
        let file = resolve(from, &link.path);
        let shown = absolute(&file).to_string_lossy().into_owned();
        // The path's text first, so a refused location is never asked of the disk; the same file
        // under another spelling (an alias, another case) only where the folders allow looking.
        // A network location or a device is never opened to compare: not even to see it is a file
        // of the chain.
        let may_look = solidcraft_io::vfs::design_path_refusal(&shown, from).is_none() && solidcraft_io::vfs::check(&shown).is_ok();
        let looped = chain.iter().any(|c| absolute(Path::new(c)) == absolute(&file) || (may_look && same_file(Path::new(c), &file)));
        if looped {
            return Err(format!("{shown}: it links back to a design being expanded, which would never end"));
        }
        let bytes = read_link(&file, from, false).map_err(|e| e.to_string())?;
        let (mut doc, saved) = parse_design_bytes(&Source::File(file.clone()), &bytes).map_err(|e| e.to_string())?;
        doc.runs_on = solidcraft_doc::kernel_stamp::RunsOn::as_here();
        let selected = selected_configuration(link);
        if let Some(selected) = selected
            && let Some(row) = selected.row
            && doc.configs.row_identity(row) != selected.identity
        {
            let why = super::configuration_mismatch(&doc, row);
            return Err(format!("{shown}: configuration `{row}` {why}; select a configuration again"));
        }
        let (mut part, _) = Session::opened_at_validating_with_repairs(doc, saved.as_ref(), Some(&shown), self.validation);
        if let Some(selected) = selected {
            if let Some(row) = selected.row {
                part.execute("config.activate", &json!({"row": row})).map_err(|e| format!("{shown}: {e}"))?;
            }
            if let Some(values) = selected.parameters {
                let mut next = (*part.doc).clone();
                next.set_parameters_within_limits(values.pairs()).map_err(|e| format!("{shown}: {e}"))?;
                *part.doc_mut() = next;
                part.refresh();
            }
        }
        if let Some(e) = part.model.results.iter().find_map(|r| r.error.clone()) {
            return Err(format!("{shown}: the design has a feature that fails ({e})"));
        }
        let state = part.doc.painted(&part.model.state());
        Ok(LinkedDesign { doc: (*part.doc).clone(), state, file: shown })
    }
}
