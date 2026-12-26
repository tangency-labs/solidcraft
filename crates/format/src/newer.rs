//! A file a newer build saved: it opens, with a warning, and saving it loses nothing.
//!
//! A newer format number, or a change the file names that this build doesn't have, says a newer
//! build saved the file ([`crate::Family::newer`]). It may use nothing this build lacks, so the app
//! reads it as usual. When part of it can't be read, that part stays out of the way and the rest
//! opens: the app reads the elements of its lists it can ([`NewerFile::keep_element`],
//! [`NewerFile::keep_record`]), then any other top-level section it can't read is left out whole
//! ([`leave_out_unreadable`], [`read_around`]), and a field it doesn't know, which typed reading
//! would drop, is noticed by comparing the file with what was read ([`NewerFile::compare`]).
//!
//! All of these are named in [`NewerFile::not_understood`] and go back into the file when it is
//! saved ([`NewerFile::restore_into`]), as they came. What can't be put back because the file was
//! changed around it is what `restore_into` returns.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::Newer;

/// The most sections left out one at a time to find the one a file can't be read with.
const MAX_SECTION_TRIES: usize = 64;

/// The most bytes of the lines that name the fields a comparison keeps, and of those that name what
/// couldn't go back on saving. A line names a field by its path (`components[Part 1].colour`), with
/// every name and key on the way whole. A real design's lines take far less. Most are under 100
/// bytes, and a line through a face whose name has 1 MiB (the longest face name a design reads
/// back) fits 15 times. Past it the rest are counted in one more line (`12 more fields`), so a
/// file of huge names or of millions of fields can't make naming them ask for more memory than
/// this.
const NAMED_BYTES: usize = 16 << 20;

/// What the file says and holds that this build doesn't read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewerFile {
    /// The app, as the notice names it.
    pub app: &'static str,
    /// The number the file says.
    pub format: u32,
    /// The number this build reads up to.
    pub reads_up_to: u32,
    /// The changes the file names that this build doesn't have.
    pub unknown_changes: Vec<String>,
    /// What this build couldn't read, by name.
    pub not_understood: Vec<String>,
    /// Fields known records lost in typed reading.
    kept: Option<Kept>,
    /// The fields a container adds beside the file's own ([`NewerFile::compare`]).
    container_only: Vec<String>,
    /// Top-level sections left out whole.
    sections: Vec<Section>,
    /// Elements left out of a top-level list: its key and the element.
    elements: Vec<(String, Value)>,
    /// Records left out of a top-level list that tells its records apart by `id`.
    records: Vec<Record>,
    /// The parts of a container this build has no use for: name and bytes. A blob only one of the
    /// kept pieces refers to is one of them.
    pub parts: Vec<(String, Arc<[u8]>)>,
    /// The file's `container.json`, when this build doesn't know what it says.
    pub container: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
struct Section {
    key: String,
    value: Value,
    /// This build's record of the section, without the file's: while it is unchanged, the file's
    /// goes back.
    empty: Option<Value>,
}

/// A record left out of a top-level list.
#[derive(Clone, Debug, PartialEq)]
struct Record {
    key: String,
    /// Its place in the file's list.
    at: usize,
    value: Value,
}

/// The fields of a record that typed reading dropped.
#[derive(Clone, Debug, PartialEq)]
enum Kept {
    Field(Value),
    Fields(BTreeMap<String, Kept>),
    Items(Items),
}

/// The fields kept of a list's elements.
#[derive(Clone, Debug, PartialEq)]
struct Items {
    kept: Vec<(Anchor, Kept)>,
    read: ReadList,
}

/// Which element of a list some kept fields belong to, as this build writes the list.
#[derive(Clone, Debug, PartialEq)]
enum Anchor {
    /// The one element with this tag.
    Tag(Tag),
    /// Its place, for an element without a tag of its own ([`ReadList::unmoved`]).
    Place(usize),
}

/// What tells an element of a list apart from the others.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Tag {
    Id(u64),
    /// An id that is text, as a sketch's curves have.
    TextId(String),
    Name(String),
    /// The curve a sketch's equation record places: it has no id or name of its own.
    Curve(String),
}

impl fmt::Display for Anchor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Anchor::Tag(Tag::Id(id)) => write!(f, "{id}"),
            Anchor::Tag(Tag::TextId(text) | Tag::Name(text) | Tag::Curve(text)) => f.write_str(text),
            Anchor::Place(at) => write!(f, "{at}"),
        }
    }
}

impl NewerFile {
    /// A file of `app` that `newer` says a newer build saved, nothing left out of it yet.
    pub fn new(app: &'static str, newer: &Newer) -> NewerFile {
        NewerFile {
            app,
            format: newer.format,
            reads_up_to: newer.reads_up_to,
            unknown_changes: newer.unknown_changes.clone(),
            ..NewerFile::default()
        }
    }

    /// What to tell the user, whatever else is said.
    pub fn notice(&self) -> String {
        let (app, reads, format) = (self.app, self.reads_up_to, self.format);
        match self.unknown_changes.first() {
            Some(change) if format <= reads => {
                format!("Saved by a newer {app} (format {format} with `{change}`, which this version doesn't know). If something's missing, update.")
            }
            _ => format!("Saved by a newer {app} (format {format}, this version reads up to {reads}). If something's missing, update."),
        }
    }

    /// Every line to report: the notice, then what couldn't be read, by name.
    pub fn warnings(&self) -> Vec<String> {
        let unread = self.not_understood.iter().map(|what| format!("Not read: {what}. Saving keeps it."));
        std::iter::once(self.notice()).chain(unread).collect()
    }

    /// What a reply says about it.
    pub fn report(&self) -> Value {
        json!({
            "format": self.format,
            "reads_up_to": self.reads_up_to,
            "unknown_changes": self.unknown_changes,
            "not_understood": self.not_understood,
            "notice": self.notice(),
        })
    }

    /// Whether the next save needs a container to keep what the file holds: plain JSON has no room
    /// for parts beside the file's own.
    pub fn needs_container(&self) -> bool {
        !self.parts.is_empty()
    }

    /// Non-default fields preserved under a top-level key, even if the list of notices
    /// was truncated. A newer format number alone says nothing about unread inputs.
    pub fn any_unread_field_in(&self, key: &str, test: impl Fn(&Value) -> bool) -> bool {
        fn unread(kept: &Kept, test: &impl Fn(&Value) -> bool) -> bool {
            match kept {
                Kept::Field(value) => !looks_default(value) && test(value),
                Kept::Fields(fields) => fields.values().any(|k| unread(k, test)),
                Kept::Items(items) => items.kept.iter().any(|(_, k)| unread(k, test)),
            }
        }
        matches!(&self.kept, Some(Kept::Fields(fields)) if fields.get(key).is_some_and(|k| unread(k, &test)))
    }

    /// Give `found` every string anything kept back holds, at any depth (a blob's name in a
    /// container is one). One walk answers for every name at once.
    pub fn strings(&self, found: &mut impl FnMut(&str)) {
        fn kept(k: &Kept, found: &mut impl FnMut(&str)) {
            match k {
                Kept::Field(v) => strings_in(v, found),
                Kept::Fields(m) => m.values().for_each(|x| kept(x, found)),
                Kept::Items(l) => l.kept.iter().for_each(|(_, x)| kept(x, found)),
            }
        }
        if let Some(k) = &self.kept {
            kept(k, found);
        }
        self.sections.iter().for_each(|s| strings_in(&s.value, found));
        self.elements.iter().for_each(|(_, v)| strings_in(v, found));
        self.records.iter().for_each(|r| strings_in(&r.value, found));
    }

    /// Say that a section the reader couldn't finish reading is left out. `empty` is what the
    /// app writes for the section while it holds nothing, if anything.
    pub fn keep_section(&mut self, key: &str, value: Value, empty: Option<Value>, why: &str) {
        self.not_understood.push(format!("section `{key}` ({why})"));
        self.sections.push(Section { key: key.into(), value, empty });
    }

    /// Say that an element of the top-level list `key` is left out, as `note` names it; it goes
    /// back at the end of the list when the file is saved.
    pub fn keep_element(&mut self, key: &str, element: Value, note: String) {
        self.not_understood.push(note);
        self.elements.push((key.into(), element));
    }

    /// [`NewerFile::keep_element`] for a list whose records are told apart by `id` and may share a
    /// name. `at` is the record's place in the file's list ([`NewerFile::left_out`]).
    pub fn keep_record(&mut self, key: &str, at: usize, record: Value, note: String) {
        self.not_understood.push(note);
        self.records.push(Record { key: key.into(), at, value: record });
    }

    /// The places in the file's list `key` of the records left out of it
    /// ([`NewerFile::keep_record`]): what was read of the list is the others, in order.
    pub fn left_out(&self, key: &str) -> BTreeSet<usize> {
        self.records.iter().filter(|r| r.key == key).map(|r| r.at).collect()
    }

    /// Compare the file as it reads (`file`, after the same upgrade as what was read) with what was
    /// read of it (`known`, its typed record written out): what `known` lacks is kept and named.
    /// An object whose `type` is `placeholder_tag` (an element the app kept whole) and the fields
    /// in `container_only` (what a container adds beside the file's own) are not compared; nor
    /// are the top level's `format` and `format_pending`. The fields are named while their lines
    /// fit in [`NAMED_BYTES`], and the rest are counted.
    pub fn compare(&mut self, file: &Value, known: &Value, placeholder_tag: &str, container_only: &[&str]) {
        let mut walk = Compare::new(placeholder_tag, container_only);
        self.kept = vanished(file, known, &TOP, &mut walk);
        self.not_understood.extend(walk.named.lines("field", "fields"));
        self.container_only = container_only.iter().map(|&key| key.to_owned()).collect();
        for section in &mut self.sections {
            section.empty = known.get(&section.key).cloned();
        }
    }

    /// Write back what was kept of the file into `value`, the file as this build writes it.
    /// Returns what couldn't go back, because the file was changed around it, named while the
    /// lines fit in [`NAMED_BYTES`] and then counted.
    pub fn restore_into(&self, value: &mut Value) -> Vec<String> {
        let mut put = Restore { named: Named::default(), container_only: &self.container_only };
        if let Some(kept) = &self.kept {
            apply(kept, value, &TOP, &mut put);
        }
        if let Some(top) = value.as_object_mut() {
            for section in &self.sections {
                if top.get(&section.key) == section.empty.as_ref() {
                    top.insert(section.key.clone(), section.value.clone());
                } else {
                    put.named.add(format_args!("section `{}`, replaced by what was edited here", section.key));
                }
            }
            // What tells the elements of each list apart (`name`, or `id` for a record), for each
            // list that elements go back into, made the first time and grown with each element put
            // back, so the list isn't looked through again for each element.
            let mut tags: HashMap<(&str, &str), HashSet<Value>> = HashMap::new();
            let elements = self.elements.iter().map(|(key, element)| (key, element, "name"));
            for (key, element, by) in elements.chain(self.records.iter().map(|r| (&r.key, &r.value, "id"))) {
                let name = element.get("name");
                let tag = element.get(by);
                let back = match top.entry(key.clone()).or_insert_with(|| json!([])) {
                    Value::Array(list) => {
                        let taken = tags.entry((key.as_str(), by)).or_insert_with(|| list.iter().filter_map(|x| x.get(by)).cloned().collect());
                        // One whose name (or id) the list has already stays out.
                        let free = tag.is_none_or(|tag| taken.insert(tag.clone()));
                        if free {
                            list.push(element.clone());
                        }
                        free
                    }
                    _ => false,
                };
                if !back {
                    put.named
                        .add(format_args!("`{key}` element {}, replaced by what was made here", name.and_then(Value::as_str).unwrap_or("unnamed")));
                }
            }
        }
        put.named.lines("field or element", "fields or elements")
    }
}

/// Give `found` every string in `v`, at any depth. An object's values count, not its keys.
pub fn strings_in(v: &Value, found: &mut impl FnMut(&str)) {
    match v {
        Value::String(s) => found(s),
        Value::Array(a) => a.iter().for_each(|x| strings_in(x, found)),
        Value::Object(o) => o.values().for_each(|x| strings_in(x, found)),
        _ => {}
    }
}

/// The first line of a reader's error, without the list of every kind it knows, and without the
/// `"<noun> file: "` its reader starts it with.
pub fn short<'a>(why: &'a str, noun: &str) -> &'a str {
    let why = why.split(", expected").next().unwrap_or(why);
    why.strip_prefix(&format!("{noun} file: ")).unwrap_or(why)
}

/// Leave a section out and keep it. A section the file needs is left empty.
fn move_out(top: &mut Map<String, Value>, key: &str, why: &str, noun: &str, file: &mut NewerFile) {
    let Some(value) = top.remove(key) else { return };
    file.not_understood.push(format!("section `{key}` ({})", short(why, noun)));
    file.sections.push(Section { key: key.into(), value, empty: None });
}

/// Every top-level section of `top` that doesn't read by itself (`piece`, the app's reading of a
/// file holding just that section) is left out and kept in `file`. `noun` is what a file of the
/// app's is called, which its reader's errors start with.
pub fn leave_out_unreadable<E: std::fmt::Display>(
    top: &mut Map<String, Value>,
    file: &mut NewerFile,
    noun: &str,
    piece: impl Fn(&str, &Value) -> Result<(), E>,
) {
    let keys: Vec<String> = top.keys().cloned().collect();
    for key in &keys {
        let value = top.get(key).cloned().unwrap_or_default();
        if let Err(why) = piece(key, &value) {
            move_out(top, key, &why.to_string(), noun, file);
        }
    }
}

/// Read `top` with `attempt`, leaving out the sections it can't be read with: if it doesn't read,
/// each section but the `core` ones (which the file can't be read without) is tried left out alone,
/// and as a last resort every one of them is. What is left out is kept in `file`. The error is the
/// first attempt's, when even the core alone doesn't read.
pub fn read_around<D, E: std::fmt::Display>(
    top: &mut Map<String, Value>,
    file: &mut NewerFile,
    core: &[&str],
    noun: &str,
    attempt: impl Fn(&Map<String, Value>) -> Result<D, E>,
) -> Result<D, String> {
    let first = match attempt(top) {
        Ok(doc) => return Ok(doc),
        Err(why) => why.to_string(),
    };
    // Sections that are fine by themselves but not together with the rest.
    let keys: Vec<String> = top.keys().filter(|k| !core.contains(&k.as_str())).cloned().collect();
    // Each try reads the whole file: a file of many sections goes straight to the last resort.
    for key in keys.iter().filter(|_| keys.len() <= MAX_SECTION_TRIES) {
        let mut without = top.clone();
        without.remove(key);
        if let Ok(doc) = attempt(&without) {
            move_out(top, key, &first, noun, file);
            return Ok(doc);
        }
    }
    let mut bare = top.clone();
    bare.retain(|key, _| core.contains(&key.as_str()));
    match attempt(&bare) {
        Ok(doc) => {
            for key in &keys {
                move_out(top, key, &first, noun, file);
            }
            Ok(doc)
        }
        Err(_) => Err(first),
    }
}

/// A value a writer leaves out without losing anything: not worth telling anyone about.
pub fn looks_default(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
    }
}

/// A comparison of a file with what was read of it ([`NewerFile::compare`]).
struct Compare<'c> {
    placeholder_tag: &'c str,
    container_only: &'c [&'c str],
    named: Named,
}

impl<'c> Compare<'c> {
    fn new(placeholder_tag: &'c str, container_only: &'c [&'c str]) -> Compare<'c> {
        Compare { placeholder_tag, container_only, named: Named::default() }
    }
}

/// What `raw` has that `known`, what was read of it, doesn't. `walk` names those fields.
fn vanished(raw: &Value, known: &Value, path: &Path<'_>, walk: &mut Compare<'_>) -> Option<Kept> {
    match (raw, known) {
        (Value::Object(raw), Value::Object(known)) => {
            if known.get("type").and_then(Value::as_str) == Some(walk.placeholder_tag) {
                return None;
            }
            let mut kept = BTreeMap::new();
            for (key, value) in raw {
                if walk.container_only.contains(&key.as_str()) || (path.blank && matches!(key.as_str(), "format" | "format_pending")) {
                    continue;
                }
                let inner = path.then(Step::Key(key));
                match known.get(key) {
                    None => {
                        if !looks_default(value) {
                            walk.named.add(format_args!("field `{inner}`"));
                        }
                        kept.insert(key.clone(), Kept::Field(value.clone()));
                    }
                    Some(known) => {
                        if let Some(k) = vanished(value, known, &inner, walk) {
                            kept.insert(key.clone(), k);
                        }
                    }
                }
            }
            (!kept.is_empty()).then_some(Kept::Fields(kept))
        }
        (Value::Array(raw), Value::Array(known)) => {
            // Nothing to look for, or nothing to find it in, so nothing is kept.
            if raw.is_empty() || known.is_empty() {
                return None;
            }
            let by_curve = path.is_equations();
            let mut pairs = Pairs { raw: Tagged::of(raw, by_curve), known: Tagged::of(known, by_curve) };
            let mut items: Vec<(Anchor, Kept)> = Vec::new();
            for (at, element) in raw.iter().enumerate() {
                let Some((place, partner)) = pairs.partner(at, element) else { continue };
                let step = Step::of(element.get("name").and_then(Value::as_str), element.get("id").and_then(Value::as_u64), at);
                if let Some(k) = vanished(element, partner, &path.then(step), walk) {
                    items.push((pairs.known.anchor(place, partner), k));
                }
            }
            (!items.is_empty()).then(|| {
                let read = ReadList::of(raw, known, &items, walk.container_only);
                Kept::Items(Items { kept: items, read })
            })
        }
        _ => None,
    }
}

/// The curve an equation record places: in the record, or in its `degrees` wrapper. The record's
/// own comes first: on a record without the wrapper, a `degrees` field is a newer build's.
fn curve_of(element: &Value) -> Option<&str> {
    element.get("curve").or_else(|| element.get("degrees")?.get("curve")).and_then(Value::as_str)
}

/// The tags `element` has, the one that tells most first. `by_curve`: it is an equation record
/// ([`Path::is_equations`]), so the curve it places tells it apart too.
fn tags(element: &Value, by_curve: bool) -> impl Iterator<Item = Tag> {
    let id = match element.get("id") {
        Some(Value::String(text)) => Some(Tag::TextId(text.clone())),
        Some(id) => id.as_u64().map(Tag::Id),
        None => None,
    };
    let name = element.get("name").and_then(Value::as_str).map(|name| Tag::Name(name.to_string()));
    let curve = curve_of(element).filter(|_| by_curve).map(|curve| Tag::Curve(curve.to_string()));
    [id, name, curve].into_iter().flatten()
}

/// Where an element is in a list.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Found {
    At(usize),
    /// It can't be told: a tag on more than one element tells none of them.
    Unsure,
    Nowhere,
}

/// A list looked in by tag. Where each tag is, is gathered the first time one is looked for, so a list
/// nothing is looked for in, such as a list of numbers, costs nothing, and a long one isn't looked
/// through again for each element.
struct Tagged<'l> {
    list: &'l [Value],
    /// Whether it is a sketch's list of equation records.
    by_curve: bool,
    places: Option<HashMap<Tag, Found>>,
}

impl<'l> Tagged<'l> {
    fn of(list: &'l [Value], by_curve: bool) -> Tagged<'l> {
        Tagged { list, by_curve, places: None }
    }

    fn find(&mut self, tag: &Tag) -> Found {
        let (list, by_curve) = (self.list, self.by_curve);
        let places = self.places.get_or_insert_with(|| {
            let mut places = HashMap::new();
            for (at, element) in list.iter().enumerate() {
                for tag in tags(element, by_curve) {
                    places.entry(tag).and_modify(|found| *found = Found::Unsure).or_insert(Found::At(at));
                }
            }
            places
        });
        places.get(tag).copied().unwrap_or(Found::Nowhere)
    }

    /// How to find `element`, at `at` in this list, in the list when it is written again.
    fn anchor(&mut self, at: usize, element: &Value) -> Anchor {
        tags(element, self.by_curve).find(|tag| self.find(tag) == Found::At(at)).map_or(Anchor::Place(at), Anchor::Tag)
    }
}

/// A list as the file has it, and as it was read.
struct Pairs<'l> {
    raw: Tagged<'l>,
    known: Tagged<'l>,
}

impl<'l> Pairs<'l> {
    /// What was read of `element`, at `at` in the file's list, and its place. Reading keeps the order,
    /// so that is the element at the same place, unless they say they are different ones: then the
    /// one with a tag of `element`'s. A tag only one of them has says nothing, as this build may not
    /// know that such an element has an id.
    fn partner(&mut self, at: usize, element: &Value) -> Option<(usize, &'l Value)> {
        let read = self.known.list;
        let by_curve = self.raw.by_curve;
        let beside = read.get(at).filter(|_| read.len() == self.raw.list.len());
        if let Some(partner) = beside.filter(|partner| goes_by_the_same(element, partner, by_curve)) {
            return Some((at, partner));
        }
        for tag in tags(element, by_curve) {
            if self.raw.find(&tag) == Found::At(at)
                && let Found::At(place) = self.known.find(&tag)
                && let Some(partner) = read.get(place).filter(|partner| goes_by_the_same(element, partner, by_curve))
            {
                return Some((place, partner));
            }
        }
        None
    }
}

/// Whether two elements have the same id or, unless both have one, no different names. Two equation
/// records (`by_curve`) without either must not place different curves.
fn goes_by_the_same(a: &Value, b: &Value, by_curve: bool) -> bool {
    match (a.get("id"), b.get("id")) {
        (Some(a), Some(b)) => a == b,
        _ => match (a.get("name"), b.get("name")) {
            (Some(a), Some(b)) => a == b,
            _ if by_curve => curve_of(a).zip(curve_of(b)).is_none_or(|(a, b)| a == b),
            _ => true,
        },
    }
}

/// What a list was when it was read, to tell what was edited in it since. It holds what the anchors
/// of the kept fields need, and nothing for elements found by their ids.
#[derive(Clone, Debug, PartialEq)]
struct ReadList {
    /// How many elements had each name, when one is found by its name.
    names: HashMap<Option<String>, usize>,
    /// Each element's marks, when one is found by its place.
    marks: Vec<Mark>,
    /// Whether the file kept some of the elements' lists in parts of their own.
    in_parts: bool,
}

/// An element in two numbers, that tell whether it was edited without a copy of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mark {
    /// All of it.
    whole: u64,
    /// All but its lists and the names of its parts. A container keeps a mesh's lists in a part, so
    /// they are empty in one of the records compared and not in the other.
    bare: u64,
}

impl Mark {
    fn of<S: AsRef<str>>(element: &Value, container_only: &[S]) -> Mark {
        let mut whole = DefaultHasher::new();
        element.hash(&mut whole);
        let mut bare = DefaultHasher::new();
        match element {
            Value::Object(fields) => {
                let stays = |key: &str, v: &Value| !v.is_array() && !container_only.iter().any(|part| part.as_ref() == key);
                fields.iter().filter(|(key, v)| stays(key, v)).for_each(|field| field.hash(&mut bare));
            }
            other => other.hash(&mut bare),
        }
        Mark { whole: whole.finish(), bare: bare.finish() }
    }
}

/// How many elements of `list` have each name, and how many have none.
fn name_counts(list: &[Value]) -> HashMap<Option<String>, usize> {
    let mut counts = HashMap::new();
    for element in list {
        let name = element.get("name").and_then(Value::as_str).map(str::to_owned);
        *counts.entry(name).or_insert(0) += 1;
    }
    counts
}

/// Whether an element of `list` has bytes in a part of a container.
fn in_parts<S: AsRef<str>>(list: &[Value], container_only: &[S]) -> bool {
    list.iter().any(|element| container_only.iter().any(|part| element.get(part.as_ref()).is_some()))
}

impl ReadList {
    /// What to remember of `known`, read from `raw`, to find the elements `kept` names again.
    fn of<S: AsRef<str>>(raw: &[Value], known: &[Value], kept: &[(Anchor, Kept)], container_only: &[S]) -> ReadList {
        let by_name = kept.iter().any(|(anchor, _)| matches!(anchor, Anchor::Tag(Tag::Name(_))));
        let by_place = kept.iter().any(|(anchor, _)| matches!(anchor, Anchor::Place(_)));
        ReadList {
            names: if by_name { name_counts(known) } else { HashMap::new() },
            marks: if by_place { known.iter().map(|element| Mark::of(element, container_only)).collect() } else { Vec::new() },
            in_parts: by_place && in_parts(raw, container_only),
        }
    }

    /// Whether `list`, this one as it is written, has a name more often than when it was read. An
    /// element whose name is gone may then have been renamed. Otherwise it was deleted.
    fn gained_a_name(&self, list: &[Value]) -> bool {
        !self.names.is_empty() && name_counts(list).iter().any(|(name, now)| self.names.get(name).is_none_or(|read| now > read))
    }

    /// For each place in `list`, this one as it is written, whether the element there is the one
    /// read there: the list is as long as it was, the element is unchanged, and so is every place
    /// that has or had one just like it. An edited element can't be told from another one put where
    /// it was, as when the last hole is deleted and a new one added. Empty when no place counts.
    fn unmoved<S: AsRef<str>>(&self, list: &[Value], container_only: &[S]) -> Vec<bool> {
        if list.len() != self.marks.len() {
            return Vec::new();
        }
        let bare = self.in_parts || in_parts(list, container_only);
        let told = |mark: Mark| if bare { mark.bare } else { mark.whole };
        let pairs: Vec<(u64, u64)> =
            self.marks.iter().zip(list).map(|(read, element)| (told(*read), told(Mark::of(element, container_only)))).collect();
        let changed: HashSet<u64> = pairs.iter().filter(|(read, now)| read != now).flat_map(|(read, now)| [*read, *now]).collect();
        pairs.iter().map(|(read, now)| read == now && !changed.contains(read)).collect()
    }
}

/// Where a value is in the file (`components[Part 1].colour`), as the path it goes on from and its
/// last step. It borrows its keys and names, so going a level down copies nothing, and it is
/// written out only for a line that names it.
#[derive(Clone, Copy)]
struct Path<'a> {
    last: Option<(&'a Path<'a>, Step<'a>)>,
    /// Whether it is written as nothing (the top, or empty keys only), so a key after it takes no
    /// dot.
    blank: bool,
}

/// The top of the file.
const TOP: Path<'static> = Path { last: None, blank: true };

/// One step down a [`Path`]. A key, or an element of a list by its name, its id or its place.
#[derive(Clone, Copy)]
enum Step<'a> {
    Key(&'a str),
    Name(&'a str),
    Id(u64),
    At(usize),
}

impl<'a> Step<'a> {
    /// The step to the element at `at`, which has this name and id.
    fn of(name: Option<&'a str>, id: Option<u64>, at: usize) -> Step<'a> {
        match (name, id) {
            (Some(name), _) => Step::Name(name),
            (None, Some(id)) => Step::Id(id),
            (None, None) => Step::At(at),
        }
    }
}

impl<'a> Path<'a> {
    fn then(&'a self, step: Step<'a>) -> Path<'a> {
        Path { last: Some((self, step)), blank: self.blank && matches!(step, Step::Key("")) }
    }

    /// Whether it leads to a sketch's equation records. Editing a 3D equation curve moves its record
    /// to the end of that list.
    fn is_equations(&self) -> bool {
        matches!(self.last, Some((_, Step::Key("equations"))))
    }
}

impl fmt::Display for Path<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some((up, step)) = self.last else { return Ok(()) };
        fmt::Display::fmt(up, f)?;
        match step {
            Step::Key(key) if up.blank => f.write_str(key),
            Step::Key(key) => write!(f, ".{key}"),
            Step::Name(name) => write!(f, "[{name}]"),
            Step::Id(id) => write!(f, "[{id}]"),
            Step::At(at) => write!(f, "[{at}]"),
        }
    }
}

/// Lines that name fields (or elements that couldn't go back), while they fit in [`NAMED_BYTES`]
/// together, and how many more there were.
#[derive(Default)]
struct Named {
    lines: Vec<String>,
    bytes: usize,
    more: usize,
}

impl Named {
    /// Name a field with `line`, or count it when it doesn't fit after the lines before it, and
    /// count every field after that one too. A line that doesn't fit is written no further than
    /// the room left, so a huge name in it isn't copied.
    fn add(&mut self, line: fmt::Arguments<'_>) {
        if self.more == 0 {
            let mut room = Room { text: String::new(), left: NAMED_BYTES.saturating_sub(self.bytes) };
            if fmt::Write::write_fmt(&mut room, line).is_ok() {
                self.bytes = self.bytes.saturating_add(room.text.len());
                self.lines.push(room.text);
                return;
            }
        }
        self.more = self.more.saturating_add(1);
    }

    /// The lines, and after them how many more there were (`1 more field`, `12 more fields`).
    fn lines(mut self, one: &str, many: &str) -> Vec<String> {
        match self.more {
            0 => {}
            1 => self.lines.push(format!("1 more {one}")),
            more => self.lines.push(format!("{more} more {many}")),
        }
        self.lines
    }
}

/// Text written up to a number of bytes. A piece that would pass them is refused, not copied.
struct Room {
    text: String,
    left: usize,
}

impl fmt::Write for Room {
    fn write_str(&mut self, piece: &str) -> fmt::Result {
        self.left = self.left.checked_sub(piece.len()).ok_or(fmt::Error)?;
        self.text.push_str(piece);
        Ok(())
    }
}

/// Putting what was kept back into the file as this build writes it ([`NewerFile::restore_into`]).
struct Restore<'f> {
    named: Named,
    /// [`NewerFile::container_only`].
    container_only: &'f [String],
}

/// Whether all `kept` holds, a section of the file, can go into `written`, the one this build
/// writes, without changing anything there: what both have is the same, or a default in the file.
/// Two records of different kinds differ in what they both say, so they are never mixed.
fn goes_with(kept: &Value, written: &Value) -> bool {
    match (kept, written) {
        (Value::Object(kept), Value::Object(written)) => kept.iter().all(|(key, v)| written.get(key).is_none_or(|w| goes_with(v, w))),
        _ => kept == written || looks_default(kept),
    }
}

/// Put what `kept` has and `written` hasn't into `written`, at any depth.
fn put_beside(kept: &Value, written: &mut Value) {
    let (Value::Object(kept), Value::Object(written)) = (kept, written) else { return };
    for (key, v) in kept {
        match written.get_mut(key) {
            Some(w) => put_beside(v, w),
            None => {
                written.insert(key.clone(), v.clone());
            }
        }
    }
}

/// Put the kept fields back. An element that is gone was deleted here, its fields with it. One that
/// can't be told for certain any more, and a field whose record is gone, are named by `put`: nothing
/// goes into an element it may not belong to.
fn apply(kept: &Kept, value: &mut Value, path: &Path<'_>, put: &mut Restore<'_>) {
    match kept {
        Kept::Field(_) => {}
        Kept::Fields(fields) => {
            let Some(object) = value.as_object_mut() else {
                put.named.add(format_args!("field `{path}`"));
                return;
            };
            for (key, sub) in fields {
                let inner = path.then(Step::Key(key));
                match (sub, object.get_mut(key)) {
                    (Kept::Field(v), None) => {
                        object.insert(key.clone(), v.clone());
                    }
                    // Left out when the file was read, and written here since: the two go together,
                    // or the file's is named.
                    (Kept::Field(v @ Value::Object(_)), Some(written)) => {
                        if goes_with(v, written) {
                            put_beside(v, written);
                        } else {
                            put.named.add(format_args!("field `{inner}`"));
                        }
                    }
                    (Kept::Field(_), Some(_)) => {}
                    (sub, Some(inner_value)) => apply(sub, inner_value, &inner, put),
                    // The list it was in is empty and not written: its elements were deleted.
                    (Kept::Items(_), None) => {}
                    (_, None) => put.named.add(format_args!("field `{inner}`")),
                }
            }
        }
        Kept::Items(items) => {
            let Some(list) = value.as_array_mut() else {
                put.named.add(format_args!("field `{path}`"));
                return;
            };
            // All found before any field goes back, which can give an element an id or a name.
            let gained_a_name = items.read.gained_a_name(list);
            let unmoved = items.read.unmoved(list, put.container_only);
            let mut tagged = Tagged::of(list, path.is_equations());
            let mut place = |anchor: &Anchor| match anchor {
                Anchor::Tag(tag) => match tagged.find(tag) {
                    Found::Nowhere if gained_a_name && matches!(tag, Tag::Name(_)) => Found::Unsure,
                    found => found,
                },
                Anchor::Place(at) if unmoved.get(*at) == Some(&true) => Found::At(*at),
                Anchor::Place(_) => Found::Unsure,
            };
            let places: Vec<Found> = items.kept.iter().map(|(anchor, _)| place(anchor)).collect();
            let mut filled = HashSet::new();
            for ((anchor, sub), place) in items.kept.iter().zip(places) {
                match place {
                    Found::At(place) if filled.insert(place) => {
                        if let Some(element) = list.get_mut(place) {
                            let name = element.get("name").and_then(Value::as_str).map(str::to_owned);
                            let id = element.get("id").and_then(Value::as_u64);
                            apply(sub, element, &path.then(Step::of(name.as_deref(), id, place)), put);
                        }
                    }
                    Found::Nowhere => {}
                    _ => put.named.add(format_args!("unread fields of element {anchor} of `{path}`")),
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "newer_tests.rs"]
mod tests;
