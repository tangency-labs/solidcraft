//! The security classes a STEP file states for its parts and documents: [`read`] takes them from
//! the parsed [`Exchange`], each text as the file writes it. Nothing here says what a class means
//! or what it forbids.
//!
//! A `SECURITY_CLASSIFICATION` has a name, a purpose and a `SECURITY_CLASSIFICATION_LEVEL`. An
//! `APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT`, or `CC_DESIGN_SECURITY_CLASSIFICATION` in AP203,
//! gives it to a list of items: versions of products, usages of a part in an assembly, documents
//! and more. AP203 asks for a class on every version, so its files often state one whose name and
//! purpose are empty ([`SecurityClass::is_bare`]).

use std::collections::{BTreeMap, BTreeSet};

use crate::p21::{Entity, Exchange, Param};

/// A security class a file states, with everything it is given to. Its texts are the exchange's own:
/// classes that share a text, such as the level of thousands of records, hold no copy of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SecurityClass<'a> {
    /// The name of its level, such as `confidential`.
    pub level: &'a str,
    /// Its own name.
    pub name: &'a str,
    /// Why the file has it.
    pub purpose: &'a str,
    /// The items it is given to (entity ids), each once; empty when nothing assigns it.
    pub items: Vec<u64>,
}

impl SecurityClass<'_> {
    /// Whether the file gives neither a name nor a purpose: the record a writer adds because its
    /// protocol asks for one.
    pub fn is_bare(&self) -> bool {
        self.name.is_empty() && self.purpose.is_empty()
    }
}

/// Every security class the file states, in file order. Records with the same level, name and
/// purpose are one class with the items of all of them, as many writers repeat the record for
/// every part. Texts are trimmed, and empty where the file gives none.
pub fn read(ex: &Exchange) -> Vec<SecurityClass<'_>> {
    let mut found = Vec::new();
    let mut given: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (&id, e) in &ex.entities {
        if e.has("SECURITY_CLASSIFICATION") {
            found.push(id);
        } else if let Some((class, items)) = assignment(e) {
            given.entry(class).or_default().extend(items.iter().filter_map(Param::as_ref_id));
        }
    }
    // Classes are told apart by the numbers of their texts, and a level's text is numbered once
    // however many records share it: comparing the texts themselves would read a long one again for
    // every record.
    let mut texts = Texts::default();
    let mut levels: BTreeMap<u64, usize> = BTreeMap::new();
    let mut place: BTreeMap<[usize; 3], usize> = BTreeMap::new();
    let mut classes: Vec<SecurityClass> = Vec::new();
    for id in found {
        let Some(p) = ex.get(id).and_then(|e| e.record("SECURITY_CLASSIFICATION")) else { continue };
        let level = match p.get(2).and_then(Param::as_ref_id) {
            Some(level) => *levels.entry(level).or_insert_with(|| texts.number(level_name(ex, level))),
            None => texts.number(""),
        };
        let key = [level, texts.number(text(p.first())), texts.number(text(p.get(1)))];
        let at = *place.entry(key).or_insert_with(|| {
            let [level, name, purpose] = key.map(|number| texts.get(number));
            classes.push(SecurityClass { level, name, purpose, items: Vec::new() });
            classes.len() - 1
        });
        if let Some(class) = classes.get_mut(at) {
            class.items.extend(given.remove(&id).unwrap_or_default());
        }
    }
    for class in &mut classes {
        let mut seen = BTreeSet::new();
        class.items.retain(|item| seen.insert(*item));
    }
    classes
}

/// The texts met so far, each with its number.
#[derive(Default)]
struct Texts<'a> {
    numbers: BTreeMap<&'a str, usize>,
    texts: Vec<&'a str>,
}

impl<'a> Texts<'a> {
    fn number(&mut self, text: &'a str) -> usize {
        *self.numbers.entry(text).or_insert_with(|| {
            self.texts.push(text);
            self.texts.len() - 1
        })
    }

    fn get(&self, number: usize) -> &'a str {
        self.texts.get(number).copied().unwrap_or_default()
    }
}

fn level_name(ex: &Exchange, level: u64) -> &str {
    text(ex.get(level).and_then(|e| e.record("SECURITY_CLASSIFICATION_LEVEL")).and_then(<[Param]>::first))
}

/// The class an assignment gives and the items it gives it to; `None` for any other entity. A
/// complex instance holds the class in its `SECURITY_CLASSIFICATION_ASSIGNMENT`.
fn assignment(e: &Entity) -> Option<(u64, &[Param])> {
    let own = e.record("APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT").or_else(|| e.record("CC_DESIGN_SECURITY_CLASSIFICATION"))?;
    let class = e.record("SECURITY_CLASSIFICATION_ASSIGNMENT").unwrap_or(own).first()?.as_ref_id()?;
    Some((class, own.last()?.as_list()?))
}

fn text(p: Option<&Param>) -> &str {
    p.and_then(Param::as_str).unwrap_or("").trim()
}

#[cfg(test)]
#[path = "handling_tests.rs"]
mod tests;
