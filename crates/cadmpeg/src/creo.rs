//! Creo assemblies: an assembly file (`.asm`) places parts and subassemblies that are files of
//! their own, beside it, which cadmpeg's Creo codec names but does not open. [`Externals`] reads
//! each one the assembly places (through the caller's [`crate::Siblings`]), once per file, as a
//! Creo file of its own, and [`crate::assembly`] places its bodies where the assembly puts it.
//!
//! A file is found by the model name the assembly stores and the extension its kind says; the
//! caller matches that name against the files it has. A file that places itself, directly or
//! through its subassemblies, and nesting deeper than an import follows, are left out with why.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind, Storage};
use solidcraft_kernel::{IMPORT_MAX_DEPTH, ImportRecords};

use crate::{Format, ImportOptions};

/// The Creo assemblies being read above a file, outermost first, by their keys ([`key`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct Chain(Vec<String>);

/// Whether `ir` places parts it does not hold: a definition stored in a file that was not read.
pub(crate) fn places_files(ir: &CadIr) -> bool {
    !ir.model.occurrences.is_empty() && ir.model.product_definitions.iter().any(|d| matches!(d.storage, Storage::External(_)))
}

/// A Creo file's name as one file whatever its version and case: `Bracket.PRT.3` is `bracket.prt`.
pub(crate) fn key(name: &str) -> String {
    let name = std::path::Path::new(name).file_name().map_or_else(|| name.to_string(), |n| n.to_string_lossy().to_string());
    let lower = name.to_ascii_lowercase();
    match lower.rsplit_once('.') {
        Some((stem, version)) if !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit()) => stem.to_string(),
        _ => lower,
    }
}

/// The files a Creo assembly places, read as it asks for them.
pub(crate) struct Externals {
    /// How each file is read: the assembly's own options, under its name.
    options: ImportOptions,
    /// The assemblies above each file read here, this one last.
    chain: Chain,
    /// Each file read, by its key: its records, or why it was not read.
    read: RefCell<HashMap<String, Result<Rc<ImportRecords>, String>>>,
}

impl Externals {
    /// The files that `name`, a Creo file that `chain` places, places in turn.
    pub(crate) fn new(name: &str, options: &ImportOptions, chain: &Chain) -> Self {
        let mut chain = chain.clone();
        chain.0.push(key(name));
        Externals { options: options.clone(), chain, read: RefCell::new(HashMap::new()) }
    }

    /// The records of the file `d` (a definition stored in another file) is, and the file's key,
    /// or why it was not read. A file already read is not read again.
    pub(crate) fn read(&self, d: &ProductDefinition) -> Result<(String, Rc<ImportRecords>), String> {
        let Storage::External(document) = &d.storage else {
            return Err("the file does not say which part it is".into());
        };
        let object = document.object.as_ref().map(|o| o.as_str().to_string()).or_else(|| {
            let path = document.path.as_ref()?;
            let file = path.as_str().rsplit(['/', '\\']).next().unwrap_or_default();
            Some(file.split('.').next().unwrap_or_default().to_string()).filter(|s| !s.is_empty())
        });
        let Some(object) = object.map(|o| o.trim().to_string()).filter(|o| !o.is_empty()) else {
            return Err("it is a part in another file, and the assembly does not name the file".into());
        };
        let ext = match d.kind {
            Some(ProductDefinitionKind::Part) => "prt",
            Some(ProductDefinitionKind::Assembly) => "asm",
            _ => "",
        };
        let shown = if ext.is_empty() { object.clone() } else { format!("{object}.{ext}") };
        let Some(siblings) = self.options.siblings.as_ref() else {
            return Err(format!("it is in its own file ({shown}), and no files beside the assembly can be read here"));
        };
        if self.chain.0.len() > IMPORT_MAX_DEPTH {
            return Err("assembly nested too deeply".into());
        }
        let Some((file, bytes)) = (siblings.0)(&object, ext) else {
            return Err(format!("its file ({shown}) was not found beside the assembly"));
        };
        let k = key(&file);
        if self.chain.0.contains(&k) {
            return Err(format!("{file} places itself"));
        }
        if let Some(done) = self.read.borrow().get(&k) {
            return done.clone().map(|r| (k.clone(), r));
        }
        let options = ImportOptions { name: file.clone(), bodies: true, history: false, meshes: false, ..self.options.clone() };
        let read = crate::read_nested(&bytes, Format::Creo, &options, &self.chain).map(|imported| {
            let mut records = imported.records;
            // What cadmpeg could not bring over from the part, with the part's own warnings.
            records.warnings.extend(imported.warnings.into_iter().map(|w| format!("{file}: {w}")));
            records.invalidate_digest();
            Rc::new(records)
        });
        let read = read.map_err(|e| e.to_string());
        self.read.borrow_mut().insert(k.clone(), read.clone());
        read.map(|r| (k, r))
    }
}
