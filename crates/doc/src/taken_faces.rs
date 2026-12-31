//! Which body each face was on before a feature took that body into the one the face is on now.
//!
//! A face keeps the name of the feature that made it through every join, cut and intersect, but
//! that name does not say whose face it was: a mark on the tool body of a Combine would be lost with
//! the body. The exact history says it: a face of the result that came from a face of another body
//! was on that body until then. Nothing here is worked out from geometry, and a face the history
//! does not name says nothing.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::naming::{NamingOrigin, blend_sides, split_instance, strip_piece};
use crate::{FeatureKind, ModelBody};

/// A face was on `body`, a body of `component`, until feature `by` took that body into another.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Taken {
    pub body: String,
    pub component: u64,
    pub by: u64,
    /// The pattern or mirror of `by` that made the copy the face is on, and took it in itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied: Option<u64>,
}

impl Taken {
    /// The feature the face came to the next body by.
    pub fn came_by(&self) -> u64 {
        self.copied.unwrap_or(self.by)
    }
}

/// The bodies a face was on before the one it is on, the first first.
pub(crate) type Way = Vec<Taken>;

/// The ways of a face, by the faces its names are made of ([`keys`]): a face joined from several,
/// or a blend between two, can have more than one. A face without an entry never left its body.
pub(crate) type TakenFaces = BTreeMap<String, BTreeSet<Way>>;

/// How deep a blend of blends is followed.
const MAX_NESTED: usize = 16;

/// `name` without what tells its pieces and copies apart.
pub(crate) fn key(name: &str) -> &str {
    let mut at = name;
    loop {
        let (base, _) = split_instance(strip_piece(at));
        if base.len() == at.len() {
            return at;
        }
        at = base;
    }
}

/// The two faces a blend's face lies between; `None` for any other face, a role written after a
/// blend's name too (`F5:inner(F4:blend(…))`).
pub(crate) fn sides(name: &str) -> Option<(&str, &str)> {
    let base = key(name);
    let (_, role) = base.split_once(':')?;
    (role.starts_with("blend(") || role.starts_with("blend:")).then(|| blend_sides(base)).flatten()
}

/// What [`TakenFaces`] keeps `name` under: the face itself and, of a blend, the faces it lies between.
fn keys<'a>(name: &'a str, depth: usize, out: &mut BTreeSet<&'a str>) {
    out.insert(key(name));
    if depth < MAX_NESTED
        && let Some((a, b)) = sides(name)
    {
        keys(a, depth + 1, out);
        keys(b, depth + 1, out);
    }
}

fn never_left(ways: &BTreeSet<Way>) -> bool {
    ways.iter().all(Vec::is_empty)
}

/// The ways of one face made of faces with these names, each with its own.
pub(crate) fn together<'a>(faces: impl Iterator<Item = (Vec<&'a str>, &'a TakenFaces)> + Clone) -> TakenFaces {
    let mut out = TakenFaces::new();
    if faces.clone().all(|(_, taken)| taken.is_empty()) {
        return out;
    }
    for (names, taken) in faces {
        let mut held = BTreeSet::new();
        names.into_iter().for_each(|name| keys(name, 0, &mut held));
        held.extend(taken.keys().map(String::as_str));
        for key in held {
            let ways = out.entry(key.to_string()).or_default();
            match taken.get(key) {
                Some(known) => ways.extend(known.iter().cloned()),
                None => _ = ways.insert(Way::new()),
            }
        }
    }
    out.retain(|_, ways| !never_left(ways));
    out
}

/// The ways of the face named `names`, on the body `step` says until then, now that it is taken from it.
pub(crate) fn taken_on(names: &[&str], taken: &TakenFaces, step: &Taken) -> TakenFaces {
    let mut held = BTreeSet::new();
    names.iter().for_each(|name| keys(name, 0, &mut held));
    held.extend(taken.keys().map(String::as_str));
    let on = |way: &Way| way.iter().chain([step]).cloned().collect();
    held.into_iter()
        .map(|key| (key.to_string(), taken.get(key).map_or_else(|| BTreeSet::from([on(&Way::new())]), |ways| ways.iter().map(on).collect())))
        .collect()
}

/// The body of the model before the feature that `b`, which the feature made, goes on from: the
/// target of a Combine, the body of its name, or the one it is a piece of. `None` for a body the
/// feature made anew, a copy too: such a body has marks of its own.
pub(crate) fn goes_on_from<'a>(b: &'a ModelBody, o: &'a NamingOrigin) -> Option<&'a str> {
    if let FeatureKind::Combine { target, .. } = &o.feature.kind {
        return Some(target.as_ref());
    }
    std::iter::once(&b.name).chain(&b.split_from).map(String::as_str).find(|name| o.before.body(name).is_some())
}

/// Whether a feature of this kind can take a body into another one.
pub(crate) fn takes_bodies(f: &crate::Feature) -> bool {
    use crate::Operation::{Cut, Intersect, Join};
    matches!(f.kind, FeatureKind::Combine { .. }) || matches!(crate::eval::feature_operation(f), Some(Join | Cut | Intersect))
}

/// `taken` with the bodies under the names they were given since, in order.
pub(crate) fn renamed<'a>(taken: &'a TakenFaces, names: &[(String, String)]) -> Cow<'a, TakenFaces> {
    if names.is_empty() || taken.is_empty() {
        return Cow::Borrowed(taken);
    }
    let mut out = taken.clone();
    for ways in out.values_mut() {
        *ways = std::mem::take(ways)
            .into_iter()
            .map(|mut way| {
                for step in &mut way {
                    for (old, new) in names {
                        if step.body == *old {
                            step.body.clone_from(new);
                        }
                    }
                }
                way
            })
            .collect();
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blend_is_kept_under_itself_and_the_faces_it_lies_between() {
        assert_eq!(key("F2:side:l1#[F4:top]@F6.1#2"), "F2:side:l1");
        assert_eq!(sides("F5:blend(F1:+x|F2:top#[F1:+z])@F9.2"), Some(("F1:+x", "F2:top#[F1:+z]")));
        assert_eq!(sides("F6:inner(F5:blend(F1:+x|F2:top))"), None);
        let step = Taken { body: "Tool".into(), component: 0, by: 7, copied: None };
        let taken = taken_on(&["F5:blend(F1:+x|F2:top#[F1:+z])"], &TakenFaces::new(), &step);
        assert_eq!(taken.keys().collect::<Vec<_>>(), ["F1:+x", "F2:top", "F5:blend(F1:+x|F2:top#[F1:+z])"]);
        assert!(taken.values().all(|ways| *ways == BTreeSet::from([vec![step.clone()]])));
        // One face made of a face that stayed and one that was taken in: both are said.
        let own = TakenFaces::new();
        let both = together([(vec!["F1:+x"], &own), (vec!["F2:top"], &taken)].into_iter());
        assert!(!both.contains_key("F1:+x") || both["F1:+x"].contains(&Way::new()));
        assert_eq!(both["F2:top"], BTreeSet::from([vec![step]]));
    }
}
