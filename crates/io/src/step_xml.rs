//! STEP XML (`.stpx`): the product structure of an assembly as AP242 Domain Model XML
//! (ISO/TS 10303-4442), which names the files its parts' geometry is in. This module reads the XML
//! into plain values and nothing else: it opens no file, builds no body and works out no placement.
//! The caller finds the files and places the parts.
//!
//! Assemblies require AP242 Edition 3. [`read_inspections`] reads a separate view of numerical
//! measurements and evaluations in Editions 2, 3 and 4. The assembly reader follows the
//! MBx-IF recommended practices "AP242 Domain Model XML
//! Product & Assembly Structure" 4.0; the section numbers below are that document's. Version 3.1,
//! which was written for Edition 3, has the same elements and the same rules for a placement.
//!
//! What the reader makes of a file:
//! - a [`Part`] for each view of a part that is placed in an assembly or stands at the top (5.1);
//! - a [`Usage`] for each `NextAssemblyOccurrenceUsage` (7.1), with its [`Placement`] as the file
//!   writes it (7.3) and the unit of length that holds there (6.1, 7.3.1);
//! - a [`File`] for each file a part's geometry is in (6.1.1, 9.1, 11.1, 11.2);
//! - and what it did not take: a count by type ([`Read::skipped`]) and a sentence for each thing the
//!   user should know of ([`Read::warnings`]). Something the reader doesn't know never fails the
//!   file (4.2.2).
//!
//! The file is untrusted. The XML is read by [`tree`]; here the assembly is checked to hold no part
//! inside itself, to nest no deeper than [`MAX_LEVELS`] and to place no more than
//! [`MAX_PLACEMENTS`] parts, counted with every repetition of a subassembly.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::safe_zip::MAX_PATH_BYTES;

mod inspection;
mod schema;
mod tree;

pub use inspection::{Inspections, Measurement, read_inspections};
pub use schema::Schema;
use tree::Tree;

/// Deepest nesting of assemblies.
pub const MAX_LEVELS: usize = 30;
/// Most parts placed, each repetition of a subassembly counted with all that is in it.
pub const MAX_PLACEMENTS: usize = 100_000;
/// Most files named, each counted for every part that names it.
const MAX_FILES_NAMED: usize = 1_000_000;
/// Longest name kept, in characters. A path is no name: it is kept whole.
const MAX_NAME: usize = 500;

/// Why a file is not read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("this is an XML file but not STEP XML: its root element is `{0}`, and STEP XML has `Uos` with an AP242 schema")]
    NotStepXml(String),
    #[error("this is STEP data in XML by ISO 10303-28, which SolidCraft does not read; it reads STEP XML of AP242 Edition 3")]
    Part28,
    #[error("this STEP XML file is written by {0}, which SolidCraft does not read yet; it reads AP242 Edition 3")]
    Edition(Schema),
    #[error("this STEP XML file names a schema SolidCraft does not know (`{0}`); it reads AP242 Edition 3")]
    UnknownSchema(String),
    #[error("the STEP XML file has a document type definition (DOCTYPE), which SolidCraft does not read")]
    DocType,
    #[error("the STEP XML file refers to the entity `&{0};`, which SolidCraft does not read")]
    Entity(String),
    #[error("the STEP XML file is not well-formed at byte {at}: {why}")]
    Syntax { at: u64, why: String },
    #[error("the STEP XML file ends before its last element is closed: it is cut off")]
    Truncated,
    #[error("the STEP XML file has more elements than SolidCraft reads")]
    TooManyElements,
    #[error("the STEP XML file nests its elements more than {0} deep")]
    TooDeep(usize),
    #[error("cannot read STEP XML inspection data: {0}")]
    Inspection(String),
    #[error("the assembly contains itself: {0}")]
    Cycle(String),
    #[error("the assembly nests more than {MAX_LEVELS} levels deep")]
    TooManyLevels,
    #[error("the assembly places more than {MAX_PLACEMENTS} parts")]
    TooManyPlacements,
    #[error("the STEP XML file gives positions in `{0}`, a unit of length SolidCraft does not know")]
    UnknownUnit(String),
    #[error("the STEP XML file names no assembly and no part with a geometry file that can be placed")]
    Nothing,
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<Error> for crate::IoError {
    fn from(e: Error) -> Self {
        crate::IoError::Invalid(e.to_string())
    }
}

/// An assembly as a STEP XML file has it: plain values, in the file's own units.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Structure {
    pub schema: Schema,
    pub header: Header,
    pub parts: Vec<Part>,
    pub files: Vec<File>,
    /// The parts, by index, that are used in no other: the file's top assemblies and loose parts.
    pub tops: Vec<usize>,
}

/// The file's `Header` (4.1.6).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    pub name: Option<String>,
    pub time_stamp: Option<String>,
    pub originating_system: Option<String>,
    pub preprocessor_version: Option<String>,
}

/// A part or an assembly, once however often it is placed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    /// Its number: the `Id` of the `Part`.
    pub number: Option<String>,
    pub name: Option<String>,
    /// The `Id` of the `PartVersion`.
    pub version: Option<String>,
    /// The files, by index, its own shape is in. More than one when the model is split.
    pub geometry: Vec<usize>,
    /// The same shape another way (a simplified form, another format), each with all the files it is
    /// in. One of them can be a file of `geometry` too.
    pub alternatives: Vec<Vec<usize>>,
    /// The parts placed in it.
    pub children: Vec<Usage>,
}

impl Part {
    /// What to call it: its name, else its number.
    pub fn label(&self) -> &str {
        self.name.as_deref().or(self.number.as_deref()).unwrap_or("unnamed part")
    }
}

/// One placement of a part in an assembly.
#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    /// The part placed, by index.
    pub part: usize,
    /// The occurrence's own name (`bolt.1`).
    pub name: Option<String>,
    pub placement: Placement,
    /// Files of the part, by index, that this use puts by other numbers than `placement`: each shape
    /// of a part can have a position of its own (7.1). `None` when that one can't be read.
    pub elsewhere: Vec<(usize, Option<Placement>)>,
}

/// Where a part sits in its assembly, as the file writes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    /// The part's coordinates are the assembly's.
    Same,
    /// A `CartesianTransformation`: where the part's x, y and z axes point in the assembly, in that
    /// order, and where its origin is (7.3.1: the matrix is written axis by axis,
    /// `xx xy xz yx yy yz zx zy zz`).
    Axes { axes: [[f64; 3]; 3], origin: [f64; 3], unit: LengthUnit },
    /// Two frames that coincide: `from` in the part, `to` in the assembly (7.3.2).
    Frames { from: Frame, to: Frame },
}

/// An `AxisPlacement` in its own coordinate space (6.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub position: [f64; 3],
    /// Its z direction; (0, 0, 1) when the file gives none.
    pub axis: Option<[f64; 3]>,
    /// Its x direction; (1, 0, 0) when the file gives none.
    pub ref_direction: Option<[f64; 3]>,
    pub unit: LengthUnit,
}

/// A unit of length (4.6.1, Annex E): its name, the prefix before it, and its millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LengthUnit {
    pub name: &'static str,
    pub prefix: Option<&'static str>,
    pub mm: f64,
}

impl LengthUnit {
    pub const MILLIMETRE: Self = Self { name: "metre", prefix: Some("milli"), mm: 1.0 };

    /// The unit `name` with `prefix` before it (any case); `None` when either is not known.
    pub fn of(name: &str, prefix: Option<&str>) -> Option<Self> {
        const UNITS: &[(&str, f64)] =
            &[("metre", 1000.0), ("inch", 25.4), ("foot", 304.8), ("yard", 914.4), ("mile", 1_609_344.0), ("thou", 0.0254), ("mil", 0.0254)];
        const PREFIXES: &[(&str, f64)] = &[
            ("exa", 1e18),
            ("peta", 1e15),
            ("tera", 1e12),
            ("giga", 1e9),
            ("mega", 1e6),
            ("kilo", 1e3),
            ("hecto", 1e2),
            ("deca", 1e1),
            ("deci", 1e-1),
            ("centi", 1e-2),
            ("milli", 1e-3),
            ("micro", 1e-6),
            ("nano", 1e-9),
            ("pico", 1e-12),
            ("femto", 1e-15),
            ("atto", 1e-18),
        ];
        let name = if name.eq_ignore_ascii_case("meter") { "metre" } else { name };
        let (name, mm) = UNITS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name))?;
        let Some(prefix) = prefix else { return Some(Self { name, prefix: None, mm: *mm }) };
        let (prefix, times) = PREFIXES.iter().find(|(p, _)| p.eq_ignore_ascii_case(prefix))?;
        Some(Self { name, prefix: Some(prefix), mm: mm * times })
    }
}

/// A file a part's geometry is in (`DigitalFile`, 9.1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct File {
    /// Its path as the file writes it: relative to the XML file, with `/` or `\` between folders.
    /// Not checked in any way, and whole: a control character stays in it, and one longer than
    /// [`MAX_PATH_BYTES`], which no file is opened by, ends somewhere past that. For a message there
    /// is [`shown_path`].
    pub path: String,
    /// The format the file is said to have (`ISO 10303-242`, `ISO 14306 JT`).
    pub format: Option<String>,
}

/// What [`read`] makes of a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Read {
    pub structure: Structure,
    /// How many objects of each type the reader has no use for.
    pub skipped: BTreeMap<String, usize>,
    /// What was left out or taken for granted, a sentence each.
    pub warnings: Vec<String>,
}

/// Whether `bytes` are XML, by their start: a STEP file in its text form never starts with `<`.
pub fn is_xml(bytes: &[u8]) -> bool {
    let (text, skip) = match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => (rest, 1),
        [0xFF, 0xFE, rest @ ..] => (rest, 2),
        [0xFE, 0xFF, _, rest @ ..] => (rest, 2),
        rest => (rest, 1),
    };
    text.iter().step_by(skip).find(|b| !b.is_ascii_whitespace()) == Some(&b'<')
}

/// Read a STEP XML file's product structure.
///
/// # Errors
/// [`Error`]: another schema, XML that is broken or asks for what is not read, or an assembly that
/// can't be one.
pub fn read(bytes: &[u8]) -> Result<Read> {
    let text = decoded(bytes);
    let tree = Tree::read(&text)?;
    let mut read = Reading::new(&tree).run()?;
    if tree.has_evaluations {
        // Inspection records may be inside objects the assembly reader skips. Release its table
        // before following their references. An unsupported reading must not hide valid geometry.
        drop(tree);
        read.warnings.push(inspection::report(&text));
    }
    Ok(read)
}

/// The file's text, in the encoding its byte order mark or its XML declaration names; UTF-8 without.
fn decoded(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    let named = || {
        let start = bytes.get(..bytes.len().min(200)).unwrap_or_default();
        let declaration = String::from_utf8_lossy(start.split(|b| *b == b'>').next().unwrap_or_default()).into_owned();
        let (_, value) = declaration.strip_prefix("<?xml")?.split_once("encoding")?;
        let value = value.trim_start().strip_prefix('=')?.trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        encoding_rs::Encoding::for_label(value.get(1..)?.split(quote).next()?.as_bytes())
    };
    // A byte order mark wins over the declaration.
    named().unwrap_or(encoding_rs::UTF_8).decode(bytes).0
}

/// A string that says there is no value (4.2.1), or none at all.
fn is_unset(value: &str) -> bool {
    matches!(value.trim(), "" | "/NULL" | "/ANY" | "/UNSET")
}

/// What the file gives as a value, whole: for a path, and for all that is compared. `None` when it
/// says nothing.
fn said(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !is_unset(v))
}

/// A name or an identifier to show, cut to [`MAX_NAME`] and without control characters; `None` when
/// the file says nothing.
fn stated(value: Option<&str>) -> Option<String> {
    said(value).map(|v| v.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect())
}

/// `path` for a message: control characters are marked, and of one longer than a name the middle is
/// left out, so that the file's own name is still there.
pub fn shown_path(path: &str) -> String {
    const END: usize = MAX_NAME / 2;
    let mark = |c: char| if c.is_control() { char::REPLACEMENT_CHARACTER } else { c };
    if path.chars().nth(MAX_NAME).is_none() {
        return path.chars().map(mark).collect();
    }
    let end = path.char_indices().rev().nth(END - 1).and_then(|(at, _)| path.get(at..)).unwrap_or_default();
    path.chars().take(END).map(mark).chain(['…']).chain(end.chars().map(mark)).collect()
}

/// `1 part` or `3 parts`.
fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Things a message names: how many there are, and the first [`Named::LISTED`] by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Named {
    pub count: usize,
    pub first: Vec<String>,
}

impl Named {
    const LISTED: usize = 20;

    /// One more, called `name`.
    pub fn add(&mut self, name: impl FnOnce() -> String) {
        self.count = self.count.saturating_add(1);
        if self.first.len() < Self::LISTED {
            self.first.push(name());
        }
    }
}

impl std::fmt::Display for Named {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.first.join(", "))?;
        match self.count.saturating_sub(self.first.len()) {
            0 => Ok(()),
            more => write!(f, " and {more} more"),
        }
    }
}

/// `N` finite numbers with space or commas between them, as the file writes a vector or a matrix.
fn numbers<const N: usize>(text: &str) -> Option<[f64; N]> {
    let mut out = [0.0; N];
    let mut given = text.split(|c: char| c == ',' || c.is_whitespace()).filter(|n| !n.is_empty());
    for slot in &mut out {
        *slot = given.next()?.parse::<f64>().ok().filter(|v| v.is_finite())?;
    }
    given.next().is_none().then_some(out)
}

/// Where a use puts a part, its files still by element.
struct Position {
    placement: Placement,
    elsewhere: Vec<(usize, Option<Placement>)>,
    /// The file gives it for another shape than the part's own.
    borrowed: bool,
}

impl From<Placement> for Position {
    /// One position for every shape of the part.
    fn from(placement: Placement) -> Self {
        Self { placement, elsewhere: Vec::new(), borrowed: false }
    }
}

/// A view of a part, found in the first pass.
struct View {
    node: usize,
    version: usize,
    part: usize,
    /// The geometric model its shape is in.
    model: Option<usize>,
}

/// What the assemblies of the file place, by element.
struct Placing {
    /// For each view, the relationships that place the parts in it.
    relations: HashMap<usize, Vec<usize>>,
    /// The geometric models each view and each occurrence names.
    models: HashMap<usize, Vec<usize>>,
    /// For each view, the views placed in it, and the occurrences there with a model of their own.
    /// Also those whose use is left out.
    within: HashMap<usize, HashSet<usize>>,
}

/// What comes into one assembly with its parts, however deep in it, and is no piece of its own shape.
/// Another view that has the same geometric model keeps it.
#[derive(Default)]
struct Inside {
    /// The geometric models of the parts.
    models: HashSet<usize>,
    /// The relationships that place them.
    relations: HashSet<usize>,
}

struct Reading<'a> {
    tree: &'a Tree,
    by_uid: HashMap<&'a str, usize>,
    /// The unit positions are in where their coordinate space names none.
    default_unit: Option<LengthUnit>,
    /// The unit of each coordinate space looked at so far.
    units: HashMap<usize, Option<LengthUnit>>,
    /// Positions read as millimetres because the file names no unit for them.
    unitless: usize,
    /// Axis placements whose reference direction has no length.
    no_direction: usize,
    /// Files put elsewhere than their part, counted for every use.
    elsewhere: usize,
    skipped: BTreeMap<String, usize>,
    warnings: Vec<String>,
}

impl<'a> Reading<'a> {
    fn new(tree: &'a Tree) -> Self {
        let mut by_uid = HashMap::new();
        for node in tree.all() {
            if let Some(uid) = tree.uid(node) {
                by_uid.entry(uid).or_insert(node);
            }
        }
        Self {
            tree,
            by_uid,
            default_unit: None,
            units: HashMap::new(),
            unitless: 0,
            no_direction: 0,
            elsewhere: 0,
            skipped: tree.passed.clone(),
            warnings: Vec::new(),
        }
    }

    fn run(self) -> Result<Read> {
        let tree = self.tree;
        let read = self.assembly();
        // Any search the tree broke off has given up part of the file, up to the last name and path.
        if tree.is_exhausted() { Err(Error::TooManyElements) } else { read }
    }

    fn assembly(mut self) -> Result<Read> {
        let tree = self.tree;
        let objects: Vec<usize> = tree.each(0, "DataContainer").flat_map(|c| tree.children(c)).collect();
        for context in objects.iter().filter(|o| tree.name(**o) == "ExchangeContext") {
            if let Some(unit) = tree.child(*context, "DefaultUnit").and_then(|u| self.referred(u)) {
                self.default_unit = self.default_unit.or(self.length_unit(unit)?);
            }
        }
        for shape in objects.iter().flat_map(|o| tree.each(*o, "Representations")).flat_map(|r| tree.each(r, "Representation")) {
            if !is_geometric_model(self.kind(shape)) {
                self.skip(self.kind(shape));
            }
        }
        let views = self.views(&objects);
        let placing = self.placing(&views);
        let (usages, used) = self.usages(&views, &placing)?;
        let placed = nesting(&usages, |view| self.label(views.get(view)))?;
        let shapes = self.shapes(&views, &placing)?;
        let tops = self.tops(&views, &usages, &used, &shapes);
        if tops.iter().filter_map(|t| placed.get(*t)).fold(0usize, |sum, n| sum.saturating_add(*n)) > MAX_PLACEMENTS {
            return Err(Error::TooManyPlacements);
        }
        if tops.is_empty() {
            return Err(Error::Nothing);
        }
        self.say_what_is_left_out(&views, &shapes, &placing);
        self.say_what_was_assumed();
        let structure = self.structure(&views, &usages, &shapes, &tops);
        Ok(Read { structure, skipped: self.skipped, warnings: self.warnings })
    }

    /// Tell of the geometry that is in no shape read, each thing once.
    fn say_what_is_left_out(&mut self, views: &[View], shapes: &[Shape], placing: &Placing) {
        let tree = self.tree;
        let (mut moved, mut without, mut reshaped, mut loose) = (Named::default(), Named::default(), Named::default(), Named::default());
        // The part the relationships are told of: a piece is missing in each part that has it, and is
        // told once for all the views of one.
        let (mut part, mut relations): (Option<usize>, HashSet<usize>) = Default::default();
        // The files that are read or that a message names.
        let mut told: HashSet<usize> = HashSet::new();
        for (view, shape) in views.iter().zip(shapes) {
            let files: HashSet<usize> = shape.geometry.iter().chain(shape.alternatives.iter().flatten()).copied().collect();
            told.extend(&files);
            let inside = self.inside(view.node, placing);
            let models = self.models_of(&self.models_named(view.node), &inside);
            // A model without its file is none when a document names the file.
            if models.missing && (!models.files.is_empty() || shape.geometry.is_empty()) {
                without.add(|| format!("`{}`", self.label(Some(view))));
            }
            if part.replace(view.part) != Some(view.part) {
                relations = HashSet::new();
            }
            for (relation, related) in models.apart.iter().copied() {
                if !relations.insert(relation) {
                    continue;
                }
                let files = self.files_of(&[related], &inside);
                moved.add(|| {
                    let named = files.first().map(|f| shown_path(&self.file(*f).path)).or_else(|| self.id(self.referred(related)?));
                    format!("`{}` of `{}`", named.unwrap_or_else(|| "unnamed model".into()), self.label(Some(view)))
                });
                told.extend(files);
            }
            // A flexible part has another shape in each use (7.8.2).
            let apart: HashSet<usize> = models.apart.iter().map(|(relation, _)| *relation).collect();
            for occurrence in tree.each(view.node, "Occurrence") {
                let own = self.models_of(&self.models_named(occurrence), &inside);
                let pieces: Vec<usize> = own.apart.iter().filter(|(relation, _)| !apart.contains(relation)).map(|(_, related)| *related).collect();
                if own.missing || !pieces.is_empty() || own.files.iter().any(|f| !files.contains(f)) {
                    reshaped.add(|| format!("`{}`", self.id(occurrence).unwrap_or_else(|| "unnamed occurrence".into())));
                    told.extend(own.files);
                    told.extend(self.files_of(&pieces, &inside));
                }
            }
        }
        for model in tree.all().filter(|n| tree.name(*n) == "Representation" && is_geometric_model(self.kind(*n))) {
            if let Some(file) = self.file_of(model).filter(|f| told.insert(*f)) {
                loose.add(|| format!("`{}`", shown_path(&self.file(file).path)));
            }
        }
        if moved.count > 0 {
            let models = counted(
                moved.count,
                "model in the shape of a part was left out because it has a position of its own there or is mirrored",
                "models in the shapes of parts were left out because they have a position of their own there or are mirrored",
            );
            self.warnings.push(format!("{models}: {moved}"));
        }
        if without.count > 0 {
            let parts = counted(without.count, "part names", "parts name");
            self.warnings.push(format!("{parts} a geometric model or a file that is not in the STEP XML file: {without}"));
        }
        if reshaped.count > 0 {
            let occurrences = counted(reshaped.count, "occurrence has", "occurrences have");
            self.warnings.push(format!("{occurrences} a shape for that use only, which is not read: the shape of the part is used: {reshaped}"));
        }
        if loose.count > 0 {
            let files = counted(loose.count, "file of a geometric model is", "files of geometric models are");
            self.warnings.push(format!("{files} in the shape of no part: not read: {loose}"));
        }
    }

    fn say_what_was_assumed(&mut self) {
        if self.unitless > 0 {
            let positions = counted(self.unitless, "position", "positions");
            self.warnings.push(format!("the file names no unit of length for {positions}: read as millimetres"));
        }
        if self.no_direction > 0 {
            let frames = counted(self.no_direction, "axis placement gives", "axis placements give");
            self.warnings.push(format!("{frames} a reference direction of no length: read as if none was given"));
        }
    }

    /// One more object of type `kind` the reader has no use for.
    fn skip(&mut self, kind: &str) {
        tree::count(&mut self.skipped, kind);
    }

    /// The element `node` refers to.
    fn referred(&self, node: usize) -> Option<usize> {
        self.by_uid.get(self.tree.uid_ref(node)?).copied()
    }

    /// The object at `node`: the one it refers to, or the element itself when it is written there.
    fn object(&self, node: usize) -> Option<usize> {
        if self.tree.uid_ref(node).is_some() { self.referred(node) } else { Some(node) }
    }

    /// The type of an object: what `xsi:type` says, else the element's name.
    fn kind(&self, node: usize) -> &'a str {
        self.tree.kind(node).unwrap_or_else(|| self.tree.name(node))
    }

    /// An identifier (4.6.6): the value of `<Id id="…"/>`, or that of one `Identifier` in it. Of
    /// several, the one for exchange, then the one that identifies the object, then the first.
    fn id(&self, node: usize) -> Option<String> {
        stated(self.whole_id(node))
    }

    /// [`Self::id`] as the file has it.
    fn whole_id(&self, node: usize) -> Option<&'a str> {
        self.identifier(self.tree.child(node, "Id")?)
    }

    /// The identifier written in `holder` (an `Id`, the `Source` of a file), as the file has it.
    fn identifier(&self, holder: usize) -> Option<&'a str> {
        let tree = self.tree;
        if let Some(own) = said(tree.id(holder)) {
            return Some(own);
        }
        let role = |i: usize| match self.role(i) {
            Some(role) if role.eq_ignore_ascii_case("exchange identification information") => 0,
            Some(role) if role.eq_ignore_ascii_case("identification information") => 1,
            _ => 2,
        };
        let given = self.identifiers(holder).filter(|i| said(tree.id(*i)).is_some());
        given.min_by_key(|i| role(*i)).and_then(|i| said(tree.id(i))).or_else(|| said(tree.text(tree.child(holder, "IdentifierString")?)))
    }

    fn identifiers(&self, holder: usize) -> impl Iterator<Item = usize> + '_ {
        self.tree.each(self.tree.child(holder, "IdentifierSet").unwrap_or(holder), "Identifier")
    }

    /// The role of an `Identifier`: the first identifier of the class it refers to. That one can
    /// have a role of its own, which is not asked for: a file can lead from role to role in a circle.
    fn role(&self, identifier: usize) -> Option<&'a str> {
        let tree = self.tree;
        let class = self.by_uid.get(tree.role(identifier)?)?;
        let id = tree.child(*class, "Id")?;
        let given = said(tree.id(id)).or_else(|| self.identifiers(id).find_map(|i| said(tree.id(i))));
        given.or_else(|| said(tree.text(tree.child(id, "IdentifierString")?)))
    }

    /// The text of a `Name` (4.6.7): the plain one, or the first of those given by language.
    fn name(&self, node: usize) -> Option<String> {
        let tree = self.tree;
        let name = tree.child(node, "Name")?;
        let holder = tree.child(name, "Descriptor").and_then(|d| tree.child(d, "Text")).unwrap_or(name);
        let text = tree.child(holder, "CharacterString").into_iter().chain(tree.each(holder, "LocalizedString"));
        text.filter_map(|t| stated(tree.text(t))).next()
    }

    /// The class an element names: the words in it, or the identifier of the `Class` it refers to. It
    /// is there to be compared, so as the file has it.
    fn class(&self, node: usize) -> Option<&'a str> {
        let tree = self.tree;
        let words = ["ClassString", "ProxyString"].iter().find_map(|name| tree.child(node, name)).and_then(|c| said(tree.text(c)));
        words.or_else(|| self.whole_id(self.referred(tree.child(node, "Class")?)?))
    }

    /// Whether one of the classifications of `node` is `class` (4.6.5).
    fn classified(&self, node: usize, class: &str) -> bool {
        let tree = self.tree;
        tree.each(node, "ClassifiedAs")
            .flat_map(|c| tree.each(c, "Classification"))
            .filter_map(|c| self.object(c))
            .filter_map(|c| tree.child(c, "Class").and_then(|named| self.class(named)))
            .any(|c| c.eq_ignore_ascii_case(class))
    }

    /// What to call the part of a view in a message.
    fn label(&self, view: Option<&View>) -> String {
        view.and_then(|v| self.name(v.part).or_else(|| self.id(v.part))).unwrap_or_else(|| "unnamed part".into())
    }

    /// The unit of length `node` (a `Unit`) is; `None` for a unit of something else.
    fn length_unit(&self, node: usize) -> Result<Option<LengthUnit>> {
        let tree = self.tree;
        let word = |name: &str| tree.child(node, name).and_then(|c| self.class(c));
        if tree.name(node) != "Unit" || word("Quantity").is_some_and(|q| !q.eq_ignore_ascii_case("length")) {
            return Ok(None);
        }
        let (name, prefix) = (word("Name").unwrap_or_default(), word("Prefix"));
        let shown = |word| stated(word).unwrap_or_default();
        LengthUnit::of(name, prefix).map(Some).ok_or_else(|| Error::UnknownUnit(shown(prefix) + &shown(Some(name))))
    }

    /// The unit of length of the coordinate space around `node`, else the file's default (7.3.1).
    fn unit_around(&mut self, node: Option<usize>) -> Result<Option<LengthUnit>> {
        let tree = self.tree;
        let Some(space) = node.and_then(|n| tree.around(n, "RepresentationContext")) else { return Ok(self.default_unit) };
        if let Some(known) = self.units.get(&space) {
            return Ok(*known);
        }
        let mut unit = None;
        for given in tree.each(space, "Units").flat_map(|units| tree.each(units, "Unit")).filter_map(|u| self.object(u)) {
            unit = self.length_unit(given)?;
            if unit.is_some() {
                break;
            }
        }
        let unit = unit.or(self.default_unit);
        self.units.insert(space, unit);
        Ok(unit)
    }

    /// The views of the file's parts, in the order of the file.
    fn views(&mut self, objects: &[usize]) -> Vec<View> {
        let tree = self.tree;
        let mut views = Vec::new();
        for part in objects.iter().copied().filter(|o| tree.name(*o) == "Part") {
            for version in tree.each(part, "Versions").flat_map(|v| tree.each(v, "PartVersion")) {
                for node in tree.each(version, "Views").flat_map(|v| tree.each(v, "PartView")) {
                    let model = tree.child(node, "DefiningGeometry").and_then(|g| self.referred(g));
                    views.push(View { node, version, part, model });
                }
            }
        }
        views
    }

    /// The parts placed in each view, by the index of their view; and every view that is used in
    /// an assembly, also where that use is left out.
    fn usages(&mut self, views: &[View], placing: &Placing) -> Result<(Vec<Vec<Usage>>, HashSet<usize>)> {
        let tree = self.tree;
        let view_of: HashMap<usize, usize> = views.iter().enumerate().map(|(i, v)| (v.node, i)).collect();
        let (mut lost, mut special, mut unplaced) = (0, 0, 0);
        let (mut refused, mut borrowed) = (Named::default(), Named::default());
        let mut out = Vec::with_capacity(views.len());
        let (mut placed, mut used) = (HashSet::new(), HashSet::new());
        for view in views {
            let mut children = Vec::new();
            for usage in tree.each(view.node, "ViewOccurrenceRelationship") {
                let occurrence = tree.child(usage, "Related").and_then(|r| self.referred(r)).filter(|o| tree.name(*o) == "Occurrence");
                let child = occurrence.and_then(|o| tree.around(o, "PartView")).and_then(|v| view_of.get(&v).copied());
                used.extend(child);
                if self.kind(usage) != "NextAssemblyOccurrenceUsage" {
                    self.skip(self.kind(usage));
                    continue;
                }
                let Some(occurrence) = occurrence else {
                    lost += 1;
                    continue;
                };
                placed.insert(occurrence);
                // Another part that may take the place of one that is placed too (7.5.3).
                if self.classified(usage, "alternative") {
                    self.skip("alternative NextAssemblyOccurrenceUsage");
                    continue;
                }
                match self.kind(occurrence) {
                    "SingleOccurrence" | "Occurrence" => {}
                    // A place of its own for a part deep in a subassembly (7.2): the part is shown
                    // where the subassembly has it.
                    "SpecifiedOccurrence" => {
                        special += 1;
                        continue;
                    }
                    other => {
                        self.skip(other);
                        continue;
                    }
                }
                let Some(child) = child else {
                    lost += 1;
                    continue;
                };
                let name = self.id(occurrence);
                let position = match tree.child(usage, "Placement") {
                    Some(given) => self.position(given, view, views.get(child), placing)?,
                    None => {
                        unplaced += 1;
                        Some(Placement::Same.into())
                    }
                };
                let called = || format!("`{}` of `{}`", name.clone().unwrap_or_else(|| self.label(views.get(child))), self.label(Some(view)));
                let Some(Position { placement, elsewhere, borrowed: of_another }) = position else {
                    refused.add(called);
                    continue;
                };
                if of_another {
                    borrowed.add(called);
                }
                children.push(Usage { part: child, name, placement, elsewhere });
            }
            out.push(children);
        }
        let free = tree.all().filter(|n| tree.name(*n) == "Occurrence" && !placed.contains(n) && self.kind(*n) != "SpecifiedOccurrence").count();
        if refused.count > 0 {
            let parts = counted(refused.count, "part was", "parts were");
            self.warnings.push(format!("{parts} left out because the position can't be read or is not a rigid one: {refused}"));
        }
        if borrowed.count > 0 {
            let parts = counted(borrowed.count, "part was", "parts were");
            self.warnings.push(format!("{parts} placed by the position given for another shape, because its own shape has none: {borrowed}"));
        }
        if lost > 0 {
            let placements = counted(lost, "placement names a part", "placements name parts");
            self.warnings.push(format!("{placements} the file does not contain: left out"));
        }
        if special > 0 {
            let positions = counted(special, "position", "positions");
            self.warnings.push(format!("{positions} given for one use of a subassembly only: the parts are where the subassembly has them"));
        }
        if unplaced > 0 {
            let placements = counted(unplaced, "placement has", "placements have");
            self.warnings.push(format!("{placements} no position: put at the origin of the assembly"));
        }
        if free > 0 {
            let occurrences = counted(free, "occurrence is placed", "occurrences are placed");
            self.warnings.push(format!("{occurrences} in no assembly: left out"));
        }
        Ok((out, used))
    }

    /// Where a `Placement` puts `child` in the assembly `view`; `None` when it can't be read, or is
    /// scaled or mirrored, which a placement must not be (7.3, 7.7).
    fn position(&mut self, given: usize, view: &View, child: Option<&View>, placing: &Placing) -> Result<Option<Position>> {
        let tree = self.tree;
        if let Some(matrix) = tree.child(given, "CartesianTransformation").and_then(|t| self.object(t)) {
            // It holds for every shape of the part (7.1).
            let unit = self.unit_around(view.model)?;
            return Ok(self.axes(matrix, unit).map(Position::from));
        }
        // One for each shape of the part, with the shape it is for: that of its own shape, else the
        // first.
        let own = child.and_then(|c| c.model);
        let relations: Vec<(usize, Option<usize>)> = ["RepresentationRelationship", "GeometricRepresentationRelationship"]
            .iter()
            .flat_map(|name| tree.each(given, name))
            .filter_map(|r| self.object(r))
            .map(|r| (r, tree.child(r, "Related")))
            .collect();
        let of_own = relations.iter().position(|(_, shape)| own.is_some() && shape.and_then(|s| self.referred(s)) == own);
        let chosen = of_own.unwrap_or(0);
        let Some((relation, shape)) = relations.get(chosen).copied() else { return Ok(None) };
        let Some(placement) = self.relation(relation)? else { return Ok(None) };
        let mut elsewhere = Vec::new();
        if relations.len() > 1 {
            let inside = child.map(|c| self.inside(c.node, placing)).unwrap_or_default();
            let here: HashSet<usize> = self.files_of(shape.as_slice(), &inside).into_iter().collect();
            for (_, (relation, shape)) in relations.iter().enumerate().filter(|(at, _)| *at != chosen) {
                // An unknown unit does not refuse the file here: this shape may not be needed.
                let other = self.relation(*relation).unwrap_or_default();
                if other == Some(placement) {
                    continue;
                }
                let files = self.files_of(shape.as_slice(), &inside);
                elsewhere.extend(files.into_iter().filter(|f| !here.contains(f)).map(|f| (f, other)));
                if self.elsewhere.saturating_add(elsewhere.len()) > MAX_FILES_NAMED {
                    return Err(Error::TooManyElements);
                }
            }
            self.elsewhere += elsewhere.len();
        }
        let borrowed = of_own.is_none() && (own.is_some() || !elsewhere.is_empty());
        Ok(Some(Position { placement, elsewhere, borrowed }))
    }

    /// Where the relationship `relation` of two geometric models puts the one it relates (7.3.2).
    fn relation(&mut self, relation: usize) -> Result<Option<Placement>> {
        let tree = self.tree;
        if self.classified(relation, "mirroring") {
            return Ok(None);
        }
        Ok(match self.kind(relation) {
            "GeometricRepresentationRelationshipWithSameCoordinateSpace" => Some(Placement::Same),
            "GeometricRepresentationRelationshipWithCartesianTransformation" => {
                let unit = self.unit_around(Some(relation))?;
                tree.child(relation, "Transformation").and_then(|t| self.object(t)).and_then(|t| self.axes(t, unit))
            }
            "GeometricRepresentationRelationshipWithPlacementTransformation" => {
                let from = self.frame(tree.child(relation, "Origin"))?;
                let to = self.frame(tree.child(relation, "Target"))?;
                from.zip(to).map(|(from, to)| Placement::Frames { from, to })
            }
            _ => None,
        })
    }

    /// The numbers of a `CartesianTransformation` (7.3.1).
    fn axes(&mut self, node: usize, unit: Option<LengthUnit>) -> Option<Placement> {
        let tree = self.tree;
        let text = |name: &str| tree.child(node, name).and_then(|n| tree.text(n));
        let [scale] = text("Scale").map_or(Some([1.0]), numbers)?;
        if (scale - 1.0).abs() > 1e-9 {
            return None;
        }
        let [xx, xy, xz, yx, yy, yz, zx, zy, zz] = numbers(text("RotationMatrix")?)?;
        let origin = numbers(text("TranslationVector")?)?;
        let unit = self.unit_of(origin, unit);
        Some(Placement::Axes { axes: [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]], origin, unit })
    }

    /// The `AxisPlacement` that `given` refers to.
    fn frame(&mut self, given: Option<usize>) -> Result<Option<Frame>> {
        let tree = self.tree;
        let Some(node) = given.and_then(|g| self.object(g)).filter(|n| self.kind(*n) == "AxisPlacement") else { return Ok(None) };
        let unit = self.unit_around(Some(node))?;
        let Some(position) = tree.child(node, "Position").and_then(|p| tree.text(p)).and_then(numbers) else { return Ok(None) };
        let mut directions = [None; 2];
        for (slot, name) in directions.iter_mut().zip(["Axis", "RefDirection"]) {
            let Some(text) = tree.child(node, name).and_then(|d| tree.text(d)) else { continue };
            let Some(direction) = numbers::<3>(text) else { return Ok(None) };
            if direction.iter().all(|c| *c == 0.0) {
                self.no_direction += 1;
            } else {
                *slot = Some(direction);
            }
        }
        let [axis, ref_direction] = directions;
        Ok(Some(Frame { position, axis, ref_direction, unit: self.unit_of(position, unit) }))
    }

    /// `unit`, or millimetres where the file names none; counted when `position` depends on it.
    fn unit_of(&mut self, position: [f64; 3], unit: Option<LengthUnit>) -> LengthUnit {
        if unit.is_none() && position.iter().any(|c| *c != 0.0) {
            self.unitless += 1;
        }
        unit.unwrap_or(LengthUnit::MILLIMETRE)
    }

    /// The files of each view's shape.
    fn shapes(&mut self, views: &[View], placing: &Placing) -> Result<Vec<Shape>> {
        let tree = self.tree;
        let mut out = Vec::with_capacity(views.len());
        let mut named = 0usize;
        let mut count = |files: &[usize]| {
            named += files.len();
            if named > MAX_FILES_NAMED { Err(Error::TooManyElements) } else { Ok(()) }
        };
        for view in views {
            let inside = self.inside(view.node, placing);
            let defining: Vec<usize> = tree.each(view.node, "DefiningGeometry").collect();
            let mut geometry = distinct(self.files_of(&defining, &inside));
            // Each other model is a whole shape, with all the files it is split into.
            let mut alternatives = Vec::new();
            for model in tree.each(view.node, "AuxiliaryGeometry").flat_map(|a| tree.each(a, "GeometricModel")) {
                let files = distinct(self.files_of(&[model], &inside));
                count(&files)?;
                alternatives.push(files);
            }
            let of_models: HashSet<usize> = geometry.iter().chain(alternatives.iter().flatten()).copied().collect();
            // A document with nothing but files of the models is no other shape: it can be the document
            // of one half of a split model (11.2).
            let mut documents = self.documents(view);
            documents.iter_mut().for_each(|definitions| definitions.retain(|files| files.iter().any(|f| !of_models.contains(f))));
            documents.retain(|definitions| !definitions.is_empty());
            let one = documents.len() == 1;
            let mut definitions = documents.into_iter().flatten();
            if geometry.is_empty() {
                // Without a geometric model, the documents a part must conform to hold its shape (11.1).
                // The definitions of one document are the same shape each; of several documents the file
                // does not say whether they hold a piece of the shape or all of it.
                let own: Vec<usize> = if one { definitions.next().unwrap_or_default() } else { definitions.by_ref().flatten().collect() };
                geometry = distinct(own.into_iter().filter(|f| !of_models.contains(f)).collect());
            }
            for files in definitions {
                let files = distinct(files);
                count(&files)?;
                alternatives.push(files);
            }
            count(&geometry)?;
            let own: HashSet<usize> = geometry.iter().copied().collect();
            alternatives.retain(|files| files.iter().any(|f| !own.contains(f)));
            out.push(Shape { geometry, alternatives });
        }
        Ok(out)
    }

    /// What names the geometric models of `node` (a view or an occurrence): its own, then the others.
    fn models_named(&self, node: usize) -> Vec<usize> {
        let tree = self.tree;
        let others = tree.each(node, "AuxiliaryGeometry").flat_map(|a| tree.each(a, "GeometricModel"));
        tree.each(node, "DefiningGeometry").chain(others).collect()
    }

    /// What the assemblies of the file place.
    fn placing(&self, views: &[View]) -> Placing {
        let tree = self.tree;
        let mut models = HashMap::new();
        for node in tree.all().filter(|n| matches!(tree.name(*n), "PartView" | "Occurrence")) {
            let named: Vec<usize> = self.models_named(node).into_iter().filter_map(|m| self.referred(m)).collect();
            if !named.is_empty() {
                models.insert(node, named);
            }
        }
        let (mut within, mut relations) = (HashMap::new(), HashMap::new());
        for view in views {
            let (mut placed, mut placed_by) = (HashSet::new(), Vec::new());
            for usage in tree.each(view.node, "ViewOccurrenceRelationship") {
                let occurrence = tree.child(usage, "Related").and_then(|r| self.referred(r)).filter(|o| tree.name(*o) == "Occurrence");
                placed.extend(occurrence.and_then(|o| tree.around(o, "PartView")));
                placed.extend(occurrence.filter(|o| models.contains_key(o)));
                placed_by.extend(tree.each(usage, "Placement").flat_map(|p| tree.children(p)).filter_map(|r| self.referred(r)));
            }
            if !placed.is_empty() {
                within.insert(view.node, placed);
            }
            if !placed_by.is_empty() {
                relations.insert(view.node, placed_by);
            }
        }
        Placing { relations, models, within }
    }

    /// What comes into the assembly `view` with its parts.
    fn inside(&self, view: usize, placing: &Placing) -> Inside {
        let mut out = Inside::default();
        let (mut open, mut seen) = (vec![view], HashSet::from([view]));
        while let Some(at) = open.pop() {
            out.relations.extend(placing.relations.get(&at).into_iter().flatten().take_while(|_| self.tree.step()));
            for placed in placing.within.get(&at).into_iter().flatten().take_while(|_| self.tree.step()) {
                if seen.insert(*placed) {
                    out.models.extend(placing.models.get(placed).into_iter().flatten().take_while(|_| self.tree.step()));
                    open.push(*placed);
                }
            }
        }
        out
    }

    /// The file a geometric model is in.
    fn file_of(&self, model: usize) -> Option<usize> {
        self.tree.child(model, "ExternalFile").and_then(|f| self.object(f)).filter(|f| self.tree.name(*f) == "File")
    }

    fn files_of(&self, given: &[usize], inside: &Inside) -> Vec<usize> {
        self.models_of(given, inside).files
    }

    /// The files the geometric models `given` refers to are in: each model's own file, and those of
    /// the models it is made of in the same place (geometry of an assembly, 11.1; a split model).
    /// With them, what these models name that is not among the files. The model of an assembly can
    /// refer to those of the parts `inside` it ([`Self::inside`]): these are not looked at, for the
    /// parts bring in their files themselves.
    fn models_of(&self, given: &[usize], inside: &Inside) -> Models {
        let tree = self.tree;
        let mut out = Models { missing: given.iter().any(|g| self.referred(*g).is_none()), ..Default::default() };
        let mut open: Vec<usize> = given.iter().rev().filter_map(|g| self.referred(*g)).filter(|m| !inside.models.contains(m)).collect();
        let mut seen = HashSet::new();
        while let Some(model) = open.pop() {
            if !seen.insert(model) {
                continue;
            }
            let file = self.file_of(model);
            out.missing |= file.is_none() && self.kind(model).starts_with("External");
            out.files.extend(file);
            let mut parts = Vec::new();
            for relation in tree.each(model, "RepresentationRelationship").filter(|r| !inside.relations.contains(r)) {
                let Some((related, of)) = tree.child(relation, "Related").and_then(|r| Some((r, self.referred(r)?))) else {
                    out.missing = true;
                    continue;
                };
                if inside.models.contains(&of) {
                    continue;
                }
                let same = matches!(
                    self.kind(relation),
                    "GeometricRepresentationRelationshipWithSameCoordinateSpace" | "GeneralGeometricRepresentationRelationship"
                );
                if same && !self.classified(relation, "mirroring") {
                    parts.push(of);
                } else if is_geometric_model(self.kind(of)) {
                    out.apart.push((relation, related));
                }
            }
            open.extend(parts.into_iter().rev());
        }
        out
    }

    /// The files of each document a view must conform to (11.1, 11.2), together those of one
    /// `DocumentDefinition`: a model split into files has them in one, and alternatives in one document
    /// have one each. Of a document given as a whole, those of the newest version with any.
    fn documents(&mut self, view: &View) -> Vec<Vec<Vec<usize>>> {
        let tree = self.tree;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for assignment in tree.each(view.node, "DocumentAssignment") {
            let mandatory = tree.child(assignment, "Role").and_then(|r| self.class(r)).is_none_or(|r| r.eq_ignore_ascii_case("mandatory"));
            let document = tree.child(assignment, "AssignedDocument").and_then(|d| self.referred(d));
            let Some(document) = document.filter(|_| mandatory) else {
                self.skip(self.kind(assignment));
                continue;
            };
            // A second assignment to the same document would turn its alternative shapes into pieces of one shape.
            if seen.contains(&document) {
                continue;
            }
            let definitions = |v: usize| tree.each(v, "Views").flat_map(|w| tree.each(w, "DocumentDefinition")).collect::<Vec<_>>();
            out.push(match tree.name(document) {
                "File" | "DocumentDefinition" => self.models(vec![document]),
                "DocumentVersion" => self.models(definitions(document)),
                "Document" => {
                    let versions: Vec<usize> = tree.each(document, "Versions").flat_map(|v| tree.each(v, "DocumentVersion")).collect();
                    let mut newest = Vec::new();
                    for given in versions.into_iter().rev().map(definitions).filter(|d| !d.is_empty()) {
                        if newest.is_empty() {
                            newest = self.models(given);
                        } else {
                            self.skip("DocumentVersion");
                        }
                    }
                    newest
                }
                _ => {
                    self.skip(self.kind(assignment));
                    continue;
                }
            });
            seen.insert(document);
        }
        out
    }

    /// The files of each of `definitions` (one can be a file itself), without those that are no model
    /// (a drawing, a manual) and the definitions that have no other.
    fn models(&mut self, definitions: Vec<usize>) -> Vec<Vec<usize>> {
        const NO_MODEL: &[&str] =
            &["catalogue", "manual", "specification", "NC data", "FE data", "sample data", "process plan", "check plan", "drawing"];
        let tree = self.tree;
        let mut out = Vec::new();
        for definition in definitions {
            let mut files: Vec<usize> = Some(definition).filter(|d| tree.name(*d) == "File").into_iter().collect();
            for listed in tree.each(definition, "Files").flat_map(|f| tree.each(f, "DigitalFile")) {
                match self.object(listed).filter(|f| tree.name(*f) == "File") {
                    Some(file) => files.push(file),
                    None => self.skip("DigitalFile"),
                }
            }
            files.retain(|file| {
                let kind = tree.child(*file, "FileType").and_then(|t| self.class(t)).unwrap_or_default();
                let model = !NO_MODEL.iter().any(|n| n.eq_ignore_ascii_case(kind));
                if !model {
                    tree::count(&mut self.skipped, &format!("DigitalFile of type {kind}"));
                }
                model
            });
            if !files.is_empty() {
                out.push(files);
            }
        }
        out
    }

    /// The views that stand at the top, by index: one for each part used nowhere, the newest version
    /// with something in it, and of its views the one of mechanical design (5.1.6). A part whose use
    /// was left out is not one of them: it belongs in an assembly, not at the file's origin.
    fn tops(&mut self, views: &[View], usages: &[Vec<Usage>], used: &HashSet<usize>, shapes: &[Shape]) -> Vec<usize> {
        let tree = self.tree;
        let has_content = |i: usize| usages.get(i).is_some_and(|u| !u.is_empty()) || shapes.get(i).is_some_and(|s| !s.is_empty());
        let mechanical = |v: &View| {
            let context = tree.child(v.node, "InitialContext").and_then(|c| self.referred(c));
            let domain = context.and_then(|c| tree.child(c, "ApplicationDomain")).and_then(|d| self.class(d));
            domain.is_some_and(|d| d.eq_ignore_ascii_case("mechanical design"))
        };
        let (mut tops, mut more, mut bare) = (Vec::new(), 0, 0);
        let mut first = 0;
        for part in views.chunk_by(|a, b| a.part == b.part) {
            let own = first..first + part.len();
            first = own.end;
            let free = own.clone().filter(|i| !used.contains(i)).count();
            if free < part.len() {
                more += free;
                continue;
            }
            let filled: Vec<(usize, &View)> = own.zip(part).filter(|(i, _)| has_content(*i)).collect();
            let Some((_, newest)) = filled.last() else {
                bare += 1;
                continue;
            };
            let of_newest = || filled.iter().filter(|(_, v)| v.version == newest.version);
            tops.extend(of_newest().find(|(_, v)| mechanical(v)).or_else(|| of_newest().next()).map(|(i, _)| *i));
            more += free - 1;
        }
        if more > 0 {
            self.warnings.push(format!("{} of parts not read", counted(more, "more version or view", "more versions or views")));
        }
        if bare > 0 {
            let parts = counted(bare, "part has", "parts have");
            self.warnings.push(format!("{parts} no geometry and no place in an assembly: left out"));
        }
        tops
    }

    /// The parts under `tops`, with the files they name.
    fn structure(&self, views: &[View], usages: &[Vec<Usage>], shapes: &[Shape], tops: &[usize]) -> Structure {
        let tree = self.tree;
        let header = tree.child(0, "Header");
        let line = |name: &str| header.and_then(|h| tree.child(h, name)).and_then(|n| stated(tree.text(n)));
        let mut out = Structure {
            schema: tree.schema,
            header: Header {
                name: line("Name"),
                time_stamp: line("TimeStamp"),
                originating_system: line("OriginatingSystem"),
                preprocessor_version: line("PreprocessorVersion"),
            },
            ..Default::default()
        };
        // Views in the order they are reached, and where each went.
        let mut order: Vec<usize> = Vec::new();
        let mut index: HashMap<usize, usize> = HashMap::new();
        let mut reach = |view: usize, order: &mut Vec<usize>| {
            *index.entry(view).or_insert_with(|| {
                order.push(view);
                order.len() - 1
            })
        };
        out.tops = tops.iter().map(|t| reach(*t, &mut order)).collect();
        let mut file_of: HashMap<usize, usize> = HashMap::new();
        let mut listed = |node: usize, files: &mut Vec<File>| {
            *file_of.entry(node).or_insert_with(|| {
                files.push(self.file(node));
                files.len() - 1
            })
        };
        let mut next = 0;
        while let Some(at) = order.get(next).copied() {
            next += 1;
            let mut part = Part::default();
            if let Some(view) = views.get(at) {
                part.number = self.id(view.part);
                part.name = self.name(view.part);
                part.version = self.id(view.version);
            }
            for usage in usages.get(at).into_iter().flatten() {
                let elsewhere = usage.elsewhere.iter().map(|(file, at)| (listed(*file, &mut out.files), *at)).collect();
                part.children.push(Usage { part: reach(usage.part, &mut order), name: usage.name.clone(), placement: usage.placement, elsewhere });
            }
            if let Some(shape) = shapes.get(at) {
                part.geometry = shape.geometry.iter().map(|file| listed(*file, &mut out.files)).collect();
                part.alternatives = shape.alternatives.iter().map(|files| files.iter().map(|file| listed(*file, &mut out.files)).collect()).collect();
            }
            out.parts.push(part);
        }
        out
    }

    /// Where a `DigitalFile` is (9.1): its first location's folder and name, else its identifier. These
    /// make a path, and one that is cut or put right can be that of another file.
    fn file(&self, node: usize) -> File {
        let tree = self.tree;
        let format = tree.child(node, "FileFormat").and_then(|f| self.object(f)).and_then(|f| tree.child(f, "DataFormat"));
        let format = format.and_then(|f| stated(self.class(f)));
        let item = tree.child(node, "Locations").and_then(|l| tree.child(l, "ExternalItem")).and_then(|i| self.object(i));
        let mut folder = item.and_then(|i| tree.child(i, "Source")).and_then(|s| self.identifier(s));
        let mut name = item.and_then(|i| self.whole_id(i));
        if item.is_none()
            && let Some(location) = tree.child(node, "FileLocations").and_then(|l| tree.child(l, "FileLocationIdentification"))
        {
            let line = |name: &str| tree.child(location, name).and_then(|n| said(tree.text(n)));
            (folder, name) = (line("SourceId"), line("ExternalId"));
            if name.is_none() && folder.is_some() {
                // Then the source is the whole path.
                (folder, name) = (None, folder);
            }
        }
        let path = joined(folder.unwrap_or("."), name.or_else(|| self.whole_id(node)).unwrap_or_default());
        // A long path that is written once can be that of any number of files.
        if tree.steps(path.len()) { File { path, format } } else { File::default() }
    }
}

/// The path of the file `name` in `folder`. A folder that already ends with the name is the path.
fn joined(folder: &str, name: &str) -> String {
    if let Some(long) = [folder, name].into_iter().find(|piece| piece.len() > MAX_PATH_BYTES) {
        // Too long whatever is before or after it. It is kept as far as it takes to be that.
        let end = long.char_indices().map(|(at, c)| at + c.len_utf8()).find(|end| *end > MAX_PATH_BYTES);
        return end.and_then(|end| long.get(..end)).unwrap_or(long).to_string();
    }
    let inner = folder.trim_end_matches(['/', '\\']);
    let last = inner.rsplit(['/', '\\']).next().unwrap_or_default();
    match inner {
        "." => name.to_string(),
        inner if last == name => inner.to_string(),
        inner => format!("{inner}/{name}"),
    }
}

/// Whether a representation of type `kind` is a geometric model or stands for one in a file (6.1.1).
fn is_geometric_model(kind: &str) -> bool {
    matches!(kind, "Representation" | "GeometricModel" | "ComposedGeometricModel" | "ExternalGeometricModel")
        || (kind.starts_with("External") && kind.ends_with("ShapeRepresentation"))
}

/// What geometric models lead to, by element.
#[derive(Default)]
struct Models {
    files: Vec<usize>,
    /// The relationships to models that are not read with them, because they have a position of their
    /// own or are mirrored, each with its reference to the model.
    apart: Vec<(usize, usize)>,
    /// Whether a model or a file that is named is not there.
    missing: bool,
}

/// The files, by element, of a view's shape.
#[derive(Default)]
struct Shape {
    geometry: Vec<usize>,
    alternatives: Vec<Vec<usize>>,
}

impl Shape {
    fn is_empty(&self) -> bool {
        self.geometry.is_empty() && self.alternatives.is_empty()
    }
}

/// `nodes`, each once, in order.
fn distinct(nodes: Vec<usize>) -> Vec<usize> {
    let mut seen = HashSet::new();
    nodes.into_iter().filter(|n| seen.insert(*n)).collect()
}

/// How many parts are placed below each view, each repetition counted. An error for an assembly that
/// contains itself, nests too deep or places too many parts.
fn nesting(usages: &[Vec<Usage>], label: impl Fn(usize) -> String) -> Result<Vec<usize>> {
    // For each view done, the levels below it and the parts placed below it.
    let mut done: Vec<Option<(usize, usize)>> = vec![None; usages.len()];
    let mut on_path = vec![false; usages.len()];
    for start in 0..usages.len() {
        let mut path = vec![(start, 0)];
        while let Some((view, next)) = path.last_mut() {
            let view = *view;
            if done.get(view).is_none_or(Option::is_some) {
                path.pop();
                continue;
            }
            let children = usages.get(view).map_or(&[][..], Vec::as_slice);
            if let Some(child) = children.get(*next).map(|u| u.part) {
                *next += 1;
                if let Some(here) = on_path.get_mut(view) {
                    *here = true;
                }
                if on_path.get(child) == Some(&true) {
                    let from = path.iter().position(|(v, _)| *v == child).unwrap_or(0);
                    let mut chain: Vec<String> = path.iter().skip(from).take(12).map(|(v, _)| label(*v)).collect();
                    if path.len() - from > chain.len() {
                        chain.push("…".into());
                    }
                    chain.push(label(child));
                    return Err(Error::Cycle(chain.join(" › ")));
                }
                path.push((child, 0));
                continue;
            }
            let below = children.iter().filter_map(|u| done.get(u.part).copied().flatten());
            let (levels, placed) =
                below.fold((0, 0usize), |(levels, placed), (l, p)| (levels.max(l + 1), placed.saturating_add(p).saturating_add(1)));
            if levels > MAX_LEVELS {
                return Err(Error::TooManyLevels);
            }
            if placed > MAX_PLACEMENTS {
                return Err(Error::TooManyPlacements);
            }
            if let Some(slot) = done.get_mut(view) {
                *slot = Some((levels, placed));
            }
            if let Some(here) = on_path.get_mut(view) {
                *here = false;
            }
            path.pop();
        }
    }
    Ok(done.into_iter().map(|d| d.map_or(0, |(_, placed)| placed)).collect())
}

#[cfg(test)]
mod tests;
