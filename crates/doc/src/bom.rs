//! The bill of materials of an assembly (the design, or one component's definition): the rows a
//! bill of materials view lists, typed. `assembly.bom`'s JSON and CSV and the Bill of Materials
//! window present these rows; parts lists, item numbers and balloons are to read them too.
//!
//! [`list`] walks the placements below the assembly once. One rule (`classify`) decides for each
//! placement whether it is counted in a row, how what it holds is walked and what its row stands
//! for when weighed, from the bill of materials type it counts as (its occurrence's, else its
//! component's), the view and the component's shape. One budget of [`MAX_PLACEMENTS`] placements
//! and [`MAX_PLACEMENT_DEPTH`] levels covers the whole list, folded parts' contents included: a
//! larger assembly is refused, never listed in part.
//!
//! A row is named by its `RowKey`: the rows it is listed under and its lowest member (a
//! component and the type it counts as there), however its part number or contents read. Its
//! mass is what one of its parts weighs as the row stands for it (`Holds`), so the rows of any
//! list add up to the assembly once. The keys, what rows stand for and their members stay inside
//! this crate: a balloon reads its row's item ([`Bom::item_of`]), and item numbers are saved by key ([`numbers`]). Placements are rigid, so
//! each definition is weighed once however often it is placed, and kept in the [`Tree`] for every list made from it. The
//! assembly's own mass is weighed the same way, never added up from rows: a row whose definitions
//! weigh differently has none.
//!
//! Materials are bodies' (`material.assign`): a row names the materials of the bodies it stands for,
//! and a row that stands for an assembly names one only when everything in it shares it. A static
//! material typed in for a component ([`metadata::MATERIAL`](crate::metadata::MATERIAL)) is what
//! its rows say instead, in every view and at every level ([`Row::statics`]), and what it stands
//! for in the one material an assembly around it shares: the bill of materials says one thing
//! about the part everywhere. It only names: mass still comes from the bodies. A design that is
//! one part (its own bodies, nothing placed) holds its static material, and its finish, itself.
//!
//! A row's [`Quantity`] adds up what each of its placements means ([`quantity`]): each definition's
//! quantity is evaluated once for every list made from the [`Tree`].
//!
//! A part whose bodies a body pattern or mirror in an assembly around it copied through one of its
//! placements, the copies joining the part, is that many parts: each whole copy of its bodies counts
//! as one more wherever the part is placed, and one of it weighs one part (`copied_parts`). A copy
//! that a later feature gave another shape is another part, and doesn't count.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{BomType, Component, DocError, Document, MAX_PLACEMENT_DEPTH, MAX_PLACEMENTS, ModelBody, ModelState, Result};

mod numbers;
mod quantity;

pub use numbers::{ItemNumber, ItemNumbers, MAX_ITEM, Numbering, Order, number, put_back, record, renumbered_views};
pub(crate) use quantity::amount_in as amount_with;
pub use quantity::{Amount, Quantity, Uncounted, amount};

/// A bill of materials view, saved by the word commands use for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum View {
    /// Parts only: every part at any depth, counted through its subassemblies.
    #[default]
    #[serde(rename = "flat")]
    PartsOnly,
    /// Structured, first level: the assembly's direct contents, a subassembly as one row.
    #[serde(rename = "top")]
    FirstLevel,
    /// Structured, all levels: the assembly's direct contents, each subassembly a row with its own
    /// contents listed under it, to any depth (1, 1.1, 1.1.1).
    #[serde(rename = "all")]
    AllLevels,
}

impl View {
    /// Every view, in the order commands and documentation list them.
    pub const ALL: [View; 3] = [View::PartsOnly, View::FirstLevel, View::AllLevels];

    /// The word commands use (`assembly.bom`'s `levels`).
    pub fn as_str(self) -> &'static str {
        match self {
            View::PartsOnly => "flat",
            View::FirstLevel => "top",
            View::AllLevels => "all",
        }
    }

    /// The view a word names, if it names one.
    pub fn parse(word: &str) -> Option<View> {
        View::ALL.into_iter().find(|v| v.as_str() == word)
    }
}

/// What one row gathers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// The definitions that share a part number; a definition without one is a row of its own.
    #[default]
    PartNumber,
    /// One definition.
    Definition,
}

impl Group {
    /// Every grouping, in the order commands and documentation list them.
    pub const ALL: [Group; 2] = [Group::PartNumber, Group::Definition];

    /// The word commands use (`assembly.bom`'s `group_by`).
    pub fn as_str(self) -> &'static str {
        match self {
            Group::PartNumber => "part_number",
            Group::Definition => "definition",
        }
    }

    /// The grouping a word names, if it names one.
    pub fn parse(word: &str) -> Option<Group> {
        Group::ALL.into_iter().find(|g| g.as_str() == word)
    }
}

/// What a bill of materials lists. The default is the design's parts only, by part number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// The assembly listed: a component, or 0 for the design.
    pub source: u64,
    pub view: View,
    pub group: Group,
    /// A normal part with a part number is one row, and what it holds is listed under it as its
    /// children (as parts only lists them) instead of as rows of their own.
    pub fold: bool,
    /// Weigh each row and the assembly: every part is measured, so it is asked for.
    pub mass: bool,
    /// In all levels, what a purchased part holds is listed under it too (it is still one row,
    /// weighed whole).
    pub purchased_contents: bool,
    /// A part a configuration switches off (no bodies, a suppressed feature of its own) is listed
    /// as placed; by default it counts nowhere.
    pub suppressed_parts: bool,
}

/// A component as one placement counts: its id and the bill of materials type it counts as there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Member {
    pub component: u64,
    pub bom_type: BomType,
}

/// A row's identity: the key members of the rows it is listed under (outermost first; none at the
/// top), and its own lowest member. It doesn't change with the row's part number or contents, so
/// item numbers, overrides and balloons can follow the row through those edits.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) struct RowKey {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) parents: Vec<Member>,
    pub(crate) member: Member,
}

impl RowKey {
    /// The key as text, for what names a row by a word (a table's overrides): each member, outermost
    /// first.
    pub(crate) fn text(&self) -> String {
        let word = |member: &Member| format!("{}:{}", crate::ids::encode(member.component), member.bom_type.as_str());
        self.parents.iter().chain(std::iter::once(&self.member)).map(word).collect::<Vec<_>>().join("/")
    }
}

/// What one of a row's parts stands for when it is weighed, so that the rows of any list add up
/// to the assembly once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Holds {
    /// Its own bodies and everything placed inside it.
    All,
    /// Its own bodies alone: what it holds is listed beside it.
    Own,
    /// Everything but its purchased parts, which are listed beside it (an inseparable part in
    /// parts only).
    AllButPurchased,
}

/// What one of a row's parts weighs, or the assembly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mass {
    /// Not asked for ([`Request::mass`]).
    #[default]
    NotAsked,
    Grams(f64),
    Unknown(Unknown),
}

/// Why a mass isn't known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// Nothing in it has a body.
    NothingToWeigh,
    /// A body in it can't be measured, is open, or measures inside out (a negative volume).
    Unmeasurable,
    /// The definitions the row gathers (one part number) weigh differently.
    Differs,
}

/// The bodies that add to a mass and have no material it can be worked out with (#22084): the mass then
/// counts them at the default density, which says nothing of a real part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unmade {
    /// The first few by name ([`Unmade::NAMED`]), each with the material assigned to it, when there is one: the
    /// design hasn't got it, or it has no usable density.
    pub bodies: Vec<(String, Option<String>)>,
    /// How many more there are.
    pub more: usize,
    /// The materials assigned to all of them, each once; none when one of them has none at all.
    pub materials: Option<Vec<String>>,
}

impl Unmade {
    /// How many bodies are named.
    pub const NAMED: usize = 3;

    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }
}

/// A value of a row typed in by hand for its component, in place of the one worked out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Static {
    /// [`Row::materials`], from [`metadata::MATERIAL`](crate::metadata::MATERIAL).
    Material,
}

impl Static {
    /// The part property it is kept under, and its name in `assembly.bom`'s rows.
    pub fn key(self) -> &'static str {
        match self {
            Static::Material => crate::metadata::MATERIAL,
        }
    }
}

/// One row of a bill of materials view.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub(crate) key: RowKey,
    /// Its item number among the rows it is listed with: the one saved for it, else its position
    /// from 1 (the view not numbered yet) or the next number after the saved ones ([`numbers`]).
    pub item: u32,
    /// Its item number isn't saved yet.
    pub provisional: bool,
    /// Its item number is locked: a renumber keeps it.
    pub locked: bool,
    /// Another row listed with it has the same item number.
    pub duplicate: bool,
    pub bom_type: BomType,
    /// Its first definition places others.
    pub assembly: bool,
    /// What one of its parts stands for when weighed.
    pub(crate) stands_for: Holds,
    /// The definitions it gathers, by id (ascending), and their names, each once.
    pub components: Vec<u64>,
    pub names: Vec<String>,
    /// Its part properties: its first definition's part number (the one it gathers by), and the
    /// first description and revision its definitions give.
    pub part_number: String,
    pub description: String,
    pub revision: String,
    /// Its finish: the first of its definitions' finish properties, else the first free property
    /// named `finish` (what a part had before it was a property of its own).
    pub finish: String,
    /// The definitions' free properties; where several give one name, the first's.
    pub properties: BTreeMap<String, String>,
    /// The physical materials of what one of its parts stands for, each once, in body order: a
    /// part's own bodies'. A row that stands for an assembly (something placed inside it is weighed
    /// with it) shows the one material all of that shares, else none. A static material replaces
    /// them.
    pub materials: Vec<String>,
    /// Its values typed in by hand ([`Static`]). Where its definitions give different ones, the
    /// first's that gives one wins, as with its description.
    pub statics: Vec<Static>,
    /// How many are listed: in all, and in one of the row it is listed under (the assembly at the
    /// top). A placement of a part copied as bodies counts its copies too.
    pub count: u64,
    pub each: u64,
    /// What its placements add up to, when its definitions have quantities.
    pub quantity: Quantity,
    /// What those in one of the row it is listed under add up to, where there are several such
    /// parts; unknown when they differ. `None`: there is one, and `quantity` says it.
    pub each_quantity: Option<Quantity>,
    /// The placements it counts, by occurrence path from the assembly listed, in path order;
    /// empty unless the list was made with them (`list_with`).
    pub(crate) members: Vec<Vec<u64>>,
    pub mass: Mass,
    /// What one of it holds, listed under it: a folded part's contents as parts only lists them,
    /// or in all levels a subassembly's own rows.
    pub children: Vec<Row>,
}

/// The assembly as a whole.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Total {
    /// Every placement listed, children included, and each copy of a part copied as bodies.
    pub occurrences: u64,
    /// Its own bodies and all it holds but references, weighed from the design (with the rows'
    /// measurements), not added up from rows.
    pub mass: Mass,
}

/// Press-in hardware of the parts a list lists (#20112): how many of one kind, thread and length.
#[derive(Clone, Debug, PartialEq)]
pub struct HardwareCount {
    pub kind: crate::hardware_catalog::HardwareKind,
    /// The thread as written (`M3`).
    pub thread: String,
    /// A stud's or standoff's length (mm).
    pub length: Option<f64>,
    /// The catalogue part id (`nut.m3`).
    pub part: String,
    pub count: u64,
}

impl HardwareCount {
    /// Adds `times` of `one` to the entry of its kind, thread and length, or starts one.
    fn add(into: &mut Vec<HardwareCount>, one: &HardwareCount, times: u64) {
        let same = |c: &&mut HardwareCount| c.kind == one.kind && c.thread == one.thread && micrometres(c.length) == micrometres(one.length);
        match into.iter_mut().find(same) {
            Some(c) => c.count = c.count.saturating_add(times),
            None => into.push(HardwareCount { count: times, ..one.clone() }),
        }
    }

    /// Kind order, then thread by size (M3 before M10), then length.
    fn order(a: &HardwareCount, b: &HardwareCount) -> std::cmp::Ordering {
        let size = |t: &str| t.trim_start_matches(['M', 'm']).parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| (v * 1000.0) as i64);
        a.kind
            .cmp(&b.kind)
            .then_with(|| size(&a.thread).cmp(&size(&b.thread)))
            .then_with(|| a.thread.cmp(&b.thread))
            .then_with(|| micrometres(a.length).cmp(&micrometres(b.length)))
    }
}

/// A length to the micrometre, so that equal lengths gather.
fn micrometres(mm: Option<f64>) -> Option<i64> {
    mm.filter(|v| v.is_finite()).map(|v| (v * 1000.0).round() as i64)
}

/// The rows of one bill of materials view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bom {
    /// The assembly listed: a component, or 0 for the design.
    pub source: u64,
    /// By part number, rows without one after them by name, one part's rows by type (`list_order`);
    /// each row's children likewise. In a numbered view, by item number.
    pub rows: Vec<Row>,
    pub total: Total,
    /// Its item numbers are saved: it has been numbered ([`ItemNumbers`]).
    pub numbered: bool,
    /// Each member path, and where its row is (its position among the rows, then among each one's
    /// children): `row_of` reads it. Empty unless the list was made with its members.
    index: HashMap<Vec<u64>, Vec<usize>>,
}

/// Why a placement is counted in no row of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unlisted {
    /// No placement below the assembly listed has that path.
    NotFound,
    /// It counts as a reference, or is inside one: no bill of materials counts it.
    Reference,
    /// It has no row of its own and isn't part of what the row around it stands for: a phantom
    /// without bodies, a part a configuration switches off, or in parts only a subassembly listed
    /// through its parts, even inside a subassembly whose own bodies are a row (the assembly listed,
    /// an empty path, is none either).
    NoRow,
}

impl Bom {
    /// Every row, each followed by the rows listed under it (1, 1.1, 1.2, 2…), with its item
    /// numbers from the top (`[1, 2]` reads 1.2).
    pub fn rows_deep(&self) -> Vec<(Vec<u32>, &Row)> {
        let mut out = Vec::new();
        let mut stack: Vec<(Vec<u32>, &Row)> = self.rows.iter().rev().map(|r| (vec![r.item], r)).collect();
        while let Some((item, row)) = stack.pop() {
            for child in row.children.iter().rev() {
                let mut under = item.clone();
                under.push(child.item);
                stack.push((under, child));
            }
            out.push((item, row));
        }
        out
    }

    /// The row a placement is counted in, by its occurrence path from the assembly listed: the row
    /// that lists it, else the row of the part it is inside when it is part of what that row stands
    /// for ([`Tree::adds_to`]: a nut inside a purchased bolt is counted in the bolt's), else none.
    /// `tree` is the one the list was made from, with its members (`list_with`).
    pub(crate) fn row_of(&self, tree: &Tree, path: &[u64]) -> std::result::Result<(Vec<u32>, &Row), Unlisted> {
        if path.len() > MAX_PLACEMENT_DEPTH {
            return Err(Unlisted::NotFound);
        }
        let mut members = Vec::with_capacity(path.len());
        let mut component = self.source;
        for id in path {
            let placed = tree.contents(component).iter().find(|p| p.occurrence == *id).ok_or(Unlisted::NotFound)?;
            if placed.member.bom_type == BomType::Reference {
                return Err(Unlisted::Reference);
            }
            members.push(placed.member);
            component = placed.member.component;
        }
        // Each placement is in one row or none, so the longest member path it starts with is the row
        // it may count in; it does when everything below that row is part of what the row stands for.
        let found = (1..=path.len()).rev().find_map(|n| Some((n, self.index.get(path.get(..n)?)?)));
        let (n, at) = found.ok_or(Unlisted::NoRow)?;
        let (item, row) = self.row_at(at).ok_or(Unlisted::NoRow)?;
        let below = members.get(n..).unwrap_or_default();
        if below.iter().all(|m| tree.adds_to(row.stands_for, *m)) { Ok((item, row)) } else { Err(Unlisted::NoRow) }
    }

    /// The row at `at` (its position among the rows, then among each one's children), with its item
    /// numbers from the top.
    fn row_at(&self, at: &[usize]) -> Option<(Vec<u32>, &Row)> {
        let (first, rest) = at.split_first()?;
        let mut row = self.rows.get(*first)?;
        let mut item = vec![row.item];
        for &i in rest {
            row = row.children.get(i)?;
            item.push(row.item);
        }
        Some((item, row))
    }

    /// The item ("1.2") of the row a placement is counted in, by its occurrence path from the top of
    /// the design: a balloon's, which is cut to start below the assembly listed. A path that doesn't
    /// run through that assembly is [`Unlisted::NotFound`]; through one of its placements, whichever,
    /// it reads the same row. `tree` is as for `row_of`.
    pub fn item_of(&self, tree: &Tree, path: &[u64]) -> std::result::Result<String, Unlisted> {
        let below = tree.below(self.source, path).ok_or(Unlisted::NotFound)?;
        self.row_of(tree, below).map(|(item, _)| item_text(&item))
    }

    /// Where each member's row is, for `row_of`.
    fn index_members(&mut self) {
        let mut index = HashMap::new();
        let mut stack: Vec<(Vec<usize>, &Row)> = self.rows.iter().enumerate().map(|(i, r)| (vec![i], r)).collect();
        while let Some((at, row)) = stack.pop() {
            for member in &row.members {
                index.insert(member.clone(), at.clone());
            }
            for (i, child) in row.children.iter().enumerate() {
                let mut under = at.clone();
                under.push(i);
                stack.push((under, child));
            }
        }
        self.index = index;
    }
}

/// Item numbers as one reads them: `[1, 2]` is "1.2".
pub fn item_text(item: &[u32]) -> String {
    item.iter().map(u32::to_string).collect::<Vec<_>>().join(".")
}

/// The design's structure as bills of materials read it, looked up once, and what each
/// definition weighs, measured once for every list made from it. It reads one state of the
/// design: make another after a change.
pub struct Tree<'a> {
    doc: &'a Document,
    /// What each component places (by its id; 0 is the root), in occurrence order.
    children: HashMap<u64, Vec<Placed>>,
    components: HashMap<u64, &'a Component>,
    /// Each component's own bodies, in body order; a component that owns none isn't here. A part's
    /// copies counted in `copies` aren't here: they are more of it, not part of one.
    bodies: HashMap<u64, Vec<&'a ModelBody>>,
    /// How many more of each part every placement of it stands for: the whole copies of its bodies
    /// that body patterns and mirrors around it made ([`copied_parts`]). A part without any isn't here.
    copies: HashMap<u64, usize>,
    /// The components with a suppressed feature of their own in the timeline (before the marker).
    suppressing: HashSet<u64>,
    /// The subassemblies that suppressed links switch off ([`switched_off_assemblies`]).
    assemblies_off: HashSet<u64>,
    /// What one of each definition weighs, by what it stands for.
    weighed: BTreeMap<(u64, Holds), Weighed>,
    /// The materials of what one of each definition stands for, each once, in body order.
    made_of: BTreeMap<(u64, Holds), Vec<String>>,
    /// Every body here that has no material to weigh it by, with the one assigned to it ([`Unmade`]), once asked.
    unmade: Option<HashMap<&'a str, Option<&'a str>>>,
    /// What one placement of each definition with a quantity counts: `None` when it doesn't
    /// evaluate.
    amounts: HashMap<u64, Option<Amount>>,
    /// The state's flat patterns of sheet metal bodies, which say what press-in hardware a part has.
    sheets: &'a crate::SurfaceSheets,
}

/// The bodies a [`without_weighing`] read left unmeasured, each once, in the order they were met.
#[derive(Default)]
struct Left {
    keys: HashSet<usize>,
    bodies: Vec<ModelBody>,
}

thread_local! {
    /// Set while [`without_weighing`] runs on this thread.
    static LEFT: std::cell::RefCell<Option<Left>> = const { std::cell::RefCell::new(None) };
}

/// Puts back what [`LEFT`] held when it is dropped, also on a panic.
struct Restore(Option<Left>);

impl Drop for Restore {
    fn drop(&mut self) {
        LEFT.with(|left| *left.borrow_mut() = self.0.take());
    }
}

/// Runs `read` with no tree measuring a volume on this thread, and gives what it left: a body whose
/// volume isn't cached yet weighs as unmeasurable meanwhile, so what `read` shows of its mass is
/// what an unmeasurable body shows, and its material and the rest are read as ever. The window reads
/// a sheet this way and has [`measure_volumes`] measure the bodies left beside it (#36128).
pub fn without_weighing<R>(read: impl FnOnce() -> R) -> (R, Vec<ModelBody>) {
    let _restore = Restore(LEFT.with(|left| left.borrow_mut().replace(Left::default())));
    let out = read();
    let left = LEFT.with(|left| left.borrow_mut().take()).unwrap_or_default();
    (out, left.bodies)
}

/// Measures the volume of each of `bodies`, on as many threads as it helps ([`without_weighing`]'s
/// answer): the volume is kept by the body and shared by its clones, so what weighs them later
/// finds it measured. A body that can't be measured keeps that as its answer.
pub fn measure_volumes(bodies: &[ModelBody]) {
    solidcraft_kernel::for_each_on_threads(bodies, 16, |body| {
        if !solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled()) {
            let _ = body.volume();
        }
    });
}

/// Whether a [`without_weighing`] read runs on this thread.
fn weighing_left() -> bool {
    LEFT.with(|left| left.borrow().is_some())
}

/// Whether a [`without_weighing`] read runs on this thread, in which case `body` is noted as left.
fn left_unmeasured(body: &ModelBody) -> bool {
    LEFT.with(|left| {
        let mut left = left.borrow_mut();
        let Some(left) = left.as_mut() else { return false };
        if left.keys.insert(body.volume_key()) {
            left.bodies.push(body.clone());
        }
        true
    })
}

/// One occurrence: its id, and the component it places with the type it counts as there.
#[derive(Clone, Copy, Debug)]
struct Placed {
    occurrence: u64,
    member: Member,
}

/// What one of a component weighs: grams, and how many bodies that is (none: nothing to weigh).
/// `None` when a body in it can't be measured, or measures inside out.
type Weighed = Option<(f64, usize)>;

type FaceOverrides<'a> = HashMap<&'a str, Vec<&'a crate::appearance::FaceLook>>;

/// Whether `copy` is physically and visually the same part as `seed` for bill-of-materials
/// counting: same material (and therefore density), same mass given or left out (`body.mass`), same
/// body and face appearance overrides, same body-offset volume scale, and same sheet perforations and
/// press-in hardware.
fn same_copy_as_seed<'a>(
    doc: &'a Document,
    creators: &crate::document::BodyCreators<'a>,
    face_overrides: &std::cell::OnceCell<FaceOverrides<'a>>,
    sheets: &crate::SurfaceSheets,
    copy: &ModelBody,
    seed: &ModelBody,
) -> bool {
    // Material determines both the listed material name and `Document::density`.
    if doc.body_material_with(&copy.name, creators) != doc.body_material_with(&seed.name, creators) {
        return false;
    }
    if doc.adds_mass(&copy.name) != doc.adds_mass(&seed.name) || doc.body_mass(&copy.name) != doc.body_mass(&seed.name) {
        return false;
    }
    if doc.appearances.bodies.get(&copy.name) != doc.appearances.bodies.get(&seed.name) {
        return false;
    }
    let scale = |body: &ModelBody| doc.model_body_offset(body).map_or(1.0, crate::mat_volume_scale);
    if !same_mass(scale(copy), scale(seed)) {
        return false;
    }
    if !doc.appearances.faces.is_empty() {
        let by_body = face_overrides.get_or_init(|| doc.face_overrides_by_body());
        if by_body.contains_key(copy.definition_name()) || by_body.contains_key(seed.definition_name()) {
            let copy_looks: Vec<crate::appearance::Look> = doc.authored_face_colors(copy).into_iter().map(|(_, look)| look).collect();
            let mut seed_looks: Vec<crate::appearance::Look> = doc.authored_face_colors(seed).into_iter().map(|(_, look)| look).collect();
            if copy_looks.len() != seed_looks.len() {
                return false;
            }
            for look in &copy_looks {
                let Some(pos) = seed_looks.iter().position(|other| other == look) else {
                    return false;
                };
                seed_looks.swap_remove(pos);
            }
        }
    }
    if !sheets.is_empty() {
        let perforation_volume = |name: &str| {
            sheets
                .iter()
                .find(|sheet| sheet.body == name && !sheet.perforations.is_empty())
                .map(|sheet| crate::sheet_surface_perforation::hole_masses(sheet).ok().map(|holes| holes.iter().map(|h| h.volume).sum::<f64>()))
        };
        let same_perforations = match (perforation_volume(&copy.name), perforation_volume(&seed.name)) {
            (None, None) => true,
            (Some(Some(a)), Some(Some(b))) => same_mass(a, b),
            _ => false,
        };
        if !same_perforations {
            return false;
        }
        let hardware = |name: &str| {
            let mut out = Vec::new();
            for sheet in sheets.iter().filter(|s| s.body == name) {
                for h in sheet.hardware_holes() {
                    let one = HardwareCount { kind: h.kind, thread: h.thread.clone(), length: h.length, part: h.part.clone(), count: 1 };
                    HardwareCount::add(&mut out, &one, 1);
                }
            }
            out.sort_by(HardwareCount::order);
            out
        };
        if hardware(&copy.name) != hardware(&seed.name) {
            return false;
        }
    }
    true
}

/// How far apart two solids of one shape can measure, relative to their size: each number is the
/// kernel's own, good to its measuring accuracy. Equal parts cut and turned on their own came within
/// 1e-12 (2026-12-29); a 4 mm hole set 2 mm further out in a plate 1 m long changes one radius by 5e-8.
const SAME_SHAPE: f64 = 2.0 * cad_geom::expected_measure::MEASURE_ACCURACY;

/// The same for their areas, relative. Where drills cross, the area of equal parts came out up to
/// 5e-8 apart.
const SAME_AREA: f64 = 1e-6;

/// Whether two bodies have one shape, by numbers that are the same wherever a body is and however it
/// is turned: volume, area and the spread of the material about its centre ([`ModelBody::radii`]).
/// Each is measured once for the model, in one integration. A body and its mirror image have the same
/// numbers ([`its_own_mirror_image`] tells those). A surface body encloses nothing to compare, so it
/// goes by its area, and a mesh body by volume and area. Bodies that can't be measured are not known
/// to be the same.
fn same_shape(a: &ModelBody, b: &ModelBody) -> bool {
    let within = |a: f64, b: f64, accuracy: f64| (a - b).abs() <= accuracy * a.abs().max(b.abs());
    let solid = a.is_closed();
    if solid != b.is_closed() {
        return false;
    }
    // First, as a design opened from a file has the volumes at hand.
    if solid && !a.volume().zip(b.volume()).is_some_and(|(a, b)| within(a, b, SAME_SHAPE)) {
        return false;
    }
    let (Ok(measured_a), Ok(measured_b)) = (a.measure(), b.measure()) else { return false };
    if !within(measured_a.area, measured_b.area, SAME_AREA) {
        return false;
    }
    if !solid {
        return true;
    }
    match (a.radii(), b.radii()) {
        (Some(a), Some(b)) => {
            let size = a.iter().chain(&b).copied().fold(0.0, f64::max);
            a.iter().zip(&b).all(|(a, b)| (a - b).abs() <= SAME_SHAPE * size)
        }
        (None, None) => true,
        _ => false,
    }
}

/// Where in the timeline each body of `state` was last made or changed, by name, and each feature's
/// place there.
fn last_changes<'a>(doc: &Document, state: &'a ModelState) -> (HashMap<&'a str, usize>, HashMap<u64, usize>) {
    let order: HashMap<u64, usize> = doc.features.iter().enumerate().map(|(at, f)| (f.id, at)).collect();
    let made = state.bodies.iter().map(|b| (b.feature, b.name.as_str()));
    let changed = state.feature_bodies.iter().flat_map(|(id, names)| names.iter().map(move |name| (*id, name.as_str())));
    let mut last: HashMap<&str, usize> = HashMap::new();
    for (id, name) in made.chain(changed) {
        if let Some(&at) = order.get(&id) {
            let kept = last.entry(name).or_insert(at);
            *kept = at.max(*kept);
        }
    }
    (last, order)
}

/// Whether the part made of `seeds` (its own bodies, in its frame) is its own mirror image: symmetric
/// about one of the mid-planes of its frame, as the kernel decides on its exact faces
/// ([`crate::occurrence_mirror::symmetric_about`]). Its mirror image anywhere is then the part moved,
/// not its other hand. A part the kernel cannot decide (a mesh body) is not.
fn its_own_mirror_image<'a>(doc: &Document, seeds: impl Iterator<Item = &'a ModelBody>) -> bool {
    use crate::occurrence_mirror::{ComponentShape, mid_plane, symmetric_about};
    let shape = ComponentShape::new(seeds.map(|b| (&b.body, doc.model_body_offset(b).copied().unwrap_or(crate::IDENTITY))));
    !shape.is_empty() && (0..3).any(|axis| mid_plane(&shape, axis).is_some_and(|pl| symmetric_about(&shape, &pl)))
}

/// The parts that body patterns and mirrors in an assembly around them copied through a placement,
/// each copy joining the part itself (it does when the part and what holds it are placed once): a
/// bolt placed once and repeated as bodies is that many bolts. For each, how many whole copies there
/// are, every one of its own bodies copied that often and matching its seed physically and visually
/// ([`same_copy_as_seed`]) and in shape; those copies come off `bodies`, so one of the part weighs and
/// is made of what one part is. A copy that no feature changed since it was made, nor its seed, has its
/// seed's shape; only the others are measured ([`same_shape`]). A mirror image is the other hand of
/// the part, so it counts only when the part is its own mirror image ([`its_own_mirror_image`]); an
/// image of an image is the part's own hand again. Left as they are: a part whose bodies were copied
/// unevenly or given a per-copy override (material, mass, appearance, offset scale, or sheet extras)
/// or a change to one copy's shape, a handed part's mirror images (a left and a right bracket are two
/// parts), copies the part's own features made (a part of several bodies), copies that joined another
/// component, and components that place others.
fn copied_parts<'a>(
    doc: &'a Document,
    children: &HashMap<u64, Vec<Placed>>,
    bodies: &mut HashMap<u64, Vec<&'a ModelBody>>,
    state: &'a ModelState,
) -> HashMap<u64, usize> {
    let mut copies = HashMap::new();
    // A copy that joined another component than its feature's is transferred there.
    if !bodies.values().flatten().any(|b| b.transferred) {
        return copies;
    }
    let creators = crate::document::BodyCreators::indexed(doc);
    let face_overrides = std::cell::OnceCell::new();
    let (last_change, order) = last_changes(doc, state);
    // The component an occurrence path from the root leads to.
    let leads_to = |path: &[u64]| {
        let step = |at: u64, id: &u64| children.get(&at)?.iter().find(|p| p.occurrence == *id).map(|p| p.member.component);
        path.iter().try_fold(0u64, step)
    };
    for (&part, own) in bodies.iter_mut() {
        if part == 0 || children.contains_key(&part) || !own.iter().any(|b| b.transferred) {
            continue;
        }
        // Each copy of the part's bodies made through its placement, with the seed it was copied from,
        // whether a mirror made it, and whether both are still as they were then.
        let seeds: HashMap<&'a str, (&'a str, bool, bool)> = own
            .iter()
            .copied()
            .filter(|b| b.transferred)
            .filter_map(|b| {
                let (f, seed, path) = creators.placed_copy_source(&b.name)?;
                let mirrored = matches!(f.kind, crate::FeatureKind::Mirror { .. });
                let changed_at = |name: &str| last_change.get(name).copied();
                let as_made = order.get(&f.id).is_some_and(|&made| changed_at(&b.name) == Some(made) && changed_at(seed).is_some_and(|at| at < made));
                (f.component != part && leads_to(path) == Some(part)).then_some((b.name.as_str(), (seed, mirrored, as_made)))
            })
            .collect();
        if seeds.is_empty() {
            continue;
        }
        let by_name: HashMap<&'a str, &'a ModelBody> = own.iter().copied().map(|b| (b.name.as_str(), b)).collect();
        // How many copies each of its own bodies has: a copy of a copy is one of the body first copied.
        let mut per_body: HashMap<&'a str, usize> =
            own.iter().copied().map(|b| b.name.as_str()).filter(|n| !seeds.contains_key(*n)).map(|n| (n, 0)).collect();
        let mut whole = true;
        // Whether a copy is the part's other hand: an odd number of mirrors made it.
        let mut opposite_hand = false;
        // The copies that changed since they were made, or whose seed did, each with its seed.
        let mut changed: Vec<(&ModelBody, &ModelBody)> = Vec::new();
        for &copy in seeds.keys() {
            let (mut from, mut odd, mut as_seed) = (copy, false, true);
            for _ in 0..seeds.len() {
                match seeds.get(from) {
                    Some(&(seed, mirrored, as_made)) => {
                        from = seed;
                        odd ^= mirrored;
                        as_seed &= as_made;
                    }
                    None => break,
                }
            }
            opposite_hand |= odd;
            let (Some(n), Some(&copy_body), Some(&seed_body)) = (per_body.get_mut(from), by_name.get(copy), by_name.get(from)) else {
                whole = false;
                break;
            };
            if !same_copy_as_seed(doc, &creators, &face_overrides, &state.surface_sheets, copy_body, seed_body) {
                whole = false;
                break;
            }
            if !as_seed {
                changed.push((copy_body, seed_body));
            }
            *n += 1;
        }
        let mut counts = per_body.values().copied();
        let Some(n) = counts.next() else { continue };
        if whole && n > 0 && counts.all(|m| m == n) {
            if opposite_hand && !its_own_mirror_image(doc, own.iter().copied().filter(|b| !seeds.contains_key(b.name.as_str()))) {
                continue;
            }
            // Last, as only this measures bodies.
            let same = solidcraft_kernel::map_on_threads(&changed, 16, |(copy, seed)| same_shape(copy, seed));
            if same.iter().any(|same| *same != Some(true)) {
                continue;
            }
            own.retain(|b| !seeds.contains_key(b.name.as_str()));
            copies.insert(part, n);
        }
    }
    copies
}

/// The features suppressed before the marker.
fn suppressed_features(doc: &Document) -> impl Iterator<Item = &crate::Feature> + '_ {
    doc.features.iter().take(doc.marker.unwrap_or(usize::MAX)).filter(|f| f.suppressed)
}

/// The links whose own feature is suppressed, by the linked component: nothing of the linked design
/// is in the model.
fn suppressed_links(doc: &Document) -> impl Iterator<Item = (u64, &crate::DesignLink)> + '_ {
    suppressed_features(doc)
        .filter_map(|f| doc.links.get_key_value(&f.component).filter(|(_, link)| link.feature == f.id))
        .map(|(id, link)| (*id, link))
}

/// The component of each suppressed feature before the marker, including those in linked designs.
/// A link brings in its parts without their timelines, so it records these ids when it reads the
/// design; a link that is itself suppressed suppresses every component it brought in. As with local
/// parts, only a leaf without bodies is switched off in the bill of materials, and a subassembly of
/// a suppressed link ([`switched_off_assemblies`]).
pub fn suppressing_components(doc: &Document) -> impl Iterator<Item = u64> + '_ {
    let own = suppressed_features(doc).map(|f| f.component);
    let linked = doc
        .links
        .values()
        .filter_map(|link| link.tree.as_ref())
        .flat_map(|tree| tree.suppressing.iter().flatten().filter_map(move |id| tree.components.get(id).copied()));
    let whole = suppressed_links(doc).filter_map(|(_, link)| link.tree.as_ref()).flat_map(|tree| tree.components.values().copied());
    own.chain(linked).chain(whole)
}

/// The subassemblies that suppressed links switch off: the linked component and those inside it,
/// each without bodies of its own and placing only what is switched off too. One that also holds a
/// part this design put there still counts, and so does what it is placed in.
fn switched_off_assemblies(
    doc: &Document,
    children: &HashMap<u64, Vec<Placed>>,
    bodies: &HashMap<u64, Vec<&ModelBody>>,
    suppressing: &HashSet<u64>,
) -> HashSet<u64> {
    let linked =
        suppressed_links(doc).flat_map(|(top, link)| std::iter::once(top).chain(link.tree.iter().flat_map(|tree| tree.components.values().copied())));
    let mut off: HashSet<u64> = linked.filter(|id| children.contains_key(id) && !bodies.contains_key(id)).collect();
    let mut parents: HashMap<u64, HashSet<u64>> = HashMap::new();
    let mut counted: Vec<u64> = Vec::new();
    for &id in &off {
        for placed in children.get(&id).into_iter().flatten() {
            let part = placed.member.component;
            parents.entry(part).or_default().insert(id);
            let part_off = !children.contains_key(&part) && !bodies.contains_key(&part) && suppressing.contains(&part);
            if !part_off && !off.contains(&part) {
                counted.push(part);
            }
        }
    }
    // What counts makes each subassembly around it count.
    while let Some(id) = counted.pop() {
        counted.extend(parents.get(&id).into_iter().flatten().copied().filter(|parent| off.remove(parent)));
    }
    off
}

impl<'a> Tree<'a> {
    /// The structure of `doc` with the bodies of `state`, its evaluated model.
    pub fn new(doc: &'a Document, state: &'a ModelState) -> Tree<'a> {
        let mut children: HashMap<u64, Vec<Placed>> = HashMap::new();
        let inactive = doc.inactive_pattern_occurrences();
        for (o, bom_type) in doc.occurrences.iter().zip(doc.occurrence_bom_types()) {
            if inactive.contains(&o.id) {
                continue;
            }
            children.entry(o.parent).or_default().push(Placed { occurrence: o.id, member: Member { component: o.component, bom_type } });
        }
        let mut components: HashMap<u64, &Component> = HashMap::new();
        for c in &doc.components {
            components.entry(c.id).or_insert(c);
        }
        let mut bodies: HashMap<u64, Vec<&ModelBody>> = HashMap::new();
        for (body, owner) in state.bodies.iter().zip(doc.model_body_components(state)) {
            bodies.entry(owner).or_default().push(body);
        }
        let copies = copied_parts(doc, &children, &mut bodies, state);
        let suppressing = suppressing_components(doc).collect();
        let assemblies_off = switched_off_assemblies(doc, &children, &bodies, &suppressing);
        let values = std::cell::OnceCell::new();
        let amounts = components.values().filter_map(|c| Some((c.id, quantity::amount_in(doc, &values, c.metadata.bom_quantity()?).ok()))).collect();
        Tree {
            doc,
            children,
            components,
            bodies,
            copies,
            suppressing,
            assemblies_off,
            weighed: BTreeMap::new(),
            made_of: BTreeMap::new(),
            unmade: None,
            amounts,
            sheets: &state.surface_sheets,
        }
    }

    /// Component `id` is a part a configuration switches off (it places nothing and has no bodies,
    /// and a feature of its own is suppressed), or a subassembly a suppressed link does. Lists leave
    /// it out unless they ask for it ([`Request::suppressed_parts`]).
    fn switched_off(&self, id: u64) -> bool {
        self.assemblies_off.contains(&id) || !self.children.contains_key(&id) && !self.bodies.contains_key(&id) && self.suppressing.contains(&id)
    }

    /// How many parts one placement of component `id` stands for: one, and one more for each whole
    /// copy of its bodies ([`copied_parts`]).
    fn per_placement(&self, id: u64) -> usize {
        self.copies.get(&id).map_or(1, |n| n.saturating_add(1))
    }

    /// The row of a design that places nothing but has bodies of its own (a single part, #19883),
    /// when `request` lists the design: the design is the part. A design that places components
    /// lists those, as its own bodies belong to no row there.
    fn design_row(&self, request: &Request) -> Option<Row> {
        if request.source != 0 || !self.children.is_empty() || self.own_bodies(0).is_empty() {
            return None;
        }
        let member = Member { component: 0, bom_type: BomType::Normal };
        let metadata = &self.doc.metadata;
        Some(Row {
            key: RowKey { parents: Vec::new(), member },
            item: 1,
            provisional: true,
            locked: false,
            duplicate: false,
            bom_type: member.bom_type,
            assembly: false,
            stands_for: Holds::All,
            components: vec![0],
            names: vec![self.doc.name.clone()],
            part_number: metadata.part_number().unwrap_or_default().to_string(),
            description: metadata.description().unwrap_or_default().to_string(),
            revision: metadata.revision().unwrap_or_default().to_string(),
            finish: metadata.finish().unwrap_or_default().to_string(),
            properties: BTreeMap::new(),
            // Filled in by `name_materials`.
            materials: Vec::new(),
            statics: Vec::new(),
            count: 1,
            each: 1,
            quantity: quantity::add_up(std::iter::once(self.amounts.get(&0))),
            each_quantity: None,
            members: Vec::new(),
            mass: Mass::NotAsked,
            children: Vec::new(),
        })
    }

    /// What a component places.
    fn contents(&self, id: u64) -> &[Placed] {
        self.children.get(&id).map_or(&[], Vec::as_slice)
    }

    /// What of `path`, from the top of the design, runs below `source`'s first placement on it.
    fn below<'p>(&self, source: u64, path: &'p [u64]) -> Option<&'p [u64]> {
        if source == 0 {
            return Some(path);
        }
        let mut component = 0;
        for (i, id) in path.iter().enumerate() {
            component = self.contents(component).iter().find(|p| p.occurrence == *id)?.member.component;
            if component == source {
                return path.get(i + 1..);
            }
        }
        None
    }

    /// A placement of `member` inside a part is part of what the part stands for as `holds` says (see
    /// `adds`). A part switched off isn't, whatever the list shows: it weighs nothing, and its static
    /// material names nothing. What a row weighs and is made of, and the row a placement below it
    /// counts in ([`Bom::row_of`]), all follow this.
    fn adds_to(&self, holds: Holds, member: Member) -> bool {
        adds(holds, member.bom_type) && !self.switched_off(member.component)
    }

    /// The components placed in `id` that are part of what `id` stands for as `holds` says
    /// ([`Tree::adds_to`]), one for each placement, with the type each counts as there.
    fn adding(&self, id: u64, holds: Holds) -> Vec<Member> {
        self.contents(id).iter().map(|p| p.member).filter(|m| self.adds_to(holds, *m)).collect()
    }

    /// The static material typed in for a component (0: the design), if any.
    fn static_material(&self, id: u64) -> Option<&'a str> {
        match id {
            // The design: a single part holds its own.
            0 => self.doc.metadata.material(),
            _ => self.components.get(&id).and_then(|c| c.metadata.material()),
        }
    }

    fn own_bodies(&self, id: u64) -> &[&'a ModelBody] {
        self.bodies.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The component the placement at occurrence `path`, from `source`, is of: `None` when the path
    /// runs through nothing, or is too deep.
    fn component_at(&self, source: u64, path: &[u64]) -> Option<u64> {
        if path.len() > MAX_PLACEMENT_DEPTH {
            return None;
        }
        let mut component = source;
        for id in path {
            component = self.contents(component).iter().find(|p| p.occurrence == *id)?.member.component;
        }
        Some(component)
    }

    /// The press-in hardware of the parts `list` lists (#20112): the mounting holes each listed
    /// part's sheet bodies still have, one for each hole, times the part's placements in the list
    /// (each its typed number of pieces), gathered by kind, thread and length, in that order. A
    /// hole a later feature cut away is none.
    pub fn press_in_hardware(&self, list: &Bom) -> Vec<HardwareCount> {
        let mut found: Vec<HardwareCount> = Vec::new();
        let mut per_part: HashMap<u64, Vec<HardwareCount>> = HashMap::new();
        for (_, row) in list.rows_deep() {
            // The placements by their components: each is a part the row counts, as many times as it is
            // placed, and once more for each copy of it.
            let mut placed: BTreeMap<u64, u64> = BTreeMap::new();
            for path in &row.members {
                if let Some(component) = self.component_at(list.source, path) {
                    let parts = placed.entry(component).or_default();
                    *parts = parts.saturating_add(self.per_placement(component) as u64);
                }
            }
            if placed.is_empty()
                && let Some(first) = row.components.first()
            {
                placed.insert(*first, row.count);
            }
            for (component, placements) in placed {
                // A placement of a part typed as a whole number of pieces is that many parts, as
                // its row counts it; a length or a part fraction leaves it one.
                let pieces = match self.amounts.get(&component) {
                    Some(Some(Amount::Pieces(n))) if n.fract() == 0.0 => *n as u64,
                    _ => 1,
                };
                let times = placements.saturating_mul(pieces);
                let own = per_part.entry(component).or_insert_with(|| self.hardware_of(component));
                for one in own.iter() {
                    HardwareCount::add(&mut found, one, one.count.saturating_mul(times));
                }
            }
        }
        found.sort_by(HardwareCount::order);
        found
    }

    /// The press-in hardware one of component `id` holds, one entry for each kind, thread and length.
    fn hardware_of(&self, id: u64) -> Vec<HardwareCount> {
        let mut out: Vec<HardwareCount> = Vec::new();
        for body in self.own_bodies(id) {
            for sheet in self.sheets.iter().filter(|s| s.body == body.name) {
                for h in sheet.hardware_holes() {
                    let one = HardwareCount { kind: h.kind, thread: h.thread.clone(), length: h.length, part: h.part.clone(), count: 1 };
                    HardwareCount::add(&mut out, &one, 1);
                }
            }
        }
        out
    }

    /// What a row of `member` gathers by: its part number when `group` asks for that and it has
    /// one, else its definition. `None` for a damaged file's occurrence of a component that isn't
    /// there, which has no row.
    fn part(&self, member: Member, group: Group) -> Option<Part<'a>> {
        let c: &'a Component = self.components.get(&member.component)?;
        Some(match c.metadata.part_number() {
            Some(pn) if group == Group::PartNumber => Part::Number(pn),
            _ => Part::Definition(member.component),
        })
    }

    /// The rows of one level: the placements `at` (positions in `entries`), gathered as `group`
    /// says, listed under the rows `parents` names, `per` of them in all (1 for the assembly).
    /// The rows under these are gathered as `under` says.
    #[allow(clippy::too_many_arguments)]
    fn level(&self, listing: &Listing, paths: &mut [Vec<u64>], at: &[usize], group: Group, under: Group, parents: &[Member], per: u64) -> Vec<Row> {
        let mut grouped: BTreeMap<GroupKey<'a>, Vec<usize>> = BTreeMap::new();
        for &i in at {
            let Some(entry) = listing.entries.get(i) else { continue };
            let Some(part) = self.part(entry.member, group) else { continue };
            let kit = listing.kits.get(i).copied().unwrap_or_default();
            grouped.entry(GroupKey { part, bom_type: entry.member.bom_type, kit }).or_default().push(i);
        }
        let mut rows: Vec<Row> = grouped.values().filter_map(|members| self.row(listing, paths, members, under, parents, per)).collect();
        rows.sort_by(list_order);
        for (item, row) in (1..).zip(&mut rows) {
            row.item = item;
        }
        rows
    }

    /// Each entry's kit, as a number: what it holds as its row's children read it, to any depth.
    /// Two entries have the same kit when what they hold is the same parts (by part number, else
    /// definition), counted as the same types, each holding the same again all the way down. One
    /// pass from the last entry back: an entry's children come after it, so theirs are known first.
    fn kits(&self, entries: &[Entry], kids: &[Vec<usize>]) -> Vec<u32> {
        let mut kit_ids: HashMap<Vec<u32>, u32> = HashMap::new();
        let mut placed_ids: HashMap<(Option<Part<'a>>, BomType, u32), u32> = HashMap::new();
        // Each entry as a child reads: its part, its type and its own kit.
        let mut placed = vec![0u32; entries.len()];
        let mut kits = vec![0u32; entries.len()];
        for (i, entry) in entries.iter().enumerate().rev() {
            // A child that stands for several parts is held as many times.
            let mut held: Vec<u32> = Vec::new();
            for &k in kids.get(i).into_iter().flatten() {
                if let (Some(&p), Some(child)) = (placed.get(k), entries.get(k)) {
                    held.extend(std::iter::repeat_n(p, self.per_placement(child.member.component)));
                }
            }
            held.sort_unstable();
            let next = kit_ids.len() as u32;
            let kit = *kit_ids.entry(held).or_insert(next);
            let next = placed_ids.len() as u32;
            let key = (self.part(entry.member, Group::PartNumber), entry.member.bom_type, kit);
            if let (Some(k), Some(p)) = (kits.get_mut(i), placed.get_mut(i)) {
                *k = kit;
                *p = *placed_ids.entry(key).or_insert(next);
            }
        }
        kits
    }

    /// One row: the placements `members` (positions in `entries`) of one part, type and kit, with
    /// the rows under it gathered as `under` says. Their `paths` (when the list keeps them) move into
    /// the row: each placement is in one row.
    #[allow(clippy::too_many_arguments)]
    fn row(&self, listing: &Listing, paths: &mut [Vec<u64>], members: &[usize], under: Group, parents: &[Member], per: u64) -> Option<Row> {
        let listed: Vec<&Entry> = members.iter().filter_map(|&i| listing.entries.get(i)).collect();
        let first = listed.first()?;
        let mut components: Vec<u64> = listed.iter().map(|e| e.member.component).collect();
        components.sort_unstable();
        components.dedup();
        let member = Member { component: *components.first()?, bom_type: first.member.bom_type };
        // A placement whose part was copied as bodies counts each copy too, and adds its quantity once
        // for each.
        let amounts = |e: &&Entry| std::iter::repeat_n(self.amounts.get(&e.member.component), self.per_placement(e.member.component));
        let count = listed.iter().map(|e| self.per_placement(e.member.component) as u64).fold(0u64, u64::saturating_add);
        let mut taken: Vec<Vec<u64>> = members.iter().filter_map(|&i| paths.get_mut(i).map(std::mem::take)).filter(|p| !p.is_empty()).collect();
        taken.sort_unstable();
        // What one of it holds is listed under it.
        let inside: Vec<usize> = members.iter().flat_map(|&i| listing.kids.get(i).into_iter().flatten().copied()).collect();
        let mut chain = parents.to_vec();
        chain.push(member);
        let quantity = quantity::add_up(listed.iter().flat_map(amounts));
        let each_quantity = (per > 1).then(|| {
            let mut by_parent: BTreeMap<Option<usize>, Vec<Option<&Option<Amount>>>> = BTreeMap::new();
            for e in &listed {
                by_parent.entry(e.kit).or_default().extend(amounts(e));
            }
            quantity::in_one(quantity, by_parent.into_values())
        });
        let mut row = Row {
            key: RowKey { parents: parents.to_vec(), member },
            item: 0,
            provisional: true,
            locked: false,
            duplicate: false,
            bom_type: member.bom_type,
            assembly: self.children.get(&member.component).is_some_and(|placed| !placed.is_empty()),
            stands_for: first.holds,
            // Filled in by `name_materials`, which reads each definition once.
            materials: Vec::new(),
            statics: Vec::new(),
            components,
            names: Vec::new(),
            part_number: String::new(),
            description: String::new(),
            revision: String::new(),
            finish: String::new(),
            properties: BTreeMap::new(),
            count,
            // Rows with different kits are different rows, to any depth, so every part of the parent
            // row holds as many.
            each: count / per.max(1),
            quantity,
            each_quantity,
            members: taken,
            mass: Mass::NotAsked,
            children: self.level(listing, paths, &inside, under, under, &chain, count),
        };
        for (i, c) in row.components.iter().filter_map(|id| self.components.get(id)).enumerate() {
            let m = &c.metadata;
            if i == 0 {
                row.part_number = m.part_number().unwrap_or_default().to_string();
            }
            if !row.names.contains(&c.name) {
                row.names.push(c.name.clone());
            }
            if row.description.is_empty() {
                row.description = m.description().unwrap_or_default().to_string();
            }
            if row.revision.is_empty() {
                row.revision = m.revision().unwrap_or_default().to_string();
            }
            for (k, v) in &c.properties {
                row.properties.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        // A finish property wins over a free property of that name, whichever definition has it.
        row.finish = row
            .components
            .iter()
            .filter_map(|id| self.components.get(id))
            .find_map(|c| c.metadata.finish())
            .map(str::to_string)
            .or_else(|| row.properties.get(crate::metadata::FINISH).filter(|f| !f.is_empty()).cloned())
            .unwrap_or_default();
        Some(row)
    }

    /// Each row's materials, and its children's (Cameron, 2026-10-23): a part lists its own bodies';
    /// a row that stands for an assembly shows a material only when everything it stands for
    /// shares it, so a frame of steel and aluminium parts reads blank and a bought bearing of steel
    /// parts reads steel. A static material, the first its definitions give, replaces that.
    fn name_materials(&mut self, rows: &mut [Row]) -> Result<()> {
        for row in rows {
            self.name_materials(&mut row.children)?;
            let typed_in = row.components.iter().find_map(|&id| self.static_material(id));
            if let Some(material) = typed_in {
                row.materials = vec![material.to_string()];
                row.statics.push(Static::Material);
                continue;
            }
            let mut names: Vec<String> = Vec::new();
            let mut assembly = false;
            for &c in &row.components {
                assembly |= row.stands_for != Holds::Own && !self.adding(c, row.stands_for).is_empty();
                for name in self.made_of(c, row.stands_for, 0)? {
                    push_once(&mut names, name);
                }
            }
            row.materials = if assembly && names.len() > 1 { Vec::new() } else { names };
        }
        Ok(())
    }

    /// The materials of what one of `id` stands for as `holds` says, each once, in body order: the
    /// bodies `weigh` weighs. A static material stands for all of a part placed inside it, and for
    /// a phantom's own bodies only (a phantom's row is its own bodies, so what it holds keeps its
    /// own). Each definition is read once for each kind of row; `depth` bounds the walk below a
    /// definition not read yet.
    fn made_of(&mut self, id: u64, holds: Holds, depth: usize) -> Result<Vec<String>> {
        if let Some(names) = self.made_of.get(&(id, holds)) {
            return Ok(names.clone());
        }
        if depth > MAX_PLACEMENT_DEPTH {
            return Err(too_big());
        }
        let mut names: Vec<String> = Vec::new();
        match self.static_material(id) {
            Some(material) if !self.own_bodies(id).is_empty() => push_once(&mut names, material.to_string()),
            Some(_) => {}
            None => {
                for body in self.own_bodies(id) {
                    push_once(&mut names, self.doc.body_material(&body.name));
                }
            }
        }
        if holds != Holds::Own {
            for child in self.adding(id, holds) {
                match self.static_material(child.component) {
                    Some(material) if child.bom_type != BomType::Phantom => push_once(&mut names, material.to_string()),
                    _ => {
                        for name in self.made_of(child.component, holds, depth + 1)? {
                            push_once(&mut names, name);
                        }
                    }
                }
            }
        }
        self.made_of.insert((id, holds), names.clone());
        Ok(names)
    }

    /// Measure the volumes of every uncached body reachable from `seeds` in parallel so that
    /// [`Tree::weigh`] reads warm caches in deterministic tree order.
    fn warm_volumes(&self, seeds: &[(u64, Holds)]) {
        if weighing_left() {
            return;
        }
        let mut visited: HashSet<(u64, Holds)> = HashSet::new();
        let mut stack: Vec<(u64, Holds, usize)> = Vec::new();
        for &(id, holds) in seeds {
            if !self.weighed.contains_key(&(id, holds)) && visited.insert((id, holds)) {
                stack.push((id, holds, 0));
            }
        }
        let mut seen_bodies: HashSet<usize> = HashSet::new();
        let mut cold: Vec<&ModelBody> = Vec::new();
        while let Some((id, holds, depth)) = stack.pop() {
            if depth > MAX_PLACEMENT_DEPTH {
                continue;
            }
            if holds == Holds::Own {
                for &body in self.own_bodies(id) {
                    if !body.has_cached_volume() && seen_bodies.insert(std::ptr::from_ref(body) as usize) {
                        cold.push(body);
                    }
                }
            } else {
                if !self.weighed.contains_key(&(id, Holds::Own)) && visited.insert((id, Holds::Own)) {
                    stack.push((id, Holds::Own, depth));
                }
                for child in self.adding(id, holds) {
                    if !self.weighed.contains_key(&(child.component, holds)) && visited.insert((child.component, holds)) {
                        stack.push((child.component, holds, depth + 1));
                    }
                }
            }
        }
        if cold.len() > 1 {
            solidcraft_kernel::for_each_on_threads(&cold, 16, |body| {
                if !solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled()) {
                    let _ = body.volume();
                }
            });
        }
    }

    /// Each row's mass, and its children's.
    fn weigh_rows(&mut self, rows: &mut [Row]) -> Result<()> {
        for row in rows {
            let weighed = row.components.iter().map(|&c| self.weigh(c, row.stands_for, 0)).collect::<Result<Vec<Weighed>>>()?;
            row.mass = agree(&weighed);
            self.weigh_rows(&mut row.children)?;
        }
        Ok(())
    }

    /// One of `id` as `holds` says: its own bodies, and of what is placed inside it everything that
    /// adds to it (see `adds`). Where a part is placed doesn't change what it weighs, so each
    /// definition is weighed once for each kind of row and each body measured once. `depth` bounds
    /// the walk below a definition not weighed yet.
    fn weigh(&mut self, id: u64, holds: Holds, depth: usize) -> Result<Weighed> {
        if let Some(&weighed) = self.weighed.get(&(id, holds)) {
            return Ok(weighed);
        }
        if depth > MAX_PLACEMENT_DEPTH {
            return Err(too_big());
        }
        let mut total: Weighed = Some((0.0, 0));
        if holds == Holds::Own {
            for body in self.own_bodies(id) {
                add(&mut total, self.measure(body));
            }
        } else {
            add(&mut total, self.weigh(id, Holds::Own, depth)?);
            for child in self.adding(id, holds) {
                let one = self.weigh(child.component, holds, depth + 1)?;
                for _ in 0..self.per_placement(child.component) {
                    add(&mut total, one);
                }
            }
        }
        let weighed = total.filter(|(grams, _)| grams.is_finite());
        self.weighed.insert((id, holds), weighed);
        Ok(weighed)
    }

    /// What one body weighs, in grams: its volume, measured once for the model
    /// ([`ModelBody::volume`]), scaled by a body offset as the offset scales what is drawn (a
    /// damaged file's scaled offset weighs what is drawn). A sheet's perforation holes, which its
    /// body does not have, come off it, as the physical properties take them off; holes that
    /// can't be worked out leave the mass unknown.
    fn measure(&self, body: &ModelBody) -> Weighed {
        // A body left out of the mass (`body.mass`) weighs nothing, as far as is known.
        if !self.doc.adds_mass(&body.name) {
            return Some((0.0, 1));
        }
        // A surface body encloses nothing until it is stitched. A closed one's faces still add up
        // to a volume, but Measure and the mass properties give it none.
        if body.is_closed_sheet() {
            return Some((0.0, 1));
        }
        // Read without weighing ([`without_weighing`]): unknown until its volume is measured.
        if !body.has_cached_volume() && left_unmeasured(body) {
            return None;
        }
        let scale = self.doc.model_body_offset(body).map_or(1.0, crate::mat_volume_scale);
        let holes: f64 = match self.sheets.iter().find(|sheet| sheet.body == body.name && !sheet.perforations.is_empty()) {
            Some(sheet) => crate::sheet_surface_perforation::hole_masses(sheet).ok()?.iter().map(|hole| hole.volume).sum(),
            None => 0.0,
        };
        // A negative volume (a body inside out) is unknown, never a negative mass. So is what an
        // open body's faces add up to, which changes with where it lies (Measure and the mass
        // properties give it none); only one that adds up to nothing at all weighs 0 g.
        let open = !body.is_closed() && !body.is_closed_sheet();
        body.volume()
            .map(|v| (v - holes) * scale)
            .filter(|v| if open { *v == 0.0 } else { *v >= 0.0 })
            .map(|v| (self.doc.body_mass(&body.name).map_or(v * self.doc.density(&body.name) / 1000.0, |kg| kg * 1000.0), 1))
    }
}

/// The order a level lists its rows in until it is numbered: by part number; rows without one
/// after them, by name; one part's rows by type.
fn list_order(a: &Row, b: &Row) -> Ordering {
    (a.part_number.is_empty(), &a.part_number, &a.names, &a.components, a.bom_type).cmp(&(
        b.part_number.is_empty(),
        &b.part_number,
        &b.names,
        &b.components,
        b.bom_type,
    ))
}

/// What a row gathers by: a part number, borrowed from its definition, or the definition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Part<'a> {
    Number(&'a str),
    Definition(u64),
}

/// How one row is told from another of its level: what it gathers by, the type its parts count
/// as, and its kit: what one of them holds as the row's children read it, to any depth (`Tree::kits`;
/// the same for all that hold nothing listed).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct GroupKey<'a> {
    part: Part<'a>,
    bom_type: BomType,
    kit: u32,
}

/// The placements a list counts, what each folded or all-levels row holds, and each one's kit.
struct Listing {
    entries: Vec<Entry>,
    /// What each entry holds: the entries listed as its children.
    kids: Vec<Vec<usize>>,
    kits: Vec<u32>,
}

/// How a walk lists what it passes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Walk {
    /// What the view lists.
    Listed,
    /// Inside an inseparable part in parts only: just its purchased parts, which are listed
    /// beside it, at any depth.
    PurchasedOnly,
}

/// What a placed component is like, as far as listing it goes.
#[derive(Clone, Copy, Debug, Default)]
struct Shape {
    /// It places components of its own.
    contents: bool,
    /// It has bodies of its own.
    bodies: bool,
    /// It is a part with a part number in a list that folds.
    folded: bool,
    /// What it holds is listed under it if it is purchased ([`Request::purchased_contents`], all
    /// levels).
    open_purchased: bool,
    /// It is a part a configuration switches off (`Tree::switched_off`), in a list that doesn't ask
    /// for those ([`Request::suppressed_parts`]).
    off: bool,
}

/// How one placement counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Step {
    /// It is counted in a row here.
    row: bool,
    /// How what it holds is walked (`None`: not at all).
    inside: Option<Walk>,
    /// What it holds is listed as its row's children.
    kit: bool,
    /// What its row stands for when weighed.
    holds: Holds,
}

/// How a placement counts in `view`: the one rule every list and every mass read. A part a
/// configuration switches off counts nowhere, unless the list asks for it. A reference
/// counts nowhere and nothing inside it does; a phantom's own bodies, when it has any, are a row of
/// their own (as a subassembly's are in parts only) and what it holds counts where it is placed; a purchased part is one row with nothing inside it listed (in all levels, its
/// contents under it when asked); an inseparable part is one row, and in parts only its purchased
/// parts are listed beside it; a normal part is a row in the structured views, in all levels with
/// what it holds under it, and in parts only a subassembly is listed through its parts unless it
/// has bodies of its own. A folded part is one row holding all it holds, what it holds listed under
/// it (of an inseparable one, its purchased parts).
fn classify(view: View, walk: Walk, bom_type: BomType, shape: Shape) -> Step {
    let nothing = Step { row: false, inside: None, kit: false, holds: Holds::All };
    let row = |holds| Step { row: true, holds, ..nothing };
    let contents = |walk| shape.contents.then_some(walk);
    match (bom_type, walk) {
        _ if shape.off => nothing,
        (BomType::Reference, _) => nothing,
        (BomType::Phantom, Walk::Listed) => Step { row: shape.bodies, inside: Some(Walk::Listed), kit: false, holds: Holds::Own },
        (BomType::Phantom, Walk::PurchasedOnly) => Step { inside: Some(walk), ..nothing },
        (BomType::Purchased, Walk::Listed) if view == View::AllLevels && shape.open_purchased => {
            Step { inside: contents(Walk::Listed), kit: true, ..row(Holds::All) }
        }
        (BomType::Purchased, _) => row(Holds::All),
        (_, Walk::PurchasedOnly) => Step { inside: contents(Walk::PurchasedOnly), ..nothing },
        (BomType::Inseparable, Walk::Listed) if shape.folded => Step { inside: contents(Walk::PurchasedOnly), kit: true, ..row(Holds::All) },
        (BomType::Inseparable, Walk::Listed) => match view {
            View::PartsOnly => Step { inside: contents(Walk::PurchasedOnly), ..row(Holds::AllButPurchased) },
            View::FirstLevel | View::AllLevels => row(Holds::All),
        },
        (BomType::Normal, Walk::Listed) if shape.folded => Step { inside: contents(Walk::Listed), kit: true, ..row(Holds::All) },
        (BomType::Normal, Walk::Listed) => match view {
            View::PartsOnly => Step { row: !shape.contents || shape.bodies, inside: contents(Walk::Listed), kit: false, holds: Holds::Own },
            View::FirstLevel => row(Holds::All),
            View::AllLevels => Step { inside: contents(Walk::Listed), kit: true, ..row(Holds::All) },
        },
    }
}

/// Whether a placement of `bom_type` inside a part adds to what the part's row stands for: a
/// reference adds nothing, and what the list shows beside the row (what `classify` lists inside
/// an inseparable part) isn't weighed with it.
fn adds(holds: Holds, bom_type: BomType) -> bool {
    match holds {
        Holds::Own => false,
        Holds::All => bom_type != BomType::Reference,
        Holds::AllButPurchased => bom_type != BomType::Reference && !classify(View::PartsOnly, Walk::PurchasedOnly, bom_type, Shape::default()).row,
    }
}

/// One placement a list counts in a row.
struct Entry {
    member: Member,
    holds: Holds,
    /// The folded placement (a position in the entries) whose children it is among.
    kit: Option<usize>,
}

/// Every placement below `request.source` that `request` counts in a row, in one walk under one
/// budget, and with `members` each one's occurrence path (else an empty path each).
fn walk(tree: &Tree, request: &Request, members: bool) -> Result<(Vec<Entry>, Vec<Vec<u64>>)> {
    struct Frame {
        component: u64,
        depth: usize,
        /// Kept only with `members`.
        path: Vec<u64>,
        walk: Walk,
        kit: Option<usize>,
    }
    let mut entries: Vec<Entry> = Vec::new();
    let mut paths: Vec<Vec<u64>> = Vec::new();
    let mut visited = 0usize;
    let mut stack = vec![Frame { component: request.source, depth: 0, path: Vec::new(), walk: Walk::Listed, kit: None }];
    while let Some(frame) = stack.pop() {
        for placed in tree.contents(frame.component) {
            visited += 1;
            if frame.depth >= MAX_PLACEMENT_DEPTH || visited > MAX_PLACEMENTS {
                return Err(too_big());
            }
            let component = placed.member.component;
            // What a folded part holds is listed as parts only lists it, and isn't folded again; in
            // all levels what any row holds is listed in all levels again.
            let (view, folds) = match frame.kit {
                Some(_) if request.view == View::AllLevels => (View::AllLevels, false),
                Some(_) => (View::PartsOnly, false),
                None => (request.view, request.fold),
            };
            let numbered = tree.components.get(&component).is_some_and(|c| c.metadata.part_number().is_some());
            let shape = Shape {
                contents: tree.children.contains_key(&component),
                bodies: tree.bodies.contains_key(&component),
                folded: folds && numbered,
                open_purchased: request.purchased_contents,
                off: !request.suppressed_parts && tree.switched_off(component),
            };
            let step = classify(view, frame.walk, placed.member.bom_type, shape);
            let path = if members { [frame.path.as_slice(), &[placed.occurrence]].concat() } else { Vec::new() };
            let here = entries.len();
            if step.row {
                entries.push(Entry { member: placed.member, holds: step.holds, kit: frame.kit });
                paths.push(path.clone());
            }
            if let Some(walk) = step.inside {
                let kit = if step.kit { Some(here) } else { frame.kit };
                stack.push(Frame { component, depth: frame.depth + 1, path, walk, kit });
            }
        }
    }
    Ok((entries, paths))
}

impl Tree<'_> {
    /// Component `id` (0: the design) as a title block shows it (#3875): what one of it weighs, as
    /// a list weighs the assembly ([`Total::mass`]: its own bodies and all it holds but references),
    /// and what that is made of, as its row would say. Each is worked out once for the tree.
    pub fn component(&mut self, id: u64) -> Result<(Mass, Vec<String>)> {
        if id != 0 && !self.components.contains_key(&id) {
            return Err(DocError::Unknown(format!("component {id}")));
        }
        self.warm_volumes(&[(id, Holds::All)]);
        let mass = agree(&[self.weigh(id, Holds::All, 0)?]);
        Ok((mass, self.made_of(id, Holds::All, 0)?))
    }

    /// What [`Tree::component`] says `id` is made of, with nothing weighed: a title block that shows
    /// the material alone measures no body.
    pub fn component_materials(&mut self, id: u64) -> Result<Vec<String>> {
        if id != 0 && !self.components.contains_key(&id) {
            return Err(DocError::Unknown(format!("component {id}")));
        }
        self.made_of(id, Holds::All, 0)
    }

    /// The bodies in component `id` (0: the design) that have no material to weigh them by: those its mass
    /// counts ([`Tree::component`]).
    pub fn unmade_in(&mut self, id: u64) -> Unmade {
        self.unmade(&[id], Holds::All)
    }

    /// The bodies `row` stands for that have no material to weigh them by.
    pub fn unmade_in_row(&mut self, row: &Row) -> Unmade {
        self.unmade(&row.components, row.stands_for)
    }

    /// The bodies the masses of `components` count as `holds` says that have no material, each once, a
    /// component's own before those of what it holds.
    fn unmade(&mut self, components: &[u64], holds: Holds) -> Unmade {
        let doc = self.doc;
        let all = self.bodies.values().flatten().map(|body| body.name.as_str());
        let unmade = self.unmade.take().unwrap_or_else(|| {
            let creators = crate::document::BodyCreators::indexed(doc);
            let counts = all.filter(|body| doc.adds_mass(body) && doc.body_material_with(body, &creators) == crate::DEFAULT_MATERIAL);
            let assigned =
                |body: &&str| doc.resolved_body_material_with(body, &creators).filter(|m| !m.eq_ignore_ascii_case(crate::DEFAULT_MATERIAL));
            counts.map(|body| (body, assigned(&body))).collect()
        });
        let mut out = Unmade { materials: Some(Vec::new()), ..Unmade::default() };
        let mut seen: HashSet<u64> = HashSet::new();
        // Read from the last: what each holds goes on in its own order.
        let mut next: Vec<u64> = if unmade.is_empty() { Vec::new() } else { components.iter().rev().copied().collect() };
        while let Some(id) = next.pop() {
            if !seen.insert(id) {
                continue;
            }
            for body in self.own_bodies(id) {
                let Some(assigned) = unmade.get(body.name.as_str()) else { continue };
                match (assigned, &mut out.materials) {
                    (Some(material), Some(materials)) => push_once(materials, (*material).to_string()),
                    (None, materials) => *materials = None,
                    (Some(_), None) => {}
                }
                if out.bodies.len() < Unmade::NAMED {
                    out.bodies.push((body.name.clone(), assigned.map(str::to_string)));
                } else {
                    out.more += 1;
                }
            }
            if holds != Holds::Own {
                next.extend(self.adding(id, holds).iter().rev().map(|member| member.component));
            }
        }
        self.unmade = Some(unmade);
        out
    }
}

/// The rows `request` lists, with the assembly's total; with `request.mass`, each row and the
/// assembly weighed.
pub fn list(tree: &mut Tree, request: &Request) -> Result<Bom> {
    list_with(tree, request, false)
}

/// [`list`], with each row's members when asked (what item numbers and balloons will follow rows
/// by, and what `row_of` reads), so a list made for its rows alone copies no paths.
pub fn list_with(tree: &mut Tree, request: &Request, members: bool) -> Result<Bom> {
    if request.source != 0 && !tree.components.contains_key(&request.source) {
        return Err(DocError::Unknown(format!("component {}", request.source)));
    }
    let (entries, mut paths) = walk(tree, request, members)?;
    // What each folded placement holds: the placements listed as its children.
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); entries.len()];
    for (i, entry) in entries.iter().enumerate() {
        if let Some(of) = entry.kit.and_then(|k| kids.get_mut(k)) {
            of.push(i);
        }
    }
    let kits = tree.kits(&entries, &kids);
    let listing = Listing { entries, kids, kits };
    let top: Vec<usize> = listing.entries.iter().enumerate().filter(|(_, e)| e.kit.is_none()).map(|(i, _)| i).collect();
    // What a folded part holds is gathered by part number in any list; all levels gathers every
    // level as it gathers the first.
    let under = if request.view == View::AllLevels { request.group } else { Group::PartNumber };
    let mut rows = tree.level(&listing, &mut paths, &top, request.group, under, &[], 1);
    rows.extend(tree.design_row(request));
    let numbered = numbers::apply(&mut rows, numbers::saved(tree.doc, request.source, request.view));
    let mut bom = Bom { source: request.source, rows, total: Total::default(), numbered, index: HashMap::new() };
    if members {
        bom.index_members();
    }
    tree.name_materials(&mut bom.rows)?;
    if request.mass {
        let mut seeds: Vec<(u64, Holds)> = vec![(request.source, Holds::All)];
        for (_, row) in bom.rows_deep() {
            for &c in &row.components {
                seeds.push((c, row.stands_for));
            }
        }
        tree.warm_volumes(&seeds);
        tree.weigh_rows(&mut bom.rows)?;
        // After the rows, so what their definitions weigh is kept: only what no row holds (the
        // assembly's own bodies) is measured again.
        bom.total.mass = agree(&[tree.weigh(request.source, Holds::All, 0)?]);
    }
    let occurrences: u64 = bom.rows_deep().iter().map(|(_, row)| row.count).sum();
    bom.total.occurrences = occurrences;
    Ok(bom)
}

/// One of a row's parts, from what each of its definitions weighs: known when every one can be
/// measured, has something to weigh, and they agree. Some with something to weigh and some with
/// nothing differ.
fn agree(weighed: &[Weighed]) -> Mass {
    let Some(known) = weighed.iter().copied().collect::<Option<Vec<(f64, usize)>>>() else {
        return Mass::Unknown(Unknown::Unmeasurable);
    };
    if known.iter().all(|&(_, bodies)| bodies == 0) {
        return Mass::Unknown(Unknown::NothingToWeigh);
    }
    match known.first() {
        Some(&(first, _)) if known.iter().any(|&(grams, bodies)| bodies == 0 || !same_mass(grams, first)) => Mass::Unknown(Unknown::Differs),
        Some(&(first, _)) => Mass::Grams(first),
        None => Mass::Unknown(Unknown::NothingToWeigh),
    }
}

/// How closely the kernel's `measure` gives one solid's volume however it was modelled, relative to
/// it (about 1e-4): a pin made as a cylinder and as a revolved rectangle measured 1.05e-5 apart
/// (2026-10-26), and this is ten times that.
pub const MEASURE_ACCURACY: f64 = 1e-4;

/// Two masses of one part, measured from definitions modelled apart: one when they are within the
/// kernel's measurement accuracy of each other.
fn same_mass(a: f64, b: f64) -> bool {
    (a - b).abs() <= MEASURE_ACCURACY * a.abs().max(b.abs())
}

/// `more` added to `total`; unknown when either is. The body count only says whether there is
/// any, so a compact assembly with more placed bodies than a count holds saturates it.
fn add(total: &mut Weighed, more: Weighed) {
    *total = total.zip(more).map(|((grams, bodies), (g, n))| (grams + g, bodies.saturating_add(n)));
}

/// `name` added to `names` unless it is there already, so each is listed once, in first order.
fn push_once(names: &mut Vec<String>, name: String) {
    if !names.contains(&name) {
        names.push(name);
    }
}

fn too_big() -> DocError {
    crate::assembly::too_many_placements()
}

#[cfg(test)]
#[path = "bom_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
