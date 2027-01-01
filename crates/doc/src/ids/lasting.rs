//! Lasting ids (#36632): the id another system keeps for a part, a placement, a face or a
//! requirement, so that a measurement linked to a bore finds the same bore in the next export. The
//! id is worked out from what the design saves, so there is no list to maintain. Nothing saves,
//! exports or shows these ids yet.
//!
//! The id is a version 5 UUID (RFC 9562): SHA-1 over [`NAMESPACE`] and a text, which holds
//!
//! | Item | Parts of the text |
//! |---|---|
//! | Product | `product`, design key, component |
//! | Product version | `version`, design key, component, revision |
//! | Placement | `placement`, design key, occurrence |
//! | Face, edge | `face` or `edge`, design key, component, persistent name |
//! | Tolerance or datum | `frame` or `datum`, design key, annotation |
//! | Dimension | `dimension`, design key, annotation plane, constraint |
//!
//! - Each part is written as its length in bytes, `:`, the part and `,`, so two different lists of
//!   parts never make one text, whatever a revision or a name holds: `("a", "b,c")` is
//!   `1:a,3:b,c,` and `("a,b", "c")` is `3:a,b,1:c,`.
//! - The key and the ids are their 26 characters ([`ObjectId::encode`]). A numbered id is first
//!   replaced by the one [`ObjectId::converted`] gives it, in a name too (`F2:top`), so an id stays
//!   the same when the design's ids are converted (#1017).
//! - A bore's wall is `bore:side:0` in the text with a drill point too, where its name is
//!   `bore:side:1`: a hole as deep as the plate is cut without the point, so a thicker plate would
//!   otherwise change the id.
//! - Labels, part numbers, file names, places and entity numbers are in none of the texts.
//!
//! Where it is not certain that a name stays with its face, there is no id but a reason
//! ([`NoLastingId`]): a wrong id would move a measurement to another face without a message.
//!
//! The texts, their order and [`NAMESPACE`] can't change once a file with these ids is out.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::{self, Write as _};

use sha1::{Digest, Sha1};

use super::ObjectId;
use crate::persistent_name::{Converted, Doubt, EdgeName, FaceName, NameError, PointedBores};
use crate::{Document, FeatureKind, PatternDistance, PatternKind};

/// The namespace of all lasting ids: the version 5 UUID of
/// `https://github.com/tangency-labs/solidcraft/lasting-ids` in RFC 9562's namespace for URLs. It
/// holds no version of the application, because an id has to outlast one.
pub const NAMESPACE: LastingId = LastingId(0xde6a19bb_5ab0_5c5e_8c9a_434d98b0e9b3);

/// A version 5 UUID. It prints in the usual form, `de6a19bb-5ab0-5c5e-8c9a-434d98b0e9b3`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LastingId(u128);

impl LastingId {
    /// The UUID of `name` in `namespace` (RFC 9562, section 5.5).
    fn named(namespace: LastingId, name: &str) -> LastingId {
        let digest = Sha1::new().chain_update(namespace.0.to_be_bytes()).chain_update(name).finalize();
        let mut first = [0u8; 16];
        for (to, from) in first.iter_mut().zip(digest.iter()) {
            *to = *from;
        }
        LastingId(ObjectId::with_version(u128::from_be_bytes(first), 5).bits())
    }

    /// The id of the item these parts tell apart from every other.
    fn of(parts: &[&str]) -> LastingId {
        Self::named(NAMESPACE, &text(parts))
    }

    /// The 128 bits, the most significant first.
    pub const fn bits(self) -> u128 {
        self.0
    }
}

impl fmt::Display for LastingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let group = |shift: u32, digits: u32| (self.0 >> shift) & ((1 << (4 * digits)) - 1);
        write!(f, "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}", group(96, 8), group(80, 4), group(64, 4), group(48, 4), group(0, 12))
    }
}

/// `parts` as one text: see the module notes.
fn text(parts: &[&str]) -> String {
    let mut text = String::new();
    for part in parts {
        // Writing to a `String` does not fail.
        let _ = write!(text, "{}:{part},", part.len());
    }
    text
}

/// Why an item has no lasting id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NoLastingId {
    /// The design has no key yet, or a number stands for it: two designs would share their ids.
    NoKey,
    /// Id 0, which is no placement, tolerance, datum or plane.
    NoObject,
    /// The name does not read, or holds a feature's number in a text that can't be converted.
    Unreadable,
    /// The face is named after a body, not after the feature that made it.
    NoFeature,
    /// A face of a linked design, whose id is the one it has there.
    Linked,
    /// Only a number tells it from its like (`~2`, `#2`, `face:12`, `split:in:2`, `rib2`), and that
    /// number can move on.
    Counted,
    /// The name was worked out from geometry (`exact: false`), which an edit can fool.
    FromGeometry,
    /// A copy in a pattern that numbers its copies one after the other, row by row, or spreads them
    /// evenly: another count gives its name, or a placement's number, to another copy.
    PatternCopy,
    /// Another face or edge of the component has the same name.
    SameName,
}

impl fmt::Display for NoLastingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NoLastingId::NoKey => "the design has no key for lasting ids",
            NoLastingId::NoObject => "id 0 names nothing",
            NoLastingId::Unreadable => "its name can't be read",
            NoLastingId::NoFeature => "it is named after a body, not after the feature that made it",
            NoLastingId::Linked => "it belongs to a linked design",
            NoLastingId::Counted => "only a number tells it apart, and an edit can give the number to another one",
            NoLastingId::FromGeometry => "its name was worked out from geometry, not from the design's history",
            NoLastingId::PatternCopy => "it is a copy in a pattern, and another count can give its name or number to another copy",
            NoLastingId::SameName => "its name occurs more than once in the component",
        })
    }
}

impl std::error::Error for NoLastingId {}

impl From<NameError> for NoLastingId {
    fn from(_: NameError) -> NoLastingId {
        NoLastingId::Unreadable
    }
}

impl From<Doubt> for NoLastingId {
    fn from(doubt: Doubt) -> NoLastingId {
        match doubt {
            Doubt::Counted => NoLastingId::Counted,
            Doubt::Linked => NoLastingId::Linked,
            Doubt::NoFeature => NoLastingId::NoFeature,
            Doubt::Unreadable => NoLastingId::Unreadable,
        }
    }
}

/// A requirement on the model, by the ids the design saves for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement<'a> {
    /// A tolerance (a feature control frame).
    Frame(ObjectId),
    Datum(ObjectId),
    /// A dimension: a constraint of the sketch on an annotation plane.
    Dimension {
        plane: ObjectId,
        constraint: &'a str,
    },
}

/// A face or edge as the model names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelName<'a> {
    pub name: &'a str,
    /// Whether the name follows exact history ([`crate::naming::face_name_exact`]); an edge's does
    /// when the names of all its faces do.
    pub exact: bool,
}

/// What a face or an edge has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NameIds {
    /// Its own id, or why it has none.
    pub own: Result<LastingId, NoLastingId>,
    /// For a piece of a split face, the id the whole face had, which all its pieces share: a link
    /// made before the split finds them by it. An edge of a piece has the id of the edge of the
    /// whole face. `None` for a face that is whole, and where the whole face's name is not certain.
    pub whole: Option<LastingId>,
}

/// What the lasting ids of one design are made with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesignKey {
    /// The design's id key, which gives every numbered id its new id.
    id_key: ObjectId,
    /// What every text starts with after the kind of its item.
    identity: ObjectId,
}

impl DesignKey {
    /// The key of a design whose id key is `id_key`.
    pub fn new(id_key: ObjectId) -> Result<DesignKey, NoLastingId> {
        Self::renewed(id_key, id_key)
    }

    /// The key of a copied design that was given ids of its own: `identity` takes the id key's
    /// place in the texts. The id key itself stays, because it finds the old numbers in drawings
    /// and linking designs (#1017).
    pub fn renewed(id_key: ObjectId, identity: ObjectId) -> Result<DesignKey, NoLastingId> {
        if id_key.number().is_some() || identity.number().is_some() {
            return Err(NoLastingId::NoKey);
        }
        Ok(DesignKey { id_key, identity })
    }

    /// The id an object has once the design's ids are converted.
    fn converted(&self, id: ObjectId) -> ObjectId {
        id.number().map_or(id, |number| ObjectId::converted(self.id_key, number))
    }

    /// The id of an item of kind `kind`, told apart by the object `id` and the `rest`.
    fn item(&self, kind: &str, id: ObjectId, rest: Option<&str>) -> LastingId {
        let (key, id) = (self.identity.encode(), self.converted(id).encode());
        let mut parts = vec![kind, &key, &id];
        parts.extend(rest);
        LastingId::of(&parts)
    }

    /// [`Self::item`] for an object that can't be the root.
    fn object(&self, kind: &str, id: ObjectId, rest: Option<&str>) -> Result<LastingId, NoLastingId> {
        if id.is_nil() { Err(NoLastingId::NoObject) } else { Ok(self.item(kind, id, rest)) }
    }

    /// The id of a component as a product ([`ObjectId::NIL`]: the design's root).
    pub fn product(&self, component: ObjectId) -> LastingId {
        self.item("product", component, None)
    }

    /// The id of one version of a product, `revision` as it is saved (empty: none given).
    pub fn version(&self, component: ObjectId, revision: &str) -> LastingId {
        self.item("version", component, Some(revision))
    }

    /// The id of a placement, which is not part of the ids of what it places: a bore of a bracket
    /// placed twice has one id, and the placements have two. `renumbering` are the design's
    /// [`renumbering_placements`].
    pub fn placement(&self, occurrence: ObjectId, renumbering: &BTreeSet<u64>) -> Result<LastingId, NoLastingId> {
        if occurrence.number().is_some_and(|number| renumbering.contains(&number)) {
            return Err(NoLastingId::PatternCopy);
        }
        self.object("placement", occurrence, None)
    }

    /// The id of a tolerance, a datum or a dimension.
    pub fn requirement(&self, requirement: Requirement<'_>) -> Result<LastingId, NoLastingId> {
        match requirement {
            Requirement::Frame(id) => self.object("frame", id, None),
            Requirement::Datum(id) => self.object("datum", id, None),
            Requirement::Dimension { plane, constraint } => self.object("dimension", plane, Some(constraint)),
        }
    }

    /// The ids of the faces of `component`, in the order of `names`. `names` are all its faces', in
    /// every body, because a name that occurs twice gives no id. `renumbering` are the design's
    /// [`renumbering_patterns`].
    pub fn faces(&self, component: ObjectId, names: &[ModelName<'_>], renumbering: &BTreeSet<u64>) -> Vec<NameIds> {
        self.names("face", component, names, renumbering, |name, pointed| {
            let face = FaceName::parse(name)?;
            let whole = face.stem();
            let written = |face: &FaceName| self.written(|id| face.converted(id, pointed));
            Ok((written(&face), (whole != face).then(|| written(&whole))))
        })
    }

    /// The ids of the edges of `component`, as [`Self::faces`] gives its faces'.
    pub fn edges(&self, component: ObjectId, names: &[ModelName<'_>], renumbering: &BTreeSet<u64>) -> Vec<NameIds> {
        self.names("edge", component, names, renumbering, |name, pointed| {
            let edge = EdgeName::parse(name)?;
            let written = |edge: &EdgeName| self.written(|id| edge.converted(id, pointed));
            Ok((written(&edge), edge.stem().as_ref().map(written)))
        })
    }

    /// A name converted with the design's id key.
    fn written(&self, name: impl Fn(&dyn Fn(crate::persistent_name::FeatureId) -> ObjectId) -> Converted) -> Converted {
        name(&|feature| ObjectId::converted(self.id_key, feature.0))
    }

    /// The ids of `names`, each read as its converted name and, for a piece, that of the whole.
    fn names(
        &self,
        kind: &str,
        component: ObjectId,
        names: &[ModelName<'_>],
        renumbering: &BTreeSet<u64>,
        read: impl Fn(&str, &PointedBores) -> Result<(Converted, Option<Converted>), NameError>,
    ) -> Vec<NameIds> {
        let read_with = |pointed: &PointedBores| -> Vec<_> { names.iter().map(|n| read(n.name, pointed)).collect() };
        let mut read = read_with(&PointedBores::new());
        // Which bores have a drill point is known once all names are read.
        let pointed: PointedBores = read.iter().flatten().flat_map(|(name, _)| &name.pointed).cloned().collect();
        if !pointed.is_empty() {
            read = read_with(&pointed);
        }
        // One text is one id, so it may stand for one face, or for all the pieces of one.
        let (mut own, mut whole) = (BTreeMap::<&str, usize>::new(), BTreeSet::<&str>::new());
        for (name, parent) in read.iter().flatten() {
            *own.entry(name.text.as_str()).or_default() += 1;
            whole.extend(parent.iter().map(|parent| parent.text.as_str()));
        }
        let certain = |name: &Converted, exact: bool| -> Result<(), NoLastingId> {
            match name.doubt {
                Some(doubt) => Err(doubt.into()),
                None if !exact => Err(NoLastingId::FromGeometry),
                None if !name.copied_by.is_disjoint(renumbering) => Err(NoLastingId::PatternCopy),
                None => Ok(()),
            }
        };
        let id = |name: &Converted| self.item(kind, component, Some(&name.text));
        read.iter()
            .zip(names)
            .map(|(read, ModelName { exact, .. })| {
                let (name, parent) = match read {
                    Ok(read) => read,
                    Err(error) => return NameIds { own: Err(error.clone().into()), whole: None },
                };
                let alone = own.get(name.text.as_str()) == Some(&1) && !whole.contains(name.text.as_str());
                NameIds {
                    own: certain(name, *exact).and_then(|()| if alone { Ok(id(name)) } else { Err(NoLastingId::SameName) }),
                    // Two that share a name may be of two faces or edges that shared one before too.
                    whole: parent
                        .as_ref()
                        .filter(|parent| own.get(name.text.as_str()) == Some(&1) && certain(parent, *exact).is_ok())
                        .filter(|parent| !own.contains_key(parent.text.as_str()))
                        .map(id),
                }
            })
            .collect()
    }
}

/// Whether each copy of `pattern` stays where it is when the count changes, as the copies of a row
/// do whose step is given. Copies are numbered one after the other through all rows, so in a pattern
/// in two directions one more in the second direction shifts every later row. Where the step follows
/// from the count, every copy moves: round an axis, over a given extent or length, up to a reference,
/// and spread evenly along a path. A row that fills an extent gets its further copies at the end,
/// unless one always sits at the extent's end.
fn copies_stay(pattern: &PatternKind) -> bool {
    match pattern {
        PatternKind::Rectangular { dir2: Some(_), .. } | PatternKind::Rectangular { reference1: Some(_), .. } => false,
        PatternKind::Rectangular { distance1, copy_at_end1, .. } => match distance1 {
            PatternDistance::CountSpacing | PatternDistance::CountList => true,
            PatternDistance::SpacingExtent => !copy_at_end1,
            PatternDistance::CountExtent | PatternDistance::CountTotal => false,
        },
        PatternKind::Circular { .. } => false,
        PatternKind::Path { extent, even_spacing, .. } => !extent && !even_spacing,
    }
}

/// The patterns and mirrors of `doc` whose copies' numbers (`@F7.2`) can move to other copies when
/// a count changes:
///
/// - a pattern whose copies move with the count ([`copies_stay`]);
/// - a pattern of a pattern or mirror: the copies it copies are its rows;
/// - a mirror of a pattern whose copies do that, or of several patterns and mirrors, which are
///   numbered one after the other too.
///
/// A copy of another kind (a row with a given step, a mirror of one such row) keeps its number, and a
/// pattern of bodies names each copy after the body it is of.
pub fn renumbering_patterns(doc: &Document) -> BTreeSet<u64> {
    /// The features `kind` copies, if it is a pattern or mirror of features.
    fn sources(kind: &FeatureKind) -> Option<&[crate::FeatureId]> {
        match kind {
            FeatureKind::Pattern { features, bodies, components, .. } if bodies.is_empty() && components.is_empty() => Some(features),
            FeatureKind::Mirror { features, bodies, .. } if bodies.is_empty() => Some(features),
            _ => None,
        }
    }
    let copiers: HashMap<u64, &FeatureKind> = doc.features.iter().filter(|f| sources(&f.kind).is_some()).map(|f| (f.id, &f.kind)).collect();
    // In the order of the timeline, where a feature copies earlier ones. One that a hostile file lets
    // copy a later one, or itself, counts as one whose numbers move.
    let (mut found, mut earlier) = (BTreeSet::new(), BTreeSet::new());
    for feature in &doc.features {
        let nested: BTreeSet<u64> = sources(&feature.kind).unwrap_or_default().iter().map(|id| id.0).filter(|id| copiers.contains_key(id)).collect();
        let renumbers = match &feature.kind {
            FeatureKind::Pattern { pattern, .. } => !copies_stay(pattern) || !nested.is_empty(),
            FeatureKind::Mirror { .. } => nested.len() > 1 || !nested.is_disjoint(&found) || !nested.is_subset(&earlier),
            _ => false,
        };
        if renumbers {
            found.insert(feature.id);
        }
        earlier.insert(feature.id);
    }
    found
}

/// The placements of `doc` that can move to another copy's place when a count changes. A pattern of
/// components keeps the placements it made and hands them out again in their order, so they move
/// where the names of [`renumbering_patterns`] do: with the count ([`copies_stay`]) and in a pattern
/// of a pattern. A component listed twice is not certain either, because its two rows of copies are
/// told apart only by their place in the list.
pub fn renumbering_placements(doc: &Document) -> BTreeSet<u64> {
    let made = doc.features.iter().filter_map(|feature| match &feature.kind {
        FeatureKind::Pattern { pattern, components, occurrences, .. } => {
            let twice = components.iter().collect::<BTreeSet<_>>().len() < components.len();
            (!copies_stay(pattern) || twice || components.is_empty()).then_some(occurrences)
        }
        _ => None,
    });
    made.flatten().copied().collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use solidcraft_geom::Vec3Geom as _;

    use super::*;
    use crate::{Document, Model};

    /// The id key of `object.rs`'s tests, a version 4 UUID.
    const ID_KEY: ObjectId = ObjectId::from_random_bits(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
    const PART: ObjectId = ObjectId::numbered(5);

    fn key() -> DesignKey {
        DesignKey::new(ID_KEY).unwrap()
    }

    fn exact<'a>(names: &[&'a str]) -> Vec<ModelName<'a>> {
        names.iter().map(|name| ModelName { name, exact: true }).collect()
    }

    /// What one face of the component has, with F3 a pattern whose copies' numbers move.
    fn face(name: &str) -> NameIds {
        key().faces(PART, &exact(&[name]), &BTreeSet::from([3]))[0]
    }

    fn edge(name: &str) -> NameIds {
        key().edges(PART, &exact(&[name]), &BTreeSet::from([3]))[0]
    }

    /// The example RFC 9562 publishes (appendix A.4), and the namespace made as its notes say.
    #[test]
    fn a_version_5_uuid_is_the_published_one() {
        let of = |last: u128, name: &str| LastingId::named(LastingId(0x6ba7_b810_9dad_11d1_80b4_00c0_4fd4_30c8 + (last << 96)), name);
        assert_eq!(of(0, "www.example.com").to_string(), "2ed6657d-e927-568b-95e1-2665a8aea6a2");
        assert_eq!(of(1, "https://github.com/tangency-labs/solidcraft/lasting-ids"), NAMESPACE);
        assert_eq!(NAMESPACE.to_string(), "de6a19bb-5ab0-5c5e-8c9a-434d98b0e9b3");
        assert_eq!(LastingId(0xa).to_string(), "00000000-0000-0000-0000-00000000000a");
    }

    /// Pinned, each worked out apart from this code from the module notes (Python's `hashlib` for
    /// the converted numbers, `uuid.uuid5` for the id). A change here changes the ids in every
    /// file that holds them.
    #[test]
    fn every_kind_of_item_has_its_pinned_id() {
        let key = key();
        let n = ObjectId::numbered;
        let dimension = |plane, constraint| key.requirement(Requirement::Dimension { plane, constraint });
        let pinned = [
            (Ok(key.product(ObjectId::NIL)), "67a87209-55c4-568e-8b39-5ca373f347e0"),
            (Ok(key.product(PART)), "5b2216c7-0d2b-5103-b02d-6a899a010f45"),
            (Ok(key.version(PART, "A")), "3035ffd8-d66d-55e7-87d1-70f6b13f9b7c"),
            (Ok(key.version(PART, "")), "c7b8842e-c320-5bcf-bab1-fdc2ede89a4c"),
            (Ok(key.version(PART, "Ä,1:β")), "108a220e-9aeb-5c53-a4c1-61f41d096337"),
            (key.placement(n(8), &BTreeSet::new()), "930341b9-9123-5ad0-9f66-df2d729eb9cf"),
            (key.placement(n(9), &BTreeSet::new()), "f0eb8644-3779-526a-bf7e-f14645d97dbb"),
            (key.requirement(Requirement::Frame(n(7))), "d2d0d9a1-47ba-58ea-87ec-f959dee85fc0"),
            (key.requirement(Requirement::Datum(n(7))), "b8b2d6d1-c3d3-5eb4-89f3-1a0574fac617"),
            (dimension(n(4), "k1"), "d0af1780-5ae9-5d44-ae4e-ba53b23469e4"),
            (face("F2:bore:side:0").own, "a75ca08d-a456-515b-a39e-bc4184fe5e28"),
            (face("F3:bore:side:0").own, "64c04f91-9077-5c6c-a0c9-537aa5cc45d9"),
            (face("F1:+z").own, "6701b73b-c270-5478-9e41-f9b0ae5887b0"),
            (face("F1:+z#[F1:-x,F4:-x]").own, "1984d120-0344-5778-96db-1af8bc22a118"),
            (face("F1:+z#[F1:+x,F4:+x]").own, "ffaee9b5-618f-5517-b79e-a7a1e5ff3166"),
            (face("F5:blend(F1:+x|F1:+z)").own, "14ed0b9a-d236-52d6-9ece-9f7fefc75789"),
            (face("F2:bore:side:0@F7.2").own, "dbf4e2c4-72c0-5c42-bba7-b162c3442dab"),
            (face("F4:bottom:F2:top").own, "6724a479-5523-5237-aede-a5e5eac8acc6"),
            (edge("F1:+z|F2:bore:side:0").own, "5c6b078d-7f72-5e59-b0d7-9f978a68a733"),
            (edge("F10:+x|F2:+x").own, "f742619e-4df5-5084-bb23-b55d0a613d68"),
        ];
        for (k, (id, expected)) in pinned.iter().enumerate() {
            assert_eq!(id.unwrap().to_string(), *expected, "row {k}");
        }
        let ids: BTreeSet<_> = pinned.iter().map(|(id, _)| id.unwrap()).collect();
        assert_eq!(ids.len(), pinned.len(), "no two items share an id");
        // A copied design with ids of its own: its key in the texts, the id key for the numbers.
        let copy = DesignKey::renewed(ID_KEY, ObjectId::from_random_bits(1)).unwrap();
        assert_eq!(copy.product(PART).to_string(), "5ecd833c-fe7e-5762-bdfd-e127d13274ea");
        assert_eq!(
            copy.faces(PART, &exact(&["F2:bore:side:0"]), &BTreeSet::new())[0].own.unwrap().to_string(),
            "16aa3816-a776-50bb-8bd1-19cfad0c34ec"
        );
    }

    /// Two different lists of parts never make one text, whatever is in them: every list of up to
    /// three parts of texts chosen to look like the lengths and separators around them.
    #[test]
    fn different_parts_never_make_the_same_text() {
        let parts = ["", ",", ":", "0:,", "1", "1:", "a", "a,", "1:a,", ",1:a", "a,1:a", "é", "e\u{301}", "\u{0}", "⌀", "\u{202e}a", "🙂"];
        let mut lists: Vec<Vec<&str>> = vec![Vec::new()];
        for length in 0..3 {
            let longer: Vec<Vec<&str>> =
                lists.iter().filter(|l| l.len() == length).flat_map(|l| parts.iter().map(move |p| [l.as_slice(), &[*p]].concat())).collect();
            lists.extend(longer);
        }
        let texts: BTreeSet<String> = lists.iter().map(|list| text(list)).collect();
        assert_eq!((lists.len(), texts.len()), (1 + 17 + 17 * 17 + 17 * 17 * 17, lists.len()));
        assert_eq!(text(&["é", ""]), "2:é,0:,");
    }

    /// When a design's numbers become ids (#1017), nothing gets another id: an object's new id gives
    /// what its number gave, and a name is written as the converted design writes it, with the faces
    /// of an edge and around a piece in the order of their new text.
    #[test]
    fn converting_the_designs_numbers_changes_no_id() {
        let key = key();
        let (part, item) = (ObjectId::converted(ID_KEY, 5), ObjectId::converted(ID_KEY, 7));
        assert_eq!(key.product(part), key.product(PART));
        assert_eq!(key.version(part, "B"), key.version(PART, "B"));
        assert_eq!(key.placement(item, &BTreeSet::new()), key.placement(ObjectId::numbered(7), &BTreeSet::new()));
        assert_eq!(key.requirement(Requirement::Datum(item)), key.requirement(Requirement::Datum(ObjectId::numbered(7))));
        assert_eq!(key.faces(part, &exact(&["F2:top"]), &BTreeSet::new()), key.faces(PART, &exact(&["F2:top"]), &BTreeSet::new()));

        let f = |number| format!("F{}", ObjectId::converted(ID_KEY, number));
        let sorted = |mut faces: Vec<String>, by: &str| {
            faces.sort();
            faces.join(by)
        };
        let plain = PointedBores::new();
        let written = |name: &str| key.written(|id| FaceName::parse(name).unwrap().converted(id, &plain)).text;
        assert_eq!(written("F2:side:s1.l4@F7.2"), format!("{}:side:s1.l4@{}.2", f(2), f(7)));
        assert_eq!(written("F3:inner(F2:top)"), format!("{}:inner({}:top)", f(3), f(2)));
        for (a, b) in [(1, 2), (2, 10), (9, 10), (3, 4)] {
            let (x, y) = (format!("{}:+x", f(a)), format!("{}:+y", f(b)));
            let (edge, around) = (sorted(vec![x.clone(), y.clone()], "|"), sorted(vec![x, y], ","));
            for name in [format!("F{a}:+x|F{b}:+y"), format!("F{b}:+y|F{a}:+x")] {
                assert_eq!(key.written(|id| EdgeName::parse(&name).unwrap().converted(id, &plain)).text, edge);
                assert_eq!(written(&format!("F20:blend({name})")), format!("{}:blend({edge})", f(20)));
                assert_eq!(written(&format!("F20:relief({name})")), format!("{}:relief({edge})", f(20)));
                assert_eq!(written(&format!("F1:top#[{}]", name.replace('|', ","))), format!("{}:top#[{around}]", f(1)));
            }
        }
        // The spelling before the parentheses is the same name.
        assert_eq!(face("F5:blend:F1:+x|F1:+z"), face("F5:blend(F1:+x|F1:+z)"));
    }

    /// No design key, or nothing to name: no id.
    #[test]
    fn a_missing_key_and_id_0_give_a_reason() {
        for number in [0, 1, u64::MAX] {
            assert_eq!(DesignKey::new(ObjectId::numbered(number)), Err(NoLastingId::NoKey));
            assert_eq!(DesignKey::renewed(ID_KEY, ObjectId::numbered(number)), Err(NoLastingId::NoKey));
        }
        let key = key();
        assert_eq!(key.placement(ObjectId::NIL, &BTreeSet::new()), Err(NoLastingId::NoObject));
        assert_eq!(key.requirement(Requirement::Frame(ObjectId::NIL)), Err(NoLastingId::NoObject));
        assert_eq!(key.requirement(Requirement::Datum(ObjectId::NIL)), Err(NoLastingId::NoObject));
        assert_eq!(key.requirement(Requirement::Dimension { plane: ObjectId::NIL, constraint: "k1" }), Err(NoLastingId::NoObject));
    }

    /// A name that can move to another face gives the reason, wherever in it the doubt is.
    #[test]
    fn a_name_that_is_not_certain_gives_a_reason_and_no_id() {
        use NoLastingId::*;
        let faces = [
            ("F2:top#2", Counted),
            ("F2:top#[F4:-x]#1", Counted),
            ("F2:face:7", Counted),
            ("F2:face:7#[F4:-x]", Counted),
            ("F2:mesh:0a1b:face:7", Counted),
            ("F2:side:s1.l4", Counted),
            ("F2:fit_zone:3", Counted),
            ("F2:overlap:l1:face:3", Counted),
            ("F2:groove:side:3", Counted),
            ("F2:space3:flank:0", Counted),
            ("F2:space3:root", Counted),
            ("F2:tooth0:root", Counted),
            ("F2:tip3", Counted),
            ("F2:tip3.1", Counted),
            ("F2:root12", Counted),
            ("F2:rib1:side:0", Counted),
            ("F4:bottom:F2:side:s1.l4", Counted),
            ("F4:bottom:F2:rib1:side:0", Counted),
            ("F4:bottom:F2:cap:F1:face:3", Counted),
            ("F4:bottom:F2:cap:F1:side:s1.l4", Counted),
            ("F9:x:F2:bottom:F1:side:s1.l4", Counted),
            ("F2:FormPatch12", Counted),
            ("F1:+z#[F2:split:in:2]", Counted),
            ("F1:+z#[F2:split:left:1.out:2]", Counted),
            ("F1:+z#[F2:fold:1]", Counted),
            ("F5:blend(3)", Counted),
            ("F5:blend(F1:+x|F1:+z~2)", Counted),
            ("F5:inner(F2:top#2)", Counted),
            ("F2:bore:side:0@F3.2", PatternCopy),
            ("F2:bore:side:0@F3.2@F7.1", PatternCopy),
            ("F5:blend(F2:bore:base@F3.2|F2:bore:side:0@F3.2)", PatternCopy),
            ("F1:+z#[F2:side:l1@F3.2]", PatternCopy),
            ("F6:relief(F2:side:l1@F3.2|F2:top)", PatternCopy),
            ("Body1:face:3", NoFeature),
            ("Plate:rim.end", NoFeature),
            ("F0:top", NoFeature),
            ("F5:blend(Body1:face:3|F1:+z)", NoFeature),
            ("F1:+z#[Body1:face:3]", NoFeature),
            ("F2:link:0123456789abcdef", Linked),
            ("F2:split:link:0123456789abcdef", Linked),
            ("F1:+z#[F2:link:0123456789abcdef]", Linked),
            ("F4:bottom:F2:link:0123456789abcdef", Linked),
            ("F4:bottom:F0:top", NoFeature),
            ("F4:side:F2:top", Unreadable),
            ("F4:bottom:F3:side(F2)", Unreadable),
            ("F4:cap:F2", Unreadable),
            ("", Unreadable),
            ("F2:top#[", Unreadable),
            ("a|b", Unreadable),
        ];
        for (name, reason) in faces {
            assert_eq!(face(name).own, Err(reason), "{name}");
        }
        assert_eq!(edge("F1:+z|F2:bore:side:0~2").own, Err(Counted));
        assert_eq!(edge("F1:+z#2|F2:bore:side:0").own, Err(Counted));
        assert_eq!(edge("F1:+z|F2:bore:side:0@F3.1").own, Err(PatternCopy));
        // A copy of a pattern whose numbers stay, a curve that happens to be called F2, points and
        // curves with a number for their id, and the sides a single curve or plane splits off.
        for name in [
            "F2:bore:side:0@F7.2",
            "F2:side:F2",
            "F2:side:4",
            "F2:point:p3:bore:side:0",
            "F2:point:3:csink:side:1",
            "F2:rib0:side:0",
            "F2:bend.end0",
            "F1:+z#[F2:split:in]",
            "F1:+z#[F2:split:-]",
            "F4:bend.inner:F2:side:l1",
        ] {
            assert!(face(name).own.is_ok(), "{name}");
        }
        // Not exact: no id, and none for the face it may be a piece of.
        let guessed = [ModelName { name: "F1:+z#[F4:-x]", exact: false }];
        assert_eq!(key().faces(PART, &guessed, &BTreeSet::new()), [NameIds { own: Err(FromGeometry), whole: None }]);
        // An id in a text in its new spelling could pass for a converted number.
        let spelled = format!("F4:bottom:F{}:top", ObjectId::converted(ID_KEY, 2));
        assert_eq!(face(&spelled).own, Err(Unreadable));
        assert_eq!(face(&spelled.replace("bottom", "side")).own, Err(Unreadable));
        for reason in [NoKey, NoObject, Unreadable, NoFeature, Linked, Counted, FromGeometry, PatternCopy, SameName] {
            assert!(!reason.to_string().is_empty());
        }
    }

    /// A piece of a split face has its own id and leads to the whole face's, as an edge of a piece
    /// does; an edge between two pieces was no edge of the whole face.
    #[test]
    fn a_piece_leads_to_the_id_of_the_whole_face() {
        let top = face("F1:+z");
        assert_eq!(top.whole, None);
        let (left, right) = (face("F1:+z#[F1:-x,F4:-x]"), face("F1:+z#[F1:+x,F4:+x]"));
        assert_ne!(left.own, right.own);
        assert_eq!((left.whole, right.whole), (top.own.ok(), top.own.ok()));
        // Only a number tells this one apart, but not from which face it is.
        assert_eq!(face("F1:+z#2"), NameIds { own: Err(NoLastingId::Counted), whole: top.own.ok() });
        // The piece of a copy belongs to the copy.
        assert_eq!(face("F1:+z@F7.1#[F8:-x]").whole, face("F1:+z@F7.1").own.ok());
        assert_eq!(face("F1:+z@F3.1#[F8:-x]"), NameIds { own: Err(NoLastingId::PatternCopy), whole: None });
        // The piece was there before the fillet, so the fillet's face is whole.
        assert_eq!(face("F5:blend(F1:+x|F1:+z#[F4:+x])").whole, None);

        let rim = edge("F1:+x|F1:+z");
        assert_eq!(edge("F1:+x|F1:+z#[F1:+x,F4:+x]").whole, rim.own.ok());
        assert_eq!(rim.whole, None);
        assert_eq!(edge("F1:+z#[F1:+x]|F1:+z#[F1:-x]").whole, None);
        // One of several edges between two faces: which edge of the whole faces it was is not certain.
        assert_eq!(edge("F1:+x|F1:+z#[F4:+x]~2"), NameIds { own: Err(NoLastingId::Counted), whole: None });
        // The same in two bodies, where no number tells the two edges apart.
        let same = ["F1:+x|F1:+z#[F4:+x]", "F1:+x|F1:+z#[F4:+x]", "F1:+y|F1:+z#[F4:+x]"];
        let ids = key().edges(PART, &exact(&same), &BTreeSet::new());
        assert_eq!(ids[..2], [NameIds { own: Err(NoLastingId::SameName), whole: None }; 2]);
        assert_eq!(ids[2].whole, edge("F1:+y|F1:+z").own.ok());
    }

    /// The wall of a bore has one id with a drill point and without, though the two tools' names
    /// differ: `bore:side:1` and `bore:side:0`. The face a bore that starts inside the part begins
    /// at is never taken for the wall. Pinned as [`every_kind_of_item_has_its_pinned_id`] is.
    #[test]
    fn a_bores_wall_has_one_id_with_a_drill_point_and_without() {
        let wall = face("F2:bore:side:0").own;
        assert_eq!(face("F2:bore:side:1").own, wall);
        assert_eq!(wall.unwrap().to_string(), "a75ca08d-a456-515b-a39e-bc4184fe5e28");
        assert_eq!(edge("F1:+z|F2:bore:side:1").own, edge("F1:+z|F2:bore:side:0").own);
        for (pointed, plain) in [
            ("F2:bore:side:1@F7.2", "F2:bore:side:0@F7.2"),
            ("F2:point:p3:bore:side:1", "F2:point:p3:bore:side:0"),
            ("F2:point-digest:0c1d:bore:side:1", "F2:point-digest:0c1d:bore:side:0"),
            ("F5:blend(F1:+z|F2:bore:side:1)", "F5:blend(F1:+z|F2:bore:side:0)"),
            ("F1:+z#[F2:bore:side:1]", "F1:+z#[F2:bore:side:0]"),
        ] {
            assert_eq!(face(pointed).own.unwrap(), face(plain).own.unwrap(), "{pointed}");
        }
        // Other tools have one profile, so their segments are as they are.
        for name in ["F2:cbore:side:1", "F2:csink:side:1", "F2:point:p3:csink:side:1", "F2:point-digest:0c1d:csink:side:1", "F2:post:side:1"] {
            assert_ne!(face(name).own.unwrap(), face(&name.replace("side:1", "side:0")).own.unwrap(), "{name}");
        }

        let ids =
            |names: &[&str]| -> Vec<LastingId> { key().faces(PART, &exact(names), &BTreeSet::new()).iter().map(|id| id.own.unwrap()).collect() };
        let plain = ids(&["F2:bore:top", "F2:bore:side:0", "F2:bore:side:0@F7.1", "F8:point:p1:bore:side:0"]);
        let pointed = ids(&["F2:bore:side:0", "F2:bore:side:1", "F2:bore:side:2", "F2:bore:side:0@F7.1", "F8:point:p1:bore:side:0"]);
        assert_eq!(pointed.iter().collect::<BTreeSet<_>>().len(), 5);
        assert_eq!([pointed[0], pointed[1], pointed[3], pointed[4]], plain[..], "only the bore with the point has another start");
        // The edges tell by all of theirs.
        let edges =
            |names: &[&str]| -> Vec<LastingId> { key().edges(PART, &exact(names), &BTreeSet::new()).iter().map(|id| id.own.unwrap()).collect() };
        assert_eq!(edges(&["F2:bore:side:0|F2:bore:side:1", "F1:+z|F2:bore:side:1"]), edges(&["F2:bore:side:0|F2:bore:top", "F1:+z|F2:bore:side:0"]));
    }

    /// One id stands for one face: a name two faces share gives none, however it is spelled, and a
    /// whole face that is called as the face others are pieces of leaves the id to nobody.
    #[test]
    fn a_name_that_occurs_twice_gives_no_id() {
        let ids = |names: &[&str]| key().faces(PART, &exact(names), &BTreeSet::new());
        let twice = ids(&["F1:+z", "F2:top", "F1:+z", "F5:blend:F1:+x|F1:+y", "F5:blend(F1:+x|F1:+y)"]);
        let same = Err(NoLastingId::SameName);
        assert_eq!(twice.iter().map(|id| id.own.is_ok()).collect::<Vec<_>>(), [false, true, false, false, false]);
        assert!(twice.iter().filter(|id| id.own.is_err()).all(|id| id.own == same));
        let both = ids(&["F1:+z", "F1:+z#[F4:-x]", "F1:+z#[F4:+x]"]);
        assert_eq!(both[0].own, same);
        assert!(both[1..].iter().all(|piece| piece.own.is_ok() && piece.whole.is_none()));
        // The same name in another component is another face.
        let other = key().faces(ObjectId::numbered(6), &exact(&["F1:+z"]), &BTreeSet::new());
        assert_ne!(other[0].own, face("F1:+z").own);
    }

    /// Names from a hostile file: an id or a reason, and never one id for two names.
    #[test]
    fn hostile_names_never_panic_or_share_an_id() {
        let deep = |open: &str, close: &str, n: usize| format!("{}F1:+x{}", open.repeat(n), close.repeat(n));
        let max = u64::MAX;
        let mut names: Vec<String> = [
            "|",
            "||",
            "#[",
            "#[]",
            "x#[]",
            "]",
            "F1:",
            "F1::",
            "F1:::",
            ":",
            "F:",
            "F1:blend(",
            "F1:blend()",
            "F1:relief()",
            "F1:side()",
            "F1:edge:F2:",
            "F01:top",
            "F1:top ",
            "F1:\u{0}",
            "F1:side:e\u{301}",
            "F1:side:é",
            "F1:side:🙂",
            "F1:side:曲線F10",
            "F1:side:F",
            "F1:F2",
            "F1:F2:F3",
            "F1:x:F2:y:F3:z",
            "F1:bottom:F2:(",
            "F1:x(F2:y)",
            "F99999999999999999999:top",
            "F1:top@F",
            "F1:top@F2.",
            "F1:top@F2.99999999999",
            "F1:top#99999999999",
            "F1:side:\u{202e}l1",
        ]
        .map(str::to_string)
        .to_vec();
        names.extend([
            format!("F{max}:top@F{max}.{}", u32::MAX),
            format!("F{max}:top"),
            deep("F1:inner(", ")", 8),
            deep("F1:inner(", ")", 40),
            deep("F1:relief(", ")", 24),
            deep("F1:top#[", "]", 24),
            format!("F1:side:{}", "é".repeat(200_000)),
            format!("F1:top#[{}]", vec!["F1:+x"; 20_000].join(",")),
            "F1:x:".repeat(50_000),
            "x".repeat(crate::persistent_name::MAX_NAME_LEN + 1),
        ]);
        let given: Vec<ModelName<'_>> = names.iter().map(|name| ModelName { name, exact: true }).collect();
        for ids in [key().faces(PART, &given, &BTreeSet::new()), key().edges(PART, &given, &BTreeSet::new())] {
            assert_eq!(ids.len(), names.len());
            let own: Vec<LastingId> = ids.iter().filter_map(|id| id.own.ok()).collect();
            assert!(own.len() > 5, "{ids:?}");
            assert_eq!(own.iter().collect::<BTreeSet<_>>().len(), own.len());
        }
        for text in ["", "\u{0}", "⌀,1:x,", &"é".repeat(100_000)] {
            assert_ne!(key().version(PART, text), key().version(PART, &format!("{text},")));
            assert!(key().requirement(Requirement::Dimension { plane: ObjectId::numbered(4), constraint: text }).is_ok());
        }
    }

    /// A design of `features` in component 5 (a bracket), placed twice (8 and 9), built.
    fn built(features: &[Value]) -> (Document, Model) {
        let mut features = features.to_vec();
        for feature in &mut features {
            feature["component"] = json!(5);
        }
        let mut doc = Document::new("Bracket");
        doc.components = serde_json::from_value(json!([{"id": 5, "name": "Bracket"}])).unwrap();
        doc.occurrences =
            serde_json::from_value(json!([{"id": 8, "component": 5, "name": "Bracket:1"}, {"id": 9, "component": 5, "name": "Bracket:2"}])).unwrap();
        doc.features = serde_json::from_value(Value::Array(features)).unwrap();
        let model = evaluated(&doc);
        (doc, model)
    }

    fn evaluated(doc: &Document) -> Model {
        let mut model = Model::new();
        model.evaluate(doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
        model
    }

    fn plate() -> Value {
        json!({"id": 1, "name": "Plate", "type": "box", "corner": [0, 0, 0], "length": "80", "width": "60", "height": "12"})
    }

    fn bore(id: u64, x: f64, y: f64) -> Value {
        json!({"id": id, "name": format!("Bore{id}"), "type": "hole", "position": [x, y, 12], "direction": [0, 0, -1], "diameter": "6"})
    }

    fn row(id: u64, copies: &[u64], dir: [f64; 3], count: u32, spacing: f64) -> Value {
        json!({"id": id, "name": format!("Row{id}"), "type": "pattern", "features": copies, "pattern":
            {"type": "rectangular", "dir1": dir, "count1": count.to_string(), "spacing1": spacing.to_string()}})
    }

    fn grid(count1: u32, count2: u32) -> Value {
        let mut grid = row(3, &[2], [1.0, 0.0, 0.0], count1, 24.0);
        for (field, value) in [("dir2", json!([0, 1, 0])), ("count2", json!(count2.to_string())), ("spacing2", json!("14"))] {
            grid["pattern"][field] = value;
        }
        grid
    }

    /// The ids of the component's faces, by name. `backwards` takes the faces in the other order.
    fn face_ids(doc: &Document, model: &Model, backwards: bool) -> BTreeMap<String, NameIds> {
        let mut names: Vec<(String, bool)> = Vec::new();
        for body in &model.state().bodies {
            assert_eq!(doc.model_body_component(body), 5);
            names.extend(crate::naming::face_names(body).iter().enumerate().map(|(i, n)| (n.clone(), crate::naming::face_name_exact(body, i))));
        }
        if backwards {
            names.reverse();
        }
        let given: Vec<ModelName<'_>> = names.iter().map(|(name, exact)| ModelName { name, exact: *exact }).collect();
        let ids = key().faces(PART, &given, &renumbering_patterns(doc));
        names.iter().map(|(name, _)| name.clone()).zip(ids).collect()
    }

    /// The bores' walls by the place of their axis, to a whole millimetre.
    fn walls(doc: &Document, model: &Model) -> BTreeMap<(i64, i64), (String, NameIds)> {
        let ids = face_ids(doc, model, false);
        let mut found = BTreeMap::new();
        for body in &model.state().bodies {
            for (i, name) in crate::naming::face_names(body).iter().enumerate() {
                if let Some(solidcraft_kernel::FaceSurface::Cylinder { origin, .. }) = solidcraft_kernel::face_surface(&body.body, i) {
                    found.insert((origin.x.round() as i64, origin.y.round() as i64), (name.clone(), ids[name]));
                }
            }
        }
        found
    }

    /// Two equal bores in a bracket placed twice: each bore has one id, the same whichever order the
    /// faces are gone through, and the two placements have two ids of their own.
    #[test]
    fn two_equal_bores_in_two_placements_stay_apart() {
        let (doc, model) = built(&[plate(), bore(2, 20.0, 30.0), bore(3, 60.0, 30.0)]);
        let ids = face_ids(&doc, &model, false);
        assert_eq!(ids, face_ids(&doc, &model, true));
        assert_eq!(ids.len(), 8, "six sides and two bores: {ids:?}");
        assert!(ids.values().all(|id| id.own.is_ok() && id.whole.is_none()), "{ids:?}");
        assert_eq!(ids["F2:bore:side:0"].own.unwrap().to_string(), "a75ca08d-a456-515b-a39e-bc4184fe5e28");
        assert_eq!(ids["F3:bore:side:0"].own.unwrap().to_string(), "64c04f91-9077-5c6c-a0c9-537aa5cc45d9");
        let placed: BTreeSet<LastingId> =
            doc.occurrences.iter().map(|o| key().placement(ObjectId::numbered(o.id), &renumbering_placements(&doc)).unwrap()).collect();
        assert_eq!(placed.len(), 2);
    }

    /// Two bores of one hole feature at two points of a sketch are named after their points. When one
    /// point goes, the other bore keeps its id.
    #[test]
    fn a_bore_at_a_sketch_point_keeps_its_id_when_another_point_goes() {
        let mut sketch = solidcraft_sketch::Sketch::new();
        let mut point = |x, y| {
            let i = sketch.add_point(cad_values::Vec2::new(x, y), None).unwrap();
            sketch.points[i].id.clone()
        };
        let (first, second) = (point(20.0, 30.0), point(60.0, 30.0));
        let points = json!({"id": 2, "name": "Points", "type": "sketch", "plane": {"type": "origin", "name": "XY"}, "sketch": sketch});
        let drilled = |ids: &[&str]| {
            let mut hole = bore(3, 0.0, 0.0);
            hole["points"] = json!({"sketch": 2, "ids": ids});
            let (doc, model) = built(&[plate(), points.clone(), hole]);
            walls(&doc, &model)
        };
        let (both, one) = (drilled(&[&first, &second]), drilled(&[&second]));
        assert_eq!((both.len(), one.len()), (2, 1));
        assert_ne!(both[&(20, 30)].1.own.unwrap(), both[&(60, 30)].1.own.unwrap());
        assert_eq!(one[&(60, 30)], both[&(60, 30)]);
    }

    /// A bore at a sketch point keeps the id of its wall when the plate gets thicker, which leaves
    /// it blind with a drill point. So does one at a point with a long id, whose name has a digest
    /// of it. The face a bore that starts inside the plate begins at never has the wall's id.
    #[test]
    fn a_bore_at_a_sketch_point_keeps_its_id_through_and_blind() {
        let long = format!("Bolt circle, hole {}", "x".repeat(80));
        for (point, role) in [("centre", "point:centre:"), (long.as_str(), "point-digest:")] {
            let drilled = |height: u32, from: f64, tip: Option<&str>| {
                let mut sketch = solidcraft_sketch::Sketch::new();
                let i = sketch.add_point(cad_values::Vec2::new(20.0, 30.0), None).unwrap();
                sketch.points[i].id = point.into();
                let plane = json!({"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": from.to_string()});
                let points = json!({"id": 2, "name": "Points", "type": "sketch", "plane": plane, "sketch": sketch});
                let (mut plate, mut hole) = (plate(), bore(3, 0.0, 0.0));
                plate["height"] = json!(height.to_string());
                hole["points"] = json!({"sketch": 2, "ids": [point]});
                hole["depth"] = json!("8");
                if let Some(tip) = tip {
                    hole["hole"] = json!({"type": "drilled", "tip_angle": tip});
                }
                let (doc, model) = built(&[plate, points, hole]);
                let walls = walls(&doc, &model);
                assert_eq!(walls.len(), 1);
                let (name, id) = walls[&(20, 30)].clone();
                assert!(name.starts_with(&format!("F3:{role}")), "{name}");
                (name, id.own.unwrap(), face_ids(&doc, &model, false))
            };
            let (through, blind) = (drilled(8, 0.0, Some("118 deg")), drilled(12, 0.0, Some("118 deg")));
            assert!(through.0.ends_with(":bore:side:0") && blind.0.ends_with(":bore:side:1"), "{} {}", through.0, blind.0);
            assert_eq!(through.1, blind.1, "one wall, one id");

            let (plain, pointed) = (drilled(20, 10.0, None), drilled(20, 10.0, Some("118 deg")));
            assert_eq!((plain.1, pointed.1), (blind.1, blind.1));
            let (top, start) = (plain.0.replace(":side:0", ":top"), pointed.0.replace(":side:1", ":side:0"));
            let start = pointed.2[&start].own.unwrap();
            assert_ne!(start, pointed.1, "the face it starts at isn't the wall");
            assert_eq!(start, plain.2[&top].own.unwrap());
        }
    }

    /// Renaming the design, the part, the placements, the features and the body, giving the part a
    /// number and changing a size keeps every id.
    #[test]
    fn renaming_changes_no_id() {
        let (mut doc, model) = built(&[plate(), bore(2, 20.0, 30.0), bore(3, 60.0, 30.0)]);
        let before = face_ids(&doc, &model, false);
        let body = model.state().bodies[0].name.clone();
        doc.name = "Halter ⌀6".into();
        doc.components[0].name = "Halter".into();
        doc.components[0].metadata = serde_json::from_value(json!({"part_number": "4711"})).unwrap();
        for occurrence in &mut doc.occurrences {
            occurrence.name = format!("Halter {}", occurrence.id);
        }
        for (i, feature) in doc.features.iter_mut().enumerate() {
            feature.name = format!("Schritt {i}");
        }
        doc.features[0].body_names = vec!["Grundkörper".into()];
        let FeatureKind::Box { height, .. } = &mut doc.features[0].kind else { panic!("the plate is a box") };
        *height = "10".into();
        let model = evaluated(&doc);
        assert_ne!(model.state().bodies[0].name, body);
        assert_eq!(face_ids(&doc, &model, false), before);
    }

    /// A slot through the top splits it: the pieces have ids of their own and lead to the id the
    /// top had, and every other face keeps its id. So do the edges.
    #[test]
    fn splitting_a_face_keeps_the_other_ids_and_leads_from_the_old_one_to_the_pieces() {
        let slot =
            json!({"id": 4, "name": "Slot", "type": "box", "corner": [38, -1, 8], "length": "4", "width": "62", "height": "5", "operation": "cut"});
        let (doc, model) = built(&[plate(), bore(2, 20.0, 30.0), bore(3, 60.0, 30.0)]);
        let (cut_doc, cut_model) = built(&[plate(), bore(2, 20.0, 30.0), bore(3, 60.0, 30.0), slot]);
        let (before, after) = (face_ids(&doc, &model, false), face_ids(&cut_doc, &cut_model, false));
        for (name, id) in before.iter().filter(|(name, _)| *name != "F1:+z") {
            assert_eq!(after.get(name), Some(id), "{name}");
        }
        let top = before["F1:+z"].own.unwrap();
        let pieces: Vec<&NameIds> = after.iter().filter(|(name, _)| name.starts_with("F1:+z")).map(|(_, id)| id).collect();
        assert_eq!(pieces.len(), 2, "{after:?}");
        assert!(pieces.iter().all(|piece| piece.whole == Some(top)), "{pieces:?}");
        let own: BTreeSet<LastingId> = pieces.iter().map(|piece| piece.own.unwrap()).chain([top]).collect();
        assert_eq!(own.len(), 3, "two pieces and the whole face have three ids");

        let edges = |doc: &Document, model: &Model| -> BTreeMap<String, NameIds> {
            let names = crate::naming::edge_names(&model.state().bodies[0]);
            let given: Vec<ModelName<'_>> = names.iter().map(|name| ModelName { name, exact: true }).collect();
            let ids = key().edges(PART, &given, &renumbering_patterns(doc));
            names.iter().cloned().zip(ids).collect()
        };
        let (before, after) = (edges(&doc, &model), edges(&cut_doc, &cut_model));
        let rim = before["F1:+z|F2:bore:side:0"].own.unwrap();
        let found: Vec<&NameIds> = after.values().filter(|id| id.whole == Some(rim)).collect();
        assert_eq!(found.len(), 1, "the bore's upper rim is on one piece: {after:?}");
        assert_eq!(after["F1:-z|F2:bore:side:0"], before["F1:-z|F2:bore:side:0"]);
    }

    /// The bore at (8, 8) patterned 2 × 2, then 2 × 3: `@F3.2` moves from the bore at (32, 8) to the
    /// one at (8, 36), and its name still counts as exact. So the copies have a reason, and what
    /// stays certain keeps its id.
    #[test]
    fn copies_in_two_directions_give_a_reason_because_their_names_move() {
        let (doc, model) = built(&[plate(), bore(2, 8.0, 8.0), grid(2, 2)]);
        let (more_doc, more_model) = built(&[plate(), bore(2, 8.0, 8.0), grid(2, 3)]);
        assert_eq!(renumbering_patterns(&doc), BTreeSet::from([3]));
        let (two, three) = (walls(&doc, &model), walls(&more_doc, &more_model));
        assert_eq!((two.len(), three.len()), (4, 6));
        assert_eq!((two[&(32, 8)].0.as_str(), three[&(8, 36)].0.as_str()), ("F2:bore:side:0@F3.2", "F2:bore:side:0@F3.2"));
        for walls in [&two, &three] {
            for (at, (name, id)) in walls {
                let expected = if *at == (8, 8) { face("F2:bore:side:0").own } else { Err(NoLastingId::PatternCopy) };
                assert_eq!(id.own, expected, "{name} at {at:?}");
            }
        }
        let sides = |doc, model| face_ids(doc, model, false).into_iter().filter(|(name, _)| name.starts_with("F1:")).collect::<Vec<_>>();
        assert_eq!(sides(&doc, &model), sides(&more_doc, &more_model));
        assert!(sides(&doc, &model).iter().all(|(_, id)| id.own.is_ok()));
    }

    /// A bore keeps the id of its wall through a plate that gets thicker, which leaves it blind, and
    /// through a drill point that is added or taken away. The face a bore that starts inside the
    /// plate begins at has an id of its own, the same with a point and without.
    #[test]
    fn a_bore_keeps_its_id_through_and_blind_with_a_drill_point_and_without() {
        let drilled = |height: u32, depth: Option<&str>, tip: Option<&str>, at: Option<f64>| {
            let (mut plate, mut hole) = (plate(), bore(2, 20.0, 30.0));
            plate["height"] = json!(height.to_string());
            hole["position"] = json!([20, 30, at.unwrap_or(height.into())]);
            if at.is_some() {
                hole["from_position"] = json!(true);
            }
            if let Some(depth) = depth {
                hole["depth"] = json!(depth);
            }
            if let Some(tip) = tip {
                hole["hole"] = json!({"type": "drilled", "tip_angle": tip});
            }
            built(&[plate, hole])
        };
        let wall = face("F2:bore:side:0").own.unwrap();
        let mut names = BTreeSet::new();
        for (height, depth, tip) in [
            (12, None, None),
            (12, None, Some("118 deg")),
            (12, Some("8"), None),
            (12, Some("8"), Some("118 deg")),
            (8, Some("8"), Some("118 deg")),
            (7, Some("8"), Some("118 deg")),
            (30, Some("8"), Some("118 deg")),
        ] {
            let (doc, model) = drilled(height, depth, tip, None);
            let walls = walls(&doc, &model);
            let (name, id) = &walls[&(20, 30)];
            assert_eq!((walls.len(), id.own), (1, Ok(wall)), "{name} in a plate of {height} with {depth:?} and {tip:?}");
            names.insert(name.clone());
            let ids = face_ids(&doc, &model, false);
            assert!(ids.values().all(|id| id.own.is_ok()), "{ids:?}");
        }
        assert_eq!(names.into_iter().collect::<Vec<_>>(), ["F2:bore:side:0", "F2:bore:side:1"], "both tools are used");

        let inside = |tip| {
            let (doc, model) = drilled(12, Some("5"), tip, Some(9.0));
            assert_eq!(walls(&doc, &model)[&(20, 30)].1.own, Ok(wall));
            face_ids(&doc, &model, false)
        };
        let (plain, pointed) = (inside(None), inside(Some("118 deg")));
        assert_eq!((plain.len(), pointed.len()), (9, 9), "six sides, the wall, its start and its end: {plain:?} {pointed:?}");
        assert_eq!(pointed["F2:bore:side:0"], plain["F2:bore:top"]);
        assert!(plain["F2:bore:top"].own.is_ok_and(|start| start != wall));
    }

    fn pattern(id: u64, copies: &[u64], pattern: Value) -> Value {
        json!({"id": id, "name": format!("Pattern{id}"), "type": "pattern", "features": copies, "pattern": pattern})
    }

    fn ring(id: u64, copies: &[u64], centre: [f64; 3], count: u32) -> Value {
        pattern(
            id,
            copies,
            json!({"type": "circular", "origin": centre.map(|c| c.to_string()), "axis": [0, 0, 1], "count": count.to_string(), "angle": "360 deg"}),
        )
    }

    /// Copies spread evenly all move when there are more of them: of three bores round an axis,
    /// `@F3.1` is the one at 120°, of six `@F3.2` is. The same in a row over a given extent. So the
    /// copies have a reason, those of a mirror of them too, and the bore they are copies of has its id.
    #[test]
    fn copies_spread_evenly_give_a_reason_because_their_names_move() {
        let over = |count: u32| {
            pattern(
                3,
                &[2],
                json!({"type": "rectangular", "dir1": [1, 0, 0], "count1": count.to_string(), "spacing1": "1", "distance1": "count_extent", "extent1": "48"}),
            )
        };
        let centre = [40.0, 30.0, 0.0];
        // The seed, how it is patterned before and after, and a bore that is there both times with
        // its name of either.
        let cases = [((60, 30), ring(3, &[2], centre, 3), ring(3, &[2], centre, 6), (30, 47)), ((8, 8), over(3), over(5), (32, 8))];
        for (seed, before, after, bore_at) in cases {
            let ids = |pattern: &Value| {
                let (doc, model) = built(&[plate(), bore(2, seed.0 as f64, seed.1 as f64), pattern.clone()]);
                assert_eq!(renumbering_patterns(&doc), BTreeSet::from([3]));
                walls(&doc, &model)
            };
            let (few, more) = (ids(&before), ids(&after));
            assert_eq!((few[&bore_at].0.as_str(), more[&bore_at].0.as_str()), ("F2:bore:side:0@F3.1", "F2:bore:side:0@F3.2"));
            for walls in [&few, &more] {
                for (at, (name, id)) in walls {
                    let expected = if *at == seed { face("F2:bore:side:0").own } else { Err(NoLastingId::PatternCopy) };
                    assert_eq!((id.own, id.whole), (expected, None), "{name} at {at:?}");
                }
            }
        }
    }

    /// Which patterns leave every copy where it is when there are more of them, for the names of
    /// features' copies and for placements: a row whose step is given does.
    #[test]
    fn only_a_row_with_a_given_step_keeps_its_copies_numbers() {
        let along = |fields: Value| {
            let mut row = json!({"type": "rectangular", "dir1": [1, 0, 0], "count1": "3", "spacing1": "10"});
            row.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
            row
        };
        let path = |fields: Value| {
            let mut path = json!({"type": "path", "path_sketch": 1, "path": ["l1"], "count": "3", "spacing": "10"});
            path.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
            path
        };
        let kept = [
            along(json!({})),
            along(json!({"alignment": "center"})),
            along(json!({"distance1": "count_list", "spacing_list1": ["10", "14"]})),
            along(json!({"distance1": "spacing_extent", "extent1": "48"})),
            path(json!({})),
            path(json!({"straight_spacing": true})),
        ];
        let moved = [
            along(json!({"dir2": [0, 1, 0], "count2": "2", "spacing2": "9"})),
            along(json!({"distance1": "count_extent", "extent1": "48"})),
            along(json!({"distance1": "count_total", "extent1": "48"})),
            along(json!({"distance1": "spacing_extent", "extent1": "48", "copy_at_end1": true})),
            along(json!({"reference1": {"target": {"type": "plane", "plane": {"type": "origin", "name": "YZ"}}, "offset": "0"}})),
            ring(3, &[], [0.0; 3], 3)["pattern"].clone(),
            path(json!({"extent": true})),
            path(json!({"even_spacing": true})),
        ];
        for (found, patterns) in [(false, &kept[..]), (true, &moved[..])] {
            for kind in patterns {
                let mut doc = Document::new("Patterns");
                let mut parts = pattern(4, &[], kind.clone());
                parts["components"] = json!([5]);
                parts["occurrences"] = json!([8]);
                let mirror = json!({"id": 5, "name": "M5", "type": "mirror", "features": [3], "plane": {"type": "origin", "name": "YZ"}});
                doc.features = serde_json::from_value(json!([bore(2, 8.0, 8.0), pattern(3, &[2], kind.clone()), parts, mirror])).unwrap();
                let (features, placements) = if found { (BTreeSet::from([3, 4, 5]), BTreeSet::from([8])) } else { Default::default() };
                assert_eq!((renumbering_patterns(&doc), renumbering_placements(&doc)), (features, placements), "{kind}");
            }
        }
    }

    /// The ribs of a boss are spread evenly from the first one: with four of them, the second is no
    /// longer opposite the first but beside it.
    #[test]
    fn a_boss_with_more_ribs_moves_all_but_the_first() {
        let outer_ends = |ribs: u32| {
            let boss = json!({"id": 2, "name": "Boss", "type": "boss", "position": [40, 30, 12], "diameter": "10", "height": "12",
                "ribs": ribs.to_string(), "rib_thickness": "2", "rib_length": "6", "rib_offset": "2"});
            let (doc, model) = built(&[plate(), boss]);
            let ids = face_ids(&doc, &model, false);
            let mut ends = BTreeMap::new();
            for body in &model.state().bodies {
                for (i, name) in crate::naming::face_names(body).iter().enumerate() {
                    // The end of a rib, 11 mm from the boss's axis.
                    if let Some(solidcraft_kernel::FaceSurface::Plane { normal, point }) = solidcraft_kernel::face_surface(&body.body, i) {
                        let normal = normal.vec();
                        let out = (point - cad_values::Vec3::new(40.0, 30.0, 12.0)).dot(normal);
                        if name.starts_with("F2:rib") && (out - 11.0).abs() < 1e-6 {
                            ends.insert(name.clone(), (normal, ids[name].own));
                        }
                    }
                }
            }
            ends
        };
        let (two, four) = (outer_ends(2), outer_ends(4));
        assert_eq!((two.len(), four.len()), (2, 4), "{two:?} {four:?}");
        let (first, second) = (two.keys().next().unwrap(), two.keys().nth(1).unwrap());
        assert!(first.starts_with("F2:rib0:") && second.starts_with("F2:rib1:"), "{two:?}");
        // How the rib called `name` lies to the first one: 1 along it, 0 square to it, -1 opposite.
        let to_first = |ends: &BTreeMap<String, (cad_values::Vec3, Result<LastingId, NoLastingId>)>, name| ends[name].0.dot(two[first].0).round();
        assert_eq!([to_first(&two, first), to_first(&four, first)], [1.0, 1.0]);
        assert_eq!([to_first(&two, second), to_first(&four, second)], [-1.0, 0.0], "the name moves from 180° to 90°");
        assert!(two[first].1.is_ok() && two[first].1 == four[first].1, "{two:?} {four:?}");
        for (name, (_, id)) in two.iter().chain(&four).filter(|(name, _)| *name != first) {
            assert_eq!(*id, Err(NoLastingId::Counted), "{name}");
        }
    }

    /// The placements' ids by where they are, to a whole millimetre.
    fn placements(doc: &Document) -> BTreeMap<(i64, i64), Result<LastingId, NoLastingId>> {
        let renumbering = renumbering_placements(doc);
        let place = |o: &crate::Occurrence| (o.transform[3][0].round() as i64, o.transform[3][1].round() as i64);
        doc.occurrences.iter().map(|o| (place(o), key().placement(ObjectId::numbered(o.id), &renumbering))).collect()
    }

    /// A bracket placed 2 × 2 by a pattern of components, then 2 × 3: its second copy moves from
    /// (24, 0) to (0, 28), so the copies have a reason, and only the first placement an id. In one
    /// direction every placement that stays keeps its id. The copies of a pattern of a pattern, and
    /// of a component listed twice, have a reason too.
    #[test]
    fn placements_a_pattern_moves_give_a_reason() {
        let placed = |patterns: Vec<Value>| {
            let mut doc = Document::new("Assembly");
            doc.components = serde_json::from_value(json!([{"id": 5, "name": "Bracket"}])).unwrap();
            doc.occurrences = serde_json::from_value(json!([{"id": 8, "component": 5, "name": "Bracket:1"}])).unwrap();
            doc.next_id = 100;
            doc.features = serde_json::from_value(Value::Array(patterns)).unwrap();
            assert!(crate::reconcile_component_patterns(&mut doc, &crate::ModelState::default()).unwrap().is_empty());
            doc
        };
        let of_part = |mut pattern: Value| {
            pattern["features"] = json!([]);
            pattern["components"] = json!([5]);
            pattern
        };
        let recounted = |doc: &Document, pattern: Value| {
            let mut doc = doc.clone();
            let changed: crate::Feature = serde_json::from_value(pattern).unwrap();
            if let (FeatureKind::Pattern { pattern, .. }, FeatureKind::Pattern { pattern: new, .. }) = (&mut doc.features[0].kind, changed.kind) {
                *pattern = new;
            }
            assert!(crate::reconcile_component_patterns(&mut doc, &crate::ModelState::default()).unwrap().is_empty());
            doc
        };
        let at = |doc: &Document, id: u64| doc.occurrences.iter().find(|o| o.id == id).map(|o| (o.transform[3][0], o.transform[3][1]));

        let four = placed(vec![of_part(grid(2, 2))]);
        let six = recounted(&four, of_part(grid(2, 3)));
        assert_eq!((four.occurrences.len(), six.occurrences.len()), (4, 6));
        let second = four.occurrences[2].id;
        assert_eq!((at(&four, second), at(&six, second)), (Some((24.0, 0.0)), Some((0.0, 28.0))));
        for doc in [&four, &six] {
            for (at, id) in placements(doc) {
                let expected = if at == (0, 0) { key().placement(ObjectId::numbered(8), &BTreeSet::new()) } else { Err(NoLastingId::PatternCopy) };
                assert_eq!(id, expected, "{at:?}");
            }
        }

        let along = |count| of_part(row(3, &[], [1.0, 0.0, 0.0], count, 24.0));
        let three = placed(vec![along(3)]);
        let (before, after) = (placements(&three), placements(&recounted(&three, along(5))));
        assert_eq!((before.len(), after.len()), (3, 5));
        assert!(after.values().all(Result::is_ok), "{after:?}");
        assert!(before.iter().all(|(at, id)| after.get(at) == Some(id)), "{before:?} {after:?}");

        let again = placed(vec![along(2), row(4, &[3], [0.0, 1.0, 0.0], 2, 50.0)]);
        let ids = placements(&again);
        assert_eq!(ids.iter().filter(|(_, id)| id.is_ok()).map(|(at, _)| *at).collect::<Vec<_>>(), [(0, 0), (24, 0)], "{ids:?}");
        assert_eq!(ids.len(), 4);

        // Round an axis, the copy at 120° is the first of three and the second of six.
        let round = |count| of_part(ring(3, &[], [0.0, 0.0, 0.0], count));
        let three = placed(vec![round(3)]);
        let six = recounted(&three, round(6));
        let turn = |doc: &Document, id: u64| doc.occurrences.iter().find(|o| o.id == id).map(|o| (o.transform[0][0] * 1e6).round() / 1e6);
        let first = three.occurrences[1].id;
        assert_eq!((turn(&three, first), turn(&six, first)), (Some(-0.5), Some(0.5)));
        for (doc, copies) in [(&three, 2), (&six, 5)] {
            assert_eq!(renumbering_placements(doc).len(), copies);
            assert!(!renumbering_placements(doc).contains(&8));
        }

        let mut twice = along(2);
        twice["components"] = json!([5, 5]);
        let ids: Vec<_> = renumbering_placements(&placed(vec![twice])).into_iter().collect();
        assert_eq!(ids.len(), 2, "both copies");
    }

    /// Copies in one direction keep their numbers when the count changes, and a mirror of them does
    /// too. A pattern of a pattern does not: its copies are numbered row by row.
    #[test]
    fn copies_in_one_direction_have_ids_and_a_pattern_of_a_pattern_has_not() {
        let along = |count| row(3, &[2], [1.0, 0.0, 0.0], count, 12.0);
        let ids = |features: &[Value]| {
            let (doc, model) = built(features);
            (renumbering_patterns(&doc), walls(&doc, &model))
        };
        let kept = |before: &BTreeMap<(i64, i64), (String, NameIds)>, after: &BTreeMap<(i64, i64), (String, NameIds)>| {
            before.iter().filter(|(at, wall)| after.get(at) == Some(wall)).count()
        };
        let ((none, two), (_, three)) = (ids(&[plate(), bore(2, 8.0, 8.0), along(2)]), ids(&[plate(), bore(2, 8.0, 8.0), along(3)]));
        assert!(none.is_empty());
        assert!(three.values().all(|(_, id)| id.own.is_ok()), "{three:?}");
        assert_eq!((two.len(), three.len(), kept(&two, &three)), (2, 3, 2));

        let mirror = json!({"id": 4, "name": "Mirror", "type": "mirror", "features": [2, 3], "plane":
                {"type": "custom", "plane": {"origin": [0, 30, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}});
        let mirrored = |count| ids(&[plate(), bore(2, 8.0, 8.0), along(count), mirror.clone()]);
        let ((none, two), (_, three)) = (mirrored(2), mirrored(3));
        assert!(none.is_empty());
        assert!(three.values().all(|(_, id)| id.own.is_ok()), "{three:?}");
        assert_eq!((two.len(), three.len(), kept(&two, &three)), (4, 6, 4));

        let rows = |count| ids(&[plate(), bore(2, 8.0, 8.0), along(count), row(4, &[2, 3], [0.0, 1.0, 0.0], 3, 14.0)]);
        let ((found, two), (_, three)) = (rows(2), rows(3));
        assert_eq!(found, BTreeSet::from([4]));
        assert_eq!((two.len(), three.len()), (6, 9));
        let moved = two.iter().find(|(at, (name, _))| three.iter().any(|(other, (same, _))| same == name && other != *at));
        assert!(moved.is_some(), "a copy's name moves to another bore: {two:?} {three:?}");
        for (at, (name, id)) in two.iter().chain(&three) {
            assert_eq!(id.own.is_err(), name.contains("@F4."), "{name} at {at:?}");
        }
    }

    /// The numbers of the copies of several patterns in one mirror run on from one to the next, and a
    /// mirror of a pattern in two directions moves as that does. Features that copy each other are no
    /// endless loop, and their copies have no id.
    #[test]
    fn a_mirror_moves_numbers_as_what_it_copies_does() {
        let mut doc = Document::new("Patterns");
        let mirror = |id: u64, of: &[u64]| json!({"id": id, "name": format!("M{id}"), "type": "mirror", "features": of, "plane": {"type": "origin", "name": "YZ"}});
        let x = [1.0, 0.0, 0.0];
        let features = [
            bore(2, 8.0, 8.0),
            grid(2, 2),
            row(4, &[2], x, 2, 5.0),
            row(5, &[2], x, 2, 9.0),
            mirror(6, &[4]),
            mirror(7, &[4, 5]),
            mirror(8, &[3]),
            mirror(9, &[8]),
            mirror(10, &[4, 4]),
            row(11, &[11, 99], x, 2, 5.0),
            mirror(12, &[13]),
            mirror(13, &[12]),
        ];
        doc.features = serde_json::from_value(json!(features)).unwrap();
        assert_eq!(renumbering_patterns(&doc), BTreeSet::from([3, 7, 8, 9, 11, 12, 13]));
    }
}
