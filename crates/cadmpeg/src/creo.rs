//! Creo assemblies: an assembly file (`.asm`) places parts and subassemblies that are files of
//! their own, beside it, which cadmpeg's Creo codec names but does not open. [`Externals`] reads
//! each one the assembly places (through the caller's [`crate::Siblings`]) as a Creo file of its
//! own, once per file over the whole import, and [`crate::assembly`] places its bodies where the
//! assembly puts it. Only a file whose parts depend on where it is placed is read again there.
//!
//! A file is found by the model name the assembly stores and the extension its kind says; the
//! caller matches that name against the files it has. A file that places itself, directly or
//! through its subassemblies, and nesting deeper than an import follows, are left out with why.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeReport;
use solidcraft_kernel::{IMPORT_MAX_DEPTH, ImportRecords, StepNode};

use crate::{Format, ImportOptions};

/// The Creo assemblies being read above a file, outermost first, by their keys ([`key`]), and the
/// files the whole import has read so far.
#[derive(Clone, Debug, Default)]
pub(crate) struct Chain {
    above: Vec<String>,
    /// How many products are above the innermost of `above` in the import's tree.
    level: usize,
    files: Rc<RefCell<Files>>,
    /// What reading the innermost of `above` has come to so far.
    reach: Rc<RefCell<Reach>>,
}

/// Most times one import reads files again because what they hold depends on where they are
/// placed: assemblies that place each other can be reached along more paths than can be read.
const MAX_REREADS: usize = 256;

/// How what a file holds depends on the assemblies above it.
#[derive(Clone, Debug, Default)]
struct Reach {
    /// The outermost of the assemblies above that a part was left out for: the one the part is,
    /// or the first when the nesting was too deep. `None` when nothing was left out.
    cut: Option<usize>,
    /// The files under this one, by their keys.
    within: HashSet<String>,
}

impl Reach {
    fn cut_at(&mut self, above: usize) {
        self.cut = Some(self.cut.map_or(above, |c| c.min(above)));
    }
}

type Read = Result<Rc<ReadFile>, String>;

/// The files one import has read, shared by every assembly in it: a file several of them place is
/// looked up, read and decoded once, unless where it is placed decides what it holds.
#[derive(Debug, Default)]
struct Files {
    /// The file each model name and extension an assembly stores was found as, by its key;
    /// `None` when there is no such file.
    found: HashMap<(String, &'static str), Option<String>>,
    /// Each file read whole, by its key: what it holds, or why it was not read, and the files
    /// under it. Under one of those files it holds less, and is read again.
    read: HashMap<String, (Read, HashSet<String>)>,
    /// Each file that a part was left out of for an assembly above it, by those assemblies, its
    /// level in the tree and its key: it holds this only there.
    cut: HashMap<(Vec<String>, usize, String), (Read, Reach)>,
    /// The last of `cut` for each file, which stands in once `rereads` runs out.
    last_cut: HashMap<String, Read>,
    /// How many times a file was read again.
    rereads: usize,
    /// Why parts were left out for the assemblies above them.
    left_out: BTreeSet<String>,
    /// How many faces were found in each file's part, by its key.
    faces: HashMap<String, usize>,
}

/// A part or assembly read from a file of its own.
#[derive(Debug)]
pub(crate) struct ReadFile {
    pub records: ImportRecords,
    /// The part each of the records' bodies is, whichever assemblies it came through.
    pub sources: Vec<Source>,
    /// How many nodes the records' tree has.
    pub nodes: usize,
    /// How many levels the tree takes where the file is placed: its one root is the node that
    /// places it, and several are under that node.
    height: usize,
}

/// A part's body as one body over the whole import: the key of the file that holds it, and its
/// index among the bodies read from that file.
pub(crate) type Source = (String, usize);

fn levels(tree: &[StepNode]) -> usize {
    tree.iter().map(|n| 1 + levels(&n.children)).max().unwrap_or(0)
}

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

/// The note cadmpeg gives an assembly whose components are files of their own, that it does not
/// open them: [`Externals`] does, and says which it could not.
pub(crate) const NOT_OPENED: &str = "creo/assembly.components-external";

/// cadmpeg's note that a file's length unit is not one it knows, so it took the lengths as mm.
const UNIT_ASSUMED: &str = "creo/geometry.length-unit-assumed";

/// cadmpeg's count of the faces it found in a Creo file's part, those it could not read among them.
const FACES_IN_FILE: &str = "brep_candidate_face_count";

/// How many faces cadmpeg found in a Creo file's part, from its `report` of reading it. The report
/// gives its counts only when it is written out, so what else it holds is dropped first.
pub(crate) fn faces_in_file(mut report: DecodeReport) -> Option<usize> {
    report.losses = Vec::new();
    report.notes = Vec::new();
    report.transfer_ledger = Default::default();
    let written = serde_json::to_value(report).ok()?;
    usize::try_from(written.get("coverage")?.get(FACES_IN_FILE)?.as_u64()?).ok().filter(|n| *n > 0)
}

/// How many of the faces of each file's part came in, by the file's key. `sources` says which part
/// each body is; a part placed more than once counts once, and so does a face read as several.
fn faces_read(records: &ImportRecords, sources: &[Source]) -> HashMap<String, usize> {
    let mut seen = HashSet::new();
    let mut read = HashMap::new();
    for (body, source) in records.bodies.iter().zip(sources) {
        if body.brep.is_some() && seen.insert(source) {
            *read.entry(source.0.clone()).or_default() += body.face_origin.iter().collect::<HashSet<_>>().len();
        }
    }
    read
}

/// Put what matters most about a Creo import before the hundreds of notes cadmpeg can give: whose
/// unit was assumed, and each part that came in as an open surface. cadmpeg reads many real parts
/// in part only, and the faces it did read are then no solid. `file` is the name of the file the
/// import is of, `sources` the part each body is, and `chain` what reading the files came to.
///
/// Each file of an assembly has a unit of its own, so there a note names the file it is about: only
/// that part may need scaling. An assembly file's unit is that of the places it puts its parts in.
pub(crate) fn say_first(imported: &mut crate::Imported, file: &str, sources: &[Source], chain: &Chain) {
    use solidcraft_kernel::{IssueKind, record_note};
    let own_key = key(file);
    let assembly = sources.iter().any(|(part, _)| *part != own_key);
    let read = faces_read(&imported.records, sources);
    let files = chain.files.borrow();
    let records = &mut imported.records;
    let mut first = Vec::new();
    // The file's own note starts with cadmpeg's code; a file it places has its name before that.
    let own = imported.warnings.iter().any(|w| w.starts_with(UNIT_ASSUMED)).then_some(file);
    let placed = records.warnings.iter().filter_map(|w| w.split_once(UNIT_ASSUMED)?.0.strip_suffix(": "));
    let mut said = HashSet::new();
    for name in own.into_iter().chain(placed).filter(|name| said.insert(*name)) {
        first.push(if !assembly {
            let detail =
                "the file's length unit was not recognized, so its sizes were taken as millimeters; if it was drawn in inches, scale it by 25.4";
            record_note(None, "", IssueKind::UnitAssumed, 0, detail)
        } else if name == file || key(name).ends_with(".asm") {
            let detail = format!(
                "{name}: the length unit of this assembly file was not recognized, so the positions of its parts were taken as millimeters; \
                 the sizes of the parts do not depend on it"
            );
            record_note(None, name, IssueKind::PositionUnitAssumed, 0, &detail)
        } else {
            let detail = format!(
                "{name}: the length unit of this part was not recognized, so its sizes were taken as millimeters; \
                 if it was drawn in inches, scale only this part by 25.4, not the whole import"
            );
            record_note(None, name, IssueKind::UnitAssumed, 0, &detail)
        });
    }
    for (item, body) in (1u64..).zip(&records.bodies) {
        let Some(brep) = body.brep.as_ref().filter(|_| body.is_open()) else { continue };
        let name = Some(body.name.as_str()).filter(|n| !n.is_empty()).or(body.path.last().map(String::as_str)).unwrap_or("a part");
        let faces = brep.faces.len();
        let source = sources.get(item as usize - 1).map(|(part, _)| part);
        let came = source.and_then(|part| Some((*read.get(part)?, *files.faces.get(part)?)));
        let file = if assembly { "its file" } else { "the file" };
        let detail = match came {
            Some((read, all)) if read < all => {
                format!("{name}: came in as an open surface, not a solid: only {read} of the {all} faces found in {file} could be read")
            }
            Some((_, all)) => {
                format!("{name}: came in as an open surface, not a solid: all {all} faces found in {file} were read, but they do not close")
            }
            None => format!(
                "{name}: came in as an open surface with {faces} face{}, not a solid; faces of the part may be missing",
                if faces == 1 { "" } else { "s" }
            ),
        };
        first.push(record_note(Some(item), "", IssueKind::ImportedAsSurfaces, 0, &detail));
    }
    if !first.is_empty() {
        records.warnings.splice(0..0, first);
        records.invalidate_digest();
    }
}

/// The product name of the file called `name`: without its extension, nor a Creo version number
/// after that (`plate.prt.3` is `plate`).
pub(crate) fn stem(name: &str) -> Option<String> {
    let path = std::path::Path::new(name);
    let stem = std::path::Path::new(path.file_stem()?);
    let version = path.extension().is_some_and(|e| e.to_string_lossy().bytes().all(|b| b.is_ascii_digit()));
    let creo = stem.extension().is_some_and(|e| e.eq_ignore_ascii_case("prt") || e.eq_ignore_ascii_case("asm"));
    let stem = if version && creo { stem.file_stem()? } else { stem.as_os_str() };
    Some(stem.to_string_lossy().to_string())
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

    /// Say how many faces were found in this file's part.
    pub(crate) fn set_faces(&self, faces: usize) {
        self.chain.files.borrow_mut().faces.insert(self.key().to_string(), faces);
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

    /// How many products are above this file's own in the import's tree, when it has `roots` of
    /// them: placed by another file, one root is the node that places it, and several are under it.
    pub(crate) fn level(&self, roots: usize) -> usize {
        self.chain.level + usize::from(self.chain.above.len() > 1 && roots != 1)
    }

    /// Say that this file's components are left out, below the levels an import's tree takes.
    pub(crate) fn too_deep(&self) -> String {
        self.leave_out(0, format!("{} is nested too deeply to read what it places", self.key()))
    }

    /// The file `d` (a definition stored in another file) is, placed by a node `level` levels
    /// below the import's root, or why it was not read. A file read whole anywhere in the import
    /// is not looked up or read again where it fits.
    pub(crate) fn read(&self, d: &ProductDefinition, level: usize) -> Read {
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
            return Err(self.too_deep());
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
        if let Some(at) = self.chain.above.iter().position(|a| *a == k) {
            return Err(self.leave_out(at, format!("{k} places itself")));
        }
        if let Some(done) = self.done(&k, level) {
            return done;
        }
        // Found before but to be read here: a file that was above the one that asked, or one that
        // holds something else here.
        let Some((file, bytes)) = fresh.or_else(|| (siblings.0)(&object, ext)) else {
            return Err(missing());
        };
        let options = ImportOptions { name: file.clone(), bodies: true, history: false, meshes: false, joints: false, ..self.options.clone() };
        let below = Chain { reach: Rc::default(), level, ..self.chain.clone() };
        let read = crate::read_nested(&bytes, Format::Creo, &options, &below).map(|(imported, sources)| {
            let mut records = imported.records;
            // What cadmpeg could not bring over from the part, with the part's own warnings.
            records.warnings.extend(imported.warnings.into_iter().map(|w| format!("{file}: {w}")));
            records.invalidate_digest();
            let nodes = count_nodes(&records.tree);
            let height = levels(&records.tree) + usize::from(records.tree.len() != 1);
            Rc::new(ReadFile { records, sources, nodes, height })
        });
        let read = read.map_err(|e| e.to_string());
        let reach = below.reach.take();
        self.under(&k, &reach);
        let mut files = self.chain.files.borrow_mut();
        // Left out for this file itself or one under it, a part is left out wherever this is placed.
        if reach.cut.is_some_and(|at| at < self.chain.above.len()) {
            files.last_cut.insert(k.clone(), read.clone());
            files.cut.insert((self.chain.above.clone(), level, k), (read.clone(), reach));
        } else {
            files.read.entry(k).or_insert_with(|| (read.clone(), reach.within));
        }
        read
    }

    /// Note that a part is left out for the assembly `at` in those above, and `why`.
    fn leave_out(&self, at: usize, why: String) -> String {
        self.chain.reach.borrow_mut().cut_at(at);
        self.chain.files.borrow_mut().left_out.insert(why.clone());
        why
    }

    /// For the file the import is of, once it is read: why parts were left out for the assemblies
    /// above them, where `said` does not have it. A subassembly left with nothing gives only its
    /// first reason.
    pub(crate) fn unsaid(&self, said: &[&String]) -> Vec<String> {
        if self.chain.above.len() > 1 {
            return Vec::new();
        }
        let files = self.chain.files.borrow();
        files.left_out.iter().filter(|why| !said.iter().any(|s| s.contains(why.as_str()))).map(|why| format!("parts were left out: {why}")).collect()
    }

    /// What the file `k` holds here, when it was read before and need not be read again: read
    /// whole, with none of the assemblies above under it and few enough levels to fit `level`
    /// levels down, or read at this same place. After [`MAX_REREADS`] any earlier read of it that
    /// fits stands in, whose warnings say what it leaves out.
    fn done(&self, k: &str, level: usize) -> Option<Read> {
        let fits = |read: &Read| read.as_ref().map_or(true, |file| level + file.height <= IMPORT_MAX_DEPTH);
        let mut files = self.chain.files.borrow_mut();
        if let Some((read, within)) = files.read.get(k)
            && fits(read)
            && !self.chain.above.iter().any(|a| within.contains(a))
        {
            self.under(k, &Reach { cut: None, within: within.clone() });
            return Some(read.clone());
        }
        if let Some((read, reach)) = files.cut.get(&(self.chain.above.clone(), level, k.to_string())) {
            self.under(k, reach);
            return Some(read.clone());
        }
        let before = files.read.get(k).map(|(read, _)| read).or_else(|| files.last_cut.get(k)).cloned()?;
        if files.rereads < MAX_REREADS {
            files.rereads += 1;
            return None;
        }
        drop(files);
        self.under(k, &Reach { cut: Some(0), within: HashSet::new() });
        Some(if fits(&before) { before } else { Err(self.too_deep()) })
    }

    /// Count `k`, a file this one places and that came to `reach`, into what this file came to.
    fn under(&self, k: &str, reach: &Reach) {
        let mut own = self.chain.reach.borrow_mut();
        own.within.insert(k.to_string());
        own.within.extend(reach.within.iter().cloned());
        if let Some(at) = reach.cut.filter(|at| *at < self.chain.above.len()) {
            own.cut_at(at);
        }
    }
}
