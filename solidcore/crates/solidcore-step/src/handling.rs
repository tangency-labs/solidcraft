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

/// A security class a file states, with everything it is given to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SecurityClass {
    /// The name of its level, such as `confidential`.
    pub level: String,
    /// Its own name.
    pub name: String,
    /// Why the file has it.
    pub purpose: String,
    /// The items it is given to (entity ids), each once; empty when nothing assigns it.
    pub items: Vec<u64>,
}

impl SecurityClass {
    /// Whether the file gives neither a name nor a purpose: the record a writer adds because its
    /// protocol asks for one.
    pub fn is_bare(&self) -> bool {
        self.name.is_empty() && self.purpose.is_empty()
    }
}

/// Every security class the file states, in file order. Records with the same level, name and
/// purpose are one class with the items of all of them, as many writers repeat the record for
/// every part. Texts are trimmed, and empty where the file gives none.
pub fn read(ex: &Exchange) -> Vec<SecurityClass> {
    let mut found = Vec::new();
    let mut given: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (&id, e) in &ex.entities {
        if e.has("SECURITY_CLASSIFICATION") {
            found.push(id);
        } else if let Some((class, items)) = assignment(e) {
            given.entry(class).or_default().extend(items.iter().filter_map(Param::as_ref_id));
        }
    }
    let mut classes: BTreeMap<(String, String, String), (usize, Vec<u64>)> = BTreeMap::new();
    for (order, id) in found.into_iter().enumerate() {
        let Some(p) = ex.get(id).and_then(|e| e.record("SECURITY_CLASSIFICATION")) else { continue };
        let level = p.get(2).and_then(Param::as_ref_id).and_then(|level| ex.get(level)).and_then(|e| e.record("SECURITY_CLASSIFICATION_LEVEL"));
        let texts = (text(level.and_then(<[Param]>::first)), text(p.first()), text(p.get(1)));
        let (_, items) = classes.entry(texts).or_insert_with(|| (order, Vec::new()));
        items.extend(given.remove(&id).unwrap_or_default());
    }
    let mut classes: Vec<_> = classes.into_iter().collect();
    classes.sort_by_key(|(_, (order, _))| *order);
    let once = |items: Vec<u64>| {
        let mut seen = BTreeSet::new();
        items.into_iter().filter(|item| seen.insert(*item)).collect()
    };
    classes.into_iter().map(|((level, name, purpose), (_, items))| SecurityClass { level, name, purpose, items: once(items) }).collect()
}

/// The class an assignment gives and the items it gives it to; `None` for any other entity. A
/// complex instance holds the class in its `SECURITY_CLASSIFICATION_ASSIGNMENT`.
fn assignment(e: &Entity) -> Option<(u64, &[Param])> {
    let own = e.record("APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT").or_else(|| e.record("CC_DESIGN_SECURITY_CLASSIFICATION"))?;
    let class = e.record("SECURITY_CLASSIFICATION_ASSIGNMENT").unwrap_or(own).first()?.as_ref_id()?;
    Some((class, own.last()?.as_list()?))
}

fn text(p: Option<&Param>) -> String {
    p.and_then(Param::as_str).unwrap_or("").trim().to_string()
}

#[cfg(test)]
#[path = "handling_tests.rs"]
mod tests;
