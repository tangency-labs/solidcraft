//! Creo assemblies: an assembly file (`.asm`) places parts and subassemblies that are files of
//! their own, beside it, which cadmpeg's Creo codec names but does not open. [`Externals`] reads
//! each one the assembly places (through the caller's [`crate::Siblings`]), once per file over the
//! whole import, as a Creo file of its own, and [`crate::assembly`] places its bodies where the assembly puts it.
//!
//! A file is found by the model name the assembly stores and the extension its kind says; the
//! caller matches that name against the files it has. A file that places itself, directly or
//! through its subassemblies, and nesting deeper than an import follows, are left out with why.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind, Storage};
use solidcraft_kernel::{IMPORT_MAX_DEPTH, ImportRecords, StepNode};

use crate::{Format, ImportOptions};

/// The Creo assemblies being read above a file, outermost first, by their keys ([`key`]), and the
/// files the whole import has read so far.
#[derive(Clone, Debug, Default)]
pub(crate) struct Chain {
    above: Vec<String>,
    files: Rc<RefCell<Files>>,
}

/// The files one import has read, shared by every assembly in it: a file several of them place is
/// looked up, read and decoded once.
#[derive(Debug, Default)]
struct Files {
    /// The file each model name and extension an assembly stores was found as, by its key;
    /// `None` when there is no such file.
    found: HashMap<(String, &'static str), Option<String>>,
    /// Each file read, by its key: what it holds, or why it was not read.
    read: HashMap<String, Result<Rc<ReadFile>, String>>,
}

/// A part or assembly read from a file of its own.
#[derive(Debug)]
pub(crate) struct ReadFile {
    pub records: ImportRecords,
    /// The part each of the records' bodies is, whichever assemblies it came through.
    pub sources: Vec<Source>,
    /// How many nodes the records' tree has.
    pub nodes: usize,
}

/// A part's body as one body over the whole import: the key of the file that holds it, and its
/// index among the bodies read from that file.
pub(crate) type Source = (String, usize);

fn count_nodes(tree: &[StepNode]) -> usize {
    tree.iter().map(|n| 1 + count_nodes(&n.children)).sum()
}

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
    options: ImportOptions,
    /// The assemblies above each file read here, this one last.
    chain: Chain,
    /// The part each body of this file's records is, once they are placed.
    sources: RefCell<Vec<Source>>,
}

impl Externals {
    /// The files that `name`, a Creo file that `chain` places, places in turn.
    pub(crate) fn new(name: &str, options: &ImportOptions, chain: &Chain) -> Self {
        let mut chain = chain.clone();
        chain.above.push(key(name));
        Externals { options: options.clone(), chain, sources: RefCell::default() }
    }

    /// This file's own key.
    pub(crate) fn key(&self) -> &str {
        self.chain.above.last().map_or("", String::as_str)
    }

    /// Say which part each body of this file's records is.
    pub(crate) fn set_sources(&self, sources: Vec<Source>) {
        *self.sources.borrow_mut() = sources;
    }

    /// [`Self::set_sources`]'s parts, for `bodies` records: a file that places nothing holds its
    /// own bodies, in order.
    pub(crate) fn take_sources(&self, bodies: usize) -> Vec<Source> {
        let set = self.sources.take();
        if set.len() == bodies { set } else { (0..bodies).map(|i| (self.key().to_string(), i)).collect() }
    }

    /// The file `d` (a definition stored in another file) is, or why it was not read. A file read
    /// anywhere in the import is not looked up or read again.
    pub(crate) fn read(&self, d: &ProductDefinition) -> Result<Rc<ReadFile>, String> {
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
        if self.chain.above.len() > IMPORT_MAX_DEPTH {
            return Err("assembly nested too deeply".into());
        }
        let missing = || format!("its file ({shown}) was not found beside the assembly");
        let asked = (object.to_ascii_lowercase(), ext);
        let known = self.chain.files.borrow().found.get(&asked).cloned();
        let (k, fresh) = match known {
            Some(found) => (found.ok_or_else(missing)?, None),
            None => {
                let file = (siblings.0)(&object, ext);
                let k = file.as_ref().map(|(name, _)| key(name));
                self.chain.files.borrow_mut().found.insert(asked, k.clone());
                (k.ok_or_else(missing)?, file)
            }
        };
        if self.chain.above.contains(&k) {
            return Err(format!("{k} places itself"));
        }
        if let Some(done) = self.chain.files.borrow().read.get(&k) {
            return done.clone();
        }
        // Found before but not read: only a file that was above the one that asked, which is
        // read once that one is done.
        let Some((file, bytes)) = fresh.or_else(|| (siblings.0)(&object, ext)) else {
            return Err(missing());
        };
        let options = ImportOptions { name: file.clone(), bodies: true, history: false, meshes: false, ..self.options.clone() };
        let read = crate::read_nested(&bytes, Format::Creo, &options, &self.chain).map(|(imported, sources)| {
            let mut records = imported.records;
            // What cadmpeg could not bring over from the part, with the part's own warnings.
            records.warnings.extend(imported.warnings.into_iter().map(|w| format!("{file}: {w}")));
            records.invalidate_digest();
            let nodes = count_nodes(&records.tree);
            Rc::new(ReadFile { records, sources, nodes })
        });
        let read = read.map_err(|e| e.to_string());
        self.chain.files.borrow_mut().read.insert(k, read.clone());
        read
    }
}
