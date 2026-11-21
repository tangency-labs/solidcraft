//! The tool design an Amalgamate places (#18799), opened the way Insert Design opens a linked
//! design: the same location checks, configuration row and evaluation, in a session of its own.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Source, configuration_id, configuration_key, link_refused, parse_design_bytes, read_link};
use crate::cmd::design_link::{absolute, same_file};
use crate::params::bad;
use crate::{EngineError, Result, Session};

/// A tool design, opened.
pub(in crate::cmd) struct OpenedTool {
    /// The design's file, as an absolute path.
    pub file: PathBuf,
    /// The file's bytes, for its digest.
    pub bytes: Vec<u8>,
    /// The configuration row the design is built with, and that row's identity.
    pub row: Option<u64>,
    pub identity: Option<u64>,
    /// The design, evaluated with that row active.
    pub part: Session,
}

/// Open the design `given` names, from the design saved at `own`, with the configuration row `p`
/// selects. The selector is read and the location checked before anything is asked of the disk;
/// a design can't place itself.
pub(in crate::cmd) fn open_tool(own: Option<&str>, given: &str, p: &Value, validation: solidcraft_kernel::Validation, cmd: &str) -> Result<OpenedTool> {
    let selection = configuration_key(p, None, cmd)?;
    link_refused(own, given).map_err(|e| bad(cmd, e.to_string()))?;
    let file = absolute(Path::new(given));
    if own.is_some_and(|own| same_file(Path::new(own), &file)) {
        return Err(bad(cmd, "a design can't place itself as a tool"));
    }
    let bytes = read_link(&file, own, false)?;
    let selected = configuration_id(&bytes, selection, None).map_err(|e| bad(cmd, e.to_string()))?;
    let shown = file.display().to_string();
    let (doc, saved) = parse_design_bytes(&Source::File(file.clone()), &bytes)?;
    let mut part = Session::opened_at_validating(doc, saved.as_ref(), Some(&shown), validation);
    let row = selected.and_then(|c| c.row);
    if let Some(row) = row {
        // The same rule, rebuild and style validation as an interactive activation.
        part.execute("config.activate", &json!({"row": row})).map_err(|e| EngineError::Other(format!("{shown}: {e}")))?;
    }
    Ok(OpenedTool { file, bytes, row, identity: selected.and_then(|c| c.identity), part })
}
