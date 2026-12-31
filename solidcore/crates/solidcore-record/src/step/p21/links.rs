//! Links between exchange files (ISO 10303-21:2016, "edition 3"): the ANCHOR section, which names
//! instances of a file for others, and the REFERENCE section, which takes instances of others by
//! such a name (`#2=<left/part.stp#pin>;`).
//!
//! [`read`] reads the two sections and nothing else of a file. Finding and opening the files a
//! resource names is the caller's: this module opens none. [`join`] then writes one exchange file
//! of a root and the files its links lead to, in which a linked instance is what the link stands
//! for, so every reader reads it as any other file. The names of a file's instances hold in that
//! file only, so those of the linked files are renumbered.
//!
//! A link the caller could not follow, or that names an instance of the wrong type, is left out
//! with what needs it: a record that has it as an attribute, and so on for the records that use
//! that one, while a representation that lists it keeps its other items. What a linked file holds
//! beside what the links use (another product, a body of its own) is left out too: it would come
//! in as a part of the root's, at a place no file gives it.
//!
//! Limits: a link to a value (`@2=<...>`) is counted, not read. The ANCHOR and REFERENCE sections
//! are read where the standard has them, before the DATA sections. Signatures and anchors are not
//! written to the joined file.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use super::{Entity, Error, Exchange, Lexer, Param, Progress, Reference};

/// What an anchor names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// An entity instance of the file, by its id. The id can be one of [`Links::references`].
    Entity(u64),
    /// Something in another file, by its resource identifier.
    Resource(String),
    /// A value: a number, a string, a list.
    Value,
}

/// The ANCHOR and REFERENCE sections of a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Links {
    /// The anchors by name, as the file writes it. `None` for a name given more than once: it
    /// identifies nothing.
    pub anchors: BTreeMap<String, Option<Target>>,
    /// The resource each referenced entity instance is taken from, by the id it has in this file.
    /// `None` for an id given more than once.
    pub references: BTreeMap<u64, Option<String>>,
    /// How many values the file takes from others.
    pub values: usize,
    /// Where the HEADER section ends in the text.
    header_end: usize,
}

fn lexer(text: &[u8]) -> Lexer<'_> {
    Lexer {
        s: text,
        i: if text.starts_with(b"\xef\xbb\xbf") {
            3
        } else {
            0
        },
        params: 0,
        max_params: usize::MAX,
        records: 0,
        max_records: usize::MAX,
        counted: Cell::new((0, 0)),
        limit_hit: false,
        refs: None,
    }
}

impl Lexer<'_> {
    /// The text between `<` and `>`.
    fn resource(&mut self) -> Result<String, Error> {
        self.expect(b'<')?;
        let start = self.i;
        while self.peek().is_some_and(|c| c != b'>') {
            self.i += 1;
        }
        let name =
            String::from_utf8_lossy(self.s.get(start..self.i).unwrap_or_default()).into_owned();
        self.expect(b'>')?;
        Ok(name.trim().to_owned())
    }

    fn digits(&mut self) -> Result<u64, Error> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        std::str::from_utf8(self.s.get(start..self.i).unwrap_or_default())
            .ok()
            .and_then(|digits| digits.parse().ok())
            .map_or_else(|| self.fail("bad entity id"), Ok)
    }

    /// Up to and including the `;` that ends an anchor: its value, its tags.
    fn finish_statement(&mut self) -> Result<(), Error> {
        loop {
            self.ws()?;
            let Some(c) = self.peek() else {
                return self.fail("unterminated section");
            };
            self.i += 1;
            let end = match c {
                b';' => return Ok(()),
                b'\'' | b'"' => c,
                b'<' => b'>',
                _ => continue,
            };
            // A doubled quote inside a string is read as two strings, which ends at the same place.
            while self.peek().is_some_and(|c| c != end) {
                self.i += 1;
            }
            if self.peek().is_none() {
                return self.fail("unterminated section");
            }
            self.i += 1;
        }
    }

    /// Whether the section ends here, its `ENDSEC;` read.
    fn section_ends(&mut self) -> Result<bool, Error> {
        self.ws()?;
        if !self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            return Ok(false);
        }
        let word = self.keyword()?;
        if word != "ENDSEC" {
            return self.fail(&format!("unexpected `{word}`"));
        }
        self.expect(b';')?;
        Ok(true)
    }

    fn anchors(&mut self, into: &mut BTreeMap<String, Option<Target>>) -> Result<(), Error> {
        self.expect(b';')?;
        while !self.section_ends()? {
            let name = self.resource()?;
            self.expect(b'=')?;
            self.ws()?;
            let target = match self.peek() {
                Some(b'#') => {
                    self.i += 1;
                    Target::Entity(self.digits()?)
                }
                Some(b'<') => Target::Resource(self.resource()?),
                _ => Target::Value,
            };
            self.finish_statement()?;
            into.entry(name)
                .and_modify(|seen| *seen = None)
                .or_insert(Some(target));
        }
        Ok(())
    }

    fn references(&mut self, links: &mut Links) -> Result<(), Error> {
        self.expect(b';')?;
        while !self.section_ends()? {
            let value = match self.peek() {
                Some(b'#') => false,
                Some(b'@') => true,
                _ => return self.fail("expected `#` or `@`"),
            };
            self.i += 1;
            let id = self.digits()?;
            self.expect(b'=')?;
            let resource = self.resource()?;
            self.expect(b';')?;
            if value {
                links.values += 1;
            } else {
                links
                    .references
                    .entry(id)
                    .and_modify(|seen| *seen = None)
                    .or_insert(Some(resource));
            }
        }
        Ok(())
    }
}

/// Whether `text`, in any encoding of 8-bit characters, has a REFERENCE section where [`read`]
/// looks for one. Reads no further than the first DATA section, so it costs little to ask of any
/// file.
#[must_use]
pub fn has_references(text: &[u8]) -> bool {
    let mut lx = lexer(text);
    if lx.keyword().ok().as_deref() != Some("ISO-10303-21") || !lx.eat(b';').unwrap_or(false) {
        return false;
    }
    while let Ok(section) = lx.keyword() {
        match section.as_str() {
            "REFERENCE" => return true,
            "HEADER" | "ANCHOR" if lx.skip_section().is_ok() => {}
            _ => return false,
        }
    }
    false
}

/// Read the ANCHOR and REFERENCE sections of `text`. A file that has neither has no links,
/// whatever else is wrong with it: that is for [`super::parse`] to say.
///
/// # Errors
/// One of the two sections breaks the syntax.
pub fn read(text: &str) -> Result<Links, Error> {
    let mut lx = lexer(text.as_bytes());
    let mut links = Links::default();
    if lx.keyword().ok().as_deref() != Some("ISO-10303-21") || !lx.eat(b';').unwrap_or(false) {
        return Ok(links);
    }
    links.header_end = lx.i;
    loop {
        let Ok(section) = lx.keyword() else {
            return Ok(links);
        };
        match section.as_str() {
            "HEADER" => {
                if lx.skip_section().is_err() {
                    return Ok(links);
                }
                links.header_end = lx.i;
            }
            "ANCHOR" => lx.anchors(&mut links.anchors)?,
            "REFERENCE" => lx.references(&mut links)?,
            _ => return Ok(links),
        }
    }
}

/// A file to [`join`].
#[derive(Clone, Copy, Debug)]
pub struct Member<'a> {
    /// The text [`Self::links`] and [`Self::exchange`] were read from.
    pub text: &'a str,
    /// Its links.
    pub links: &'a Links,
    /// Its instances.
    pub exchange: &'a Exchange,
    /// What its references stand for: by the id of the reference, the member and the id of the
    /// instance there. One that is not here was not found.
    pub bound: &'a BTreeMap<u64, (usize, u64)>,
}

/// A reference that names an instance of another type than the record that uses it can take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfit {
    /// The member the reference is in.
    pub member: usize,
    /// Its id there.
    pub id: u64,
    /// The entity type it names.
    pub found: String,
    /// What belongs there, in words.
    pub wanted: &'static str,
}

/// Several files as one ([`join`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Joined {
    /// The exchange file: the root's HEADER, one DATA section, no links.
    pub text: String,
    /// The references left out for the type of what they name.
    pub unfit: Vec<Unfit>,
    /// Products of linked files that no link uses, left out.
    pub products_left_out: usize,
}

const USAGES: [&str; 3] = [
    "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
    "ASSEMBLY_COMPONENT_USAGE",
    "SPECIFIED_HIGHER_USAGE_OCCURRENCE",
];
const MOVED: &str = "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION";

fn is_definition(e: &Entity) -> bool {
    e.has("PRODUCT_DEFINITION") || e.has("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS")
}

fn is_representation(e: &Entity) -> bool {
    e.records
        .iter()
        .any(|r| r.name.ends_with("REPRESENTATION") || r.name == "DRAUGHTING_MODEL")
}

fn is_body(e: &Entity) -> bool {
    e.records.iter().any(|r| {
        matches!(
            r.name.as_str(),
            "MANIFOLD_SOLID_BREP"
                | "BREP_WITH_VOIDS"
                | "FACETED_BREP"
                | "SHELL_BASED_SURFACE_MODEL"
                | "TESSELLATED_SOLID"
                | "TESSELLATED_SHELL"
        ) || r.name.contains("TRIANGULATED")
    })
}

/// Whether an entity is of the kind an attribute takes.
type Fits = fn(&Entity) -> bool;

/// What an instance's id stands for in a file that may refer to others.
enum Stands {
    /// The file's own instance.
    Own,
    /// A reference that was not found.
    Lost,
    /// The instance of another member, by the member's place and its id there.
    In(usize, u64),
}

/// What the attribute `index` of a record `name` takes, where a wrong type would give another
/// assembly rather than an error: a test for it, and its name in words.
fn wanted(name: &str, index: usize) -> Option<(Fits, &'static str)> {
    match (name, index) {
        (_, 3 | 4) if USAGES.contains(&name) => Some((is_definition, "a product definition")),
        ("SHAPE_DEFINITION_REPRESENTATION", 1) => Some((is_representation, "a representation")),
        ("REPRESENTATION_RELATIONSHIP" | "SHAPE_REPRESENTATION_RELATIONSHIP", 2 | 3) => {
            Some((is_representation, "a representation"))
        }
        ("ITEM_DEFINED_TRANSFORMATION", 2 | 3) => Some((
            |e| e.has("AXIS2_PLACEMENT_3D") || e.has("AXIS2_PLACEMENT_2D"),
            "a placement",
        )),
        ("MAPPED_ITEM", 1) => Some((|e| e.has("REPRESENTATION_MAP"), "a representation map")),
        _ => None,
    }
}

/// Whether `param`, the attribute `index` of a record `name`, is a list that means the same with one
/// item less. The one representation a `SHAPE_DEFINITION_REPRESENTATION` takes is no list.
fn may_lose_items(name: &str, index: usize, param: &Param) -> bool {
    if !matches!(param, Param::List(_)) {
        return false;
    }
    match index {
        1 => name.ends_with("REPRESENTATION"),
        2 => matches!(
            name,
            "PRESENTATION_LAYER_ASSIGNMENT" | "PRODUCT_RELATED_PRODUCT_CATEGORY"
        ),
        _ => false,
    }
}

/// A shell or a face, of which bodies are made.
fn is_part_of_a_body(e: &Entity) -> bool {
    e.records.iter().any(|r| {
        r.name.ends_with("_SHELL")
            || r.name.ends_with("_FACE")
            || matches!(r.name.as_str(), "FACE_SURFACE" | "FACE")
    })
}

/// Whether an entity only says how others look: it does not use them.
fn is_presentation(e: &Entity) -> bool {
    e.records.iter().any(|r| {
        r.name.ends_with("STYLED_ITEM")
            || matches!(
                r.name.as_str(),
                "PRESENTATION_LAYER_ASSIGNMENT" | "INVISIBILITY"
            )
    })
}

/// The attribute `index` of the first of `names` that `e` has, when it is a reference.
fn attribute(e: &Entity, names: &[&str], index: usize) -> Option<u64> {
    names
        .iter()
        .find_map(|name| e.record(name)?.get(index)?.as_ref_id())
}

fn each_ref(param: &Param, see: &mut dyn FnMut(u64)) {
    match param {
        Param::Ref(id) => see(*id),
        Param::List(items) | Param::Typed(_, items) => {
            for item in items {
                each_ref(item, see);
            }
        }
        _ => {}
    }
}

/// The members under one numbering.
struct Joining<'a> {
    members: &'a [Member<'a>],
    /// What is added to the ids of each member.
    offsets: Vec<u64>,
    /// Whether the root's links, or those of a file they lead to, lead to each member. Nothing is
    /// taken from the others.
    reached: Vec<bool>,
    unfit: BTreeMap<(usize, u64), Unfit>,
}

impl<'a> Joining<'a> {
    /// Ids of a linked file keep their last digits: `#42` of the second one is `#1042`.
    fn new(members: &'a [Member<'a>]) -> Result<Self, Error> {
        let too_large = || Error::Syntax {
            line: 0,
            message: "the entity numbers are too large to join the linked files".into(),
        };
        let mut offsets = Vec::new();
        let mut top = 0u64;
        for m in members {
            let own = m.exchange.entities.keys().next_back().copied();
            let largest = own
                .max(m.links.references.keys().next_back().copied())
                .unwrap_or(0);
            let offset = if offsets.is_empty() {
                0
            } else {
                let unit = 10u64
                    .checked_pow(largest.checked_ilog10().unwrap_or(0) + 1)
                    .ok_or_else(too_large)?;
                (top / unit)
                    .checked_add(1)
                    .and_then(|n| n.checked_mul(unit))
                    .ok_or_else(too_large)?
            };
            top = offset.checked_add(largest).ok_or_else(too_large)?;
            offsets.push(offset);
        }
        let mut joining = Self {
            members,
            offsets,
            reached: reached(members),
            unfit: BTreeMap::new(),
        };
        joining.unfit = joining.find_unfit();
        Ok(joining)
    }

    /// What `id` of `member` stands for.
    fn link(&self, member: usize, id: u64) -> Stands {
        match self.members.get(member) {
            // The file's own instance goes before a reference by the same id.
            Some(m) if m.exchange.get(id).is_none() && m.links.references.contains_key(&id) => m
                .bound
                .get(&id)
                .map_or(Stands::Lost, |&(to, target)| Stands::In(to, target)),
            _ => Stands::Own,
        }
    }

    /// The member the instance `id` of `member` stands for is in, and its id there. `None` for a
    /// link that is left out.
    fn place(&self, member: usize, id: u64) -> Option<(usize, u64)> {
        match self.link(member, id) {
            Stands::Own => Some((member, id)),
            Stands::In(to, target) if !self.unfit.contains_key(&(member, id)) => Some((to, target)),
            Stands::In(..) | Stands::Lost => None,
        }
    }

    /// The id `id` of `member` has in the joined file. `None` for a link that is left out.
    fn joined_id(&self, member: usize, id: u64) -> Option<u64> {
        let (member, id) = self.place(member, id)?;
        Some(id.saturating_add(*self.offsets.get(member)?))
    }

    fn entity(&self, member: usize, id: u64) -> Option<&'a Entity> {
        self.members.get(member)?.exchange.get(id)
    }

    fn is_reached(&self, member: usize) -> bool {
        self.reached.get(member).copied().unwrap_or_default()
    }

    /// The instances of the members that are reached.
    fn entities(&self) -> impl Iterator<Item = (usize, u64, &'a Entity)> + '_ {
        let members = self.members.iter().enumerate();
        let reached = members.filter(|(at, _)| self.is_reached(*at));
        reached.flat_map(|(at, m)| {
            m.exchange
                .entities
                .iter()
                .map(move |(id, entity)| (at, *id, entity))
        })
    }

    fn find_unfit(&self) -> BTreeMap<(usize, u64), Unfit> {
        let mut unfit = BTreeMap::new();
        for (member, _, entity) in self.entities() {
            for record in &entity.records {
                for (index, param) in record.params.iter().enumerate() {
                    let Some(id) = param.as_ref_id() else {
                        continue;
                    };
                    let Some((fits, wanted)) = wanted(&record.name, index) else {
                        continue;
                    };
                    let Stands::In(to, target) = self.link(member, id) else {
                        continue;
                    };
                    let found = self.entity(to, target);
                    if !found.is_some_and(fits) {
                        let found = found.map_or("", Entity::name).to_owned();
                        unfit.insert(
                            (member, id),
                            Unfit {
                                member,
                                id,
                                found,
                                wanted,
                            },
                        );
                    }
                }
            }
        }
        unfit
    }

    /// What the links lead to.
    fn targets(&self) -> BTreeSet<u64> {
        let mut targets = BTreeSet::new();
        for (member, m) in self.members.iter().enumerate() {
            if !self.is_reached(member) {
                continue;
            }
            targets.extend(
                m.bound
                    .keys()
                    .filter_map(|id| match self.link(member, *id) {
                        Stands::Own => None,
                        Stands::Lost | Stands::In(..) => self.joined_id(member, *id),
                    }),
            );
        }
        targets
    }

    /// The products of the linked files that are neither linked to nor in one that is.
    fn unused_definitions(&self, targets: &BTreeSet<u64>) -> BTreeSet<u64> {
        let mut children = BTreeMap::<u64, Vec<u64>>::new();
        let (mut used, mut unused) = (Vec::new(), BTreeSet::new());
        for (member, id, entity) in self.entities() {
            if is_definition(entity) {
                let Some(joined) = self.joined_id(member, id) else {
                    continue;
                };
                if member == 0 || targets.contains(&joined) {
                    used.push(joined);
                } else {
                    unused.insert(joined);
                }
            }
            let end =
                |index| attribute(entity, &USAGES, index).and_then(|id| self.joined_id(member, id));
            if let (Some(parent), Some(child)) = (end(3), end(4)) {
                children.entry(parent).or_default().push(child);
            }
        }
        while let Some(parent) = used.pop() {
            for child in children.remove(&parent).unwrap_or_default() {
                if unused.remove(&child) {
                    used.push(child);
                }
            }
        }
        unused
    }

    /// The representations of the linked files that list a body which is in no product that is
    /// used.
    fn unused_bodies(&self, targets: &BTreeSet<u64>, unused: &BTreeSet<u64>) -> BTreeSet<u64> {
        // What is said of a product's shape, and the shape it is of.
        let shape_of: BTreeMap<u64, u64> = self
            .entities()
            .filter_map(|(member, id, e)| {
                let definition = attribute(e, &["PRODUCT_DEFINITION_SHAPE"], 2)?;
                Some((
                    self.joined_id(member, id)?,
                    self.joined_id(member, definition)?,
                ))
            })
            .collect();
        let mut needed: Vec<u64> = targets.iter().copied().collect();
        let (mut spare, mut with_body) = (BTreeSet::new(), BTreeSet::new());
        // Representations of one product, and those that place another one.
        let mut same = BTreeMap::<u64, Vec<u64>>::new();
        let mut placed = BTreeMap::<u64, Vec<u64>>::new();
        for (member, id, e) in self.entities() {
            let Some(joined) = self.joined_id(member, id) else {
                continue;
            };
            let end = |names: &[&str], index| {
                attribute(e, names, index).and_then(|id| self.joined_id(member, id))
            };
            let described = end(&["SHAPE_DEFINITION_REPRESENTATION"], 0);
            if let (Some(shape), Some(representation)) =
                (described, end(&["SHAPE_DEFINITION_REPRESENTATION"], 1))
            {
                if shape_of.get(&shape).is_some_and(|d| unused.contains(d)) {
                    spare.insert(representation);
                } else {
                    needed.push(representation);
                }
            }
            let related = [
                "REPRESENTATION_RELATIONSHIP",
                "SHAPE_REPRESENTATION_RELATIONSHIP",
            ];
            if let (Some(a), Some(b)) = (end(&related, 2), end(&related, 3)) {
                let links = if e.has(MOVED) { &mut placed } else { &mut same };
                links.entry(a).or_default().push(b);
                links.entry(b).or_default().push(a);
            }
            if let Some(map) = end(&["MAPPED_ITEM"], 1) {
                same.entry(joined).or_default().push(map);
            }
            if let Some(mapped) = end(&["REPRESENTATION_MAP"], 1) {
                same.entry(joined).or_default().push(mapped);
            }
            if is_representation(e) {
                if member == 0 {
                    needed.push(joined);
                }
                let mut lists_a_body = false;
                let mut items = Vec::new();
                for r in &e.records {
                    let list = r.params.get(1);
                    if let Some(list) = list.filter(|list| may_lose_items(&r.name, 1, list)) {
                        each_ref(list, &mut |item| {
                            let (at, item) = match self.link(member, item) {
                                Stands::In(to, target) => (to, target),
                                Stands::Own | Stands::Lost => (member, item),
                            };
                            let Some(entity) = self.entity(at, item) else {
                                return;
                            };
                            lists_a_body |= is_body(entity);
                            if entity.has("MAPPED_ITEM") {
                                items.extend(self.joined_id(at, item));
                            }
                        });
                    }
                }
                same.entry(joined).or_default().extend(items);
                if member > 0 && lists_a_body {
                    with_body.insert(joined);
                }
            }
        }
        let mut reached = BTreeSet::new();
        while let Some(at) = needed.pop() {
            if !reached.insert(at) {
                continue;
            }
            with_body.remove(&at);
            needed.extend(same.remove(&at).unwrap_or_default());
            let others = placed.remove(&at).unwrap_or_default();
            needed.extend(others.into_iter().filter(|other| !spare.contains(other)));
        }
        with_body
    }

    /// The bodies that only the representations `dropped` list, with the shells and faces that are in
    /// no other: left in, they would be read as bodies of no product.
    fn bodies_only_in(&self, dropped: &BTreeSet<u64>, targets: &BTreeSet<u64>) -> BTreeSet<u64> {
        let mut out = BTreeSet::new();
        if dropped.is_empty() {
            return out;
        }
        // How often each body, shell and face is referred to, and the ones each of them, and each
        // representation that is dropped, refers to.
        let mut uses = BTreeMap::<u64, usize>::new();
        let mut parts = BTreeMap::<u64, Vec<u64>>::new();
        let is_piece = |e: &Entity| is_body(e) || is_part_of_a_body(e);
        for (member, id, e) in self.entities().filter(|(_, _, e)| !is_presentation(e)) {
            let Some(joined) = self.joined_id(member, id) else {
                continue;
            };
            let mut pieces = Vec::new();
            for param in e.records.iter().flat_map(|r| &r.params) {
                each_ref(param, &mut |id| {
                    let found = self.place(member, id);
                    let found = found.and_then(|(to, target)| self.entity(to, target));
                    if found.is_some_and(is_piece) {
                        pieces.extend(self.joined_id(member, id));
                    }
                });
            }
            for piece in &pieces {
                *uses.entry(*piece).or_default() += 1;
            }
            if !pieces.is_empty() && (is_piece(e) || dropped.contains(&joined)) {
                parts.insert(joined, pieces);
            }
        }
        let mut todo: Vec<u64> = dropped.iter().copied().collect();
        while let Some(at) = todo.pop() {
            for piece in parts.remove(&at).unwrap_or_default() {
                let Some(left) = uses.get_mut(&piece) else {
                    continue;
                };
                *left = left.saturating_sub(1);
                if *left == 0 && !targets.contains(&piece) && out.insert(piece) {
                    todo.push(piece);
                }
            }
        }
        out
    }

    /// The instances left out: `seeds`, the ones that need a link that is left out, and the ones
    /// that need those.
    fn left_out(&self, seeds: BTreeSet<u64>) -> BTreeSet<u64> {
        let mut todo: Vec<u64> = seeds.into_iter().collect();
        let mut needed_by = Vec::new();
        for (member, id, entity) in self.entities() {
            let Some(joined) = self.joined_id(member, id) else {
                continue;
            };
            for record in &entity.records {
                for (index, param) in record.params.iter().enumerate() {
                    if may_lose_items(&record.name, index, param) {
                        continue;
                    }
                    each_ref(param, &mut |id| match self.joined_id(member, id) {
                        Some(needed) => needed_by.push((needed, joined)),
                        None => todo.push(joined),
                    });
                }
            }
        }
        if todo.is_empty() {
            return BTreeSet::new();
        }
        needed_by.sort_unstable();
        let mut out = BTreeSet::new();
        while let Some(at) = todo.pop() {
            if !out.insert(at) {
                continue;
            }
            let from = needed_by.partition_point(|(needed, _)| *needed < at);
            let uses = needed_by.get(from..).unwrap_or_default().iter();
            todo.extend(
                uses.take_while(|(needed, _)| *needed == at)
                    .map(|(_, by)| *by),
            );
        }
        out
    }

    /// Append the instances of `member` that stay, under their new ids.
    fn write(
        &self,
        member: usize,
        left_out: &BTreeSet<u64>,
        watch: Option<&dyn Progress>,
        out: &mut String,
    ) -> Result<(), Error> {
        let reached = self.members.get(member).filter(|_| self.is_reached(member));
        let Some(m) = reached else {
            return Ok(());
        };
        let mut lx = lexer(m.text.as_bytes());
        lx.i = m.links.header_end;
        let mut written = 0usize;
        loop {
            match lx.keyword()?.as_str() {
                "DATA" => {}
                "END-ISO-10303-21" => return Ok(()),
                _ => {
                    lx.skip_section()?;
                    continue;
                }
            }
            if lx.eat(b'(')? {
                lx.list_rest(1)?;
            }
            lx.expect(b';')?;
            while !lx.section_ends()? {
                lx.expect(b'#')?;
                let id = lx.digits()?;
                lx.expect(b'=')?;
                let start = lx.i;
                lx.refs = Some(Vec::new());
                lx.instance()?;
                let refs = lx.refs.take().unwrap_or_default();
                written += 1;
                if written.is_multiple_of(4096) && watch.is_some_and(Progress::cancelled) {
                    return Err(Error::Cancelled);
                }
                let Some(joined) = self
                    .joined_id(member, id)
                    .filter(|id| !left_out.contains(id))
                else {
                    continue;
                };
                let _ = write!(out, "#{joined}=");
                let mut at = start;
                for Reference {
                    at: range,
                    id,
                    comma,
                } in refs
                {
                    // A comma that went with the item before is not there any more.
                    let comma = comma.filter(|comma| *comma >= at);
                    out.push_str(m.text.get(at..range.start).unwrap_or_default());
                    at = range.end;
                    match self
                        .joined_id(member, id)
                        .filter(|id| !left_out.contains(id))
                    {
                        Some(id) => {
                            let _ = write!(out, "#{id}");
                        }
                        // An item of a list that may lose it, with the comma before or after it.
                        None => {
                            if let Some(comma) = comma {
                                let since = m.text.get(comma + 1..range.start).unwrap_or_default();
                                out.truncate(out.len().saturating_sub(since.len() + 1));
                                out.push_str(since);
                            } else {
                                let mut after = lexer(m.text.as_bytes());
                                after.i = at;
                                if after.eat(b',')? {
                                    at = after.i;
                                }
                            }
                        }
                    }
                }
                out.push_str(m.text.get(at..lx.i).unwrap_or_default());
                out.push('\n');
            }
        }
    }
}

/// Which of `members` the links of the first lead to, or those of a member they lead to.
fn reached(members: &[Member<'_>]) -> Vec<bool> {
    let mut reached = vec![false; members.len()];
    let mut todo = vec![0];
    while let Some(at) = todo.pop() {
        let (Some(known), Some(member)) = (reached.get_mut(at), members.get(at)) else {
            continue;
        };
        if !std::mem::replace(known, true) {
            todo.extend(member.bound.values().map(|(to, _)| *to));
        }
    }
    reached
}

/// One exchange file of `members`, the first of them the root: see the module's description.
///
/// # Errors
/// `watch` cancelled, the ids are too large to renumber, or a text is not the one its `exchange`
/// was parsed from.
pub fn join(members: &[Member<'_>], watch: Option<&dyn Progress>) -> Result<Joined, Error> {
    let Some(root) = members.first() else {
        return Err(Error::NotStep);
    };
    let joining = Joining::new(members)?;
    let targets = joining.targets();
    let unused = joining.unused_definitions(&targets);
    let products_left_out = unused.len();
    let dropped = joining.unused_bodies(&targets, &unused);
    let bodies = joining.bodies_only_in(&dropped, &targets);
    let left_out = joining.left_out(unused.into_iter().chain(dropped).chain(bodies).collect());
    let mut text = root
        .text
        .get(..root.links.header_end)
        .unwrap_or_default()
        .to_owned();
    text.push_str("\nDATA;\n");
    for member in 0..members.len() {
        if watch.is_some_and(Progress::cancelled) {
            return Err(Error::Cancelled);
        }
        joining.write(member, &left_out, watch, &mut text)?;
    }
    text.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok(Joined {
        text,
        unfit: joining.unfit.into_values().collect(),
        products_left_out,
    })
}

#[cfg(test)]
mod tests;
