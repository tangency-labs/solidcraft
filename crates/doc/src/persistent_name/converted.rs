//! A name as a design writes it once its features have ids instead of numbers (#1017), for the
//! lasting ids (`crate::ids::lasting`), and what in the name keeps it from naming one thing for
//! good.
//!
//! The text is [`Display`](std::fmt::Display)'s with two differences. A feature is written with
//! all 26 characters of its id (`F4ayrdkv4kxgzevzmjj5186v1fq:top` for `F7:top`). The faces of an
//! edge and the faces around a piece are put in the order of that text, because the numbers they
//! were sorted by are gone.

use std::collections::BTreeSet;

use super::lexer::number;
use super::*;
use crate::ids::ObjectId;

/// Why a name may come to name something else, or cannot be converted. The later one is said when
/// a name has several.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Doubt {
    /// Something in it is told from its like by a number alone: an edge (`~k`), a piece (`#k`), the
    /// edge a blend rounds (`blend(3)`), or a place in a list, such as a face's in a body or file
    /// (`face:12`) and a curve's among those that split a face (`split:in:2`).
    Counted,
    /// It names a face of a linked design by a digest of its name there, feature numbers included.
    Linked,
    /// It names a face no feature made, after a body (`Body1:face:3`).
    NoFeature,
    /// A feature's number, or an id in its new spelling, stands in a text that is kept as written.
    Unreadable,
}

/// A converted name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Converted {
    pub(crate) text: String,
    pub(crate) doubt: Option<Doubt>,
    /// The patterns and mirrors whose copies it names, at any depth.
    pub(crate) copied_by: BTreeSet<u64>,
}

impl FaceName {
    /// The name with the id `id` gives each feature.
    pub(crate) fn converted(&self, id: &dyn Fn(FeatureId) -> ObjectId) -> Converted {
        Writer::write(id, |w| w.face(self))
    }
}

impl EdgeName {
    /// The name with the id `id` gives each feature.
    pub(crate) fn converted(&self, id: &dyn Fn(FeatureId) -> ObjectId) -> Converted {
        Writer::write(id, |w| w.edge(self))
    }

    /// The edge while its faces were whole: each face the one it is a piece of. `None` when no
    /// face is a piece, and for an edge between two pieces of one face, which the face had not.
    pub(crate) fn stem(&self) -> Option<EdgeName> {
        let faces: Vec<FaceName> = self.faces.iter().map(FaceName::stem).collect();
        let parted = faces.iter().enumerate().any(|(i, face)| faces.iter().skip(i + 1).any(|other| other == face));
        (faces != self.faces && !parted).then_some(EdgeName { faces, tie: None })
    }
}

struct Writer<'a> {
    id: &'a dyn Fn(FeatureId) -> ObjectId,
    doubt: Option<Doubt>,
    copied_by: BTreeSet<u64>,
}

impl Writer<'_> {
    fn write(id: &dyn Fn(FeatureId) -> ObjectId, name: impl FnOnce(&mut Writer<'_>) -> String) -> Converted {
        let mut writer = Writer { id, doubt: None, copied_by: BTreeSet::new() };
        let text = name(&mut writer);
        Converted { text, doubt: writer.doubt, copied_by: writer.copied_by }
    }

    fn doubt(&mut self, doubt: Doubt) {
        self.doubt = self.doubt.max(Some(doubt));
    }

    fn feature(&mut self, feature: FeatureId) -> String {
        let id = (self.id)(feature);
        if id.is_nil() {
            self.doubt(Doubt::NoFeature);
        }
        format!("F{}", id.encode())
    }

    fn edge(&mut self, edge: &EdgeName) -> String {
        let mut text = self.sorted(&edge.faces).join("|");
        if let Some(k) = edge.tie {
            self.doubt(Doubt::Counted);
            text.push_str(&format!("~{k}"));
        }
        text
    }

    fn sorted(&mut self, faces: &[FaceName]) -> Vec<String> {
        let mut faces: Vec<String> = faces.iter().map(|face| self.face(face)).collect();
        faces.sort_unstable();
        faces
    }

    fn face(&mut self, face: &FaceName) -> String {
        let mut text = match &face.base {
            Base::Made { feature, role } => format!("{}:{}", self.feature(*feature), self.role(role)),
            Base::Blend { feature, rounds: Rounds::Edge(edge) } => format!("{}:blend({})", self.feature(*feature), self.edge(edge)),
            Base::Blend { feature, rounds: Rounds::Index(k) } => {
                self.doubt(Doubt::Counted);
                format!("{}:blend({k})", self.feature(*feature))
            }
            Base::Inner { feature, offsets } => format!("{}:inner({})", self.feature(*feature), self.face(offsets)),
            Base::BodyFace { .. } | Base::Other(_) => {
                self.doubt(Doubt::NoFeature);
                FaceName { base: face.base.clone(), suffixes: Vec::new() }.to_string()
            }
        };
        for suffix in &face.suffixes {
            match suffix {
                Suffix::Copy { feature, instance } => {
                    self.copied_by.insert(feature.0);
                    text.push_str(&format!("@{}.{instance}", self.feature(*feature)));
                }
                Suffix::Piece(piece) => {
                    text.push_str(&format!("#[{}]", self.sorted(&piece.around).join(",")));
                    if let Some(k) = piece.tie {
                        self.doubt(Doubt::Counted);
                        text.push_str(&format!("#{k}"));
                    }
                }
                Suffix::Numbered(k) => {
                    self.doubt(Doubt::Counted);
                    text.push_str(&format!("#{k}"));
                }
            }
        }
        text
    }

    fn role(&mut self, role: &Role) -> String {
        match role {
            Role::Index(_) => self.doubt(Doubt::Counted),
            // A curve may be called `F10`, but a feature before a colon is a name inside the text.
            Role::Side { curve, profile } => {
                // The profile by its place among those of a loft.
                if profile.is_some() {
                    self.doubt(Doubt::Counted);
                }
                let inside = curve.rsplit_once(':').is_some_and(|(before, _)| before.split(':').any(|part| feature_number(part).is_some()));
                if inside || holds_an_id(curve) {
                    self.doubt(Doubt::Unreadable);
                }
            }
            Role::Other(text) => return self.other_role(role, text),
            _ => {}
        }
        role.to_string()
    }

    /// A role kept as text, with the features of the names inside it converted: the edge or rim it is
    /// named after, or the face it is written after (`bottom:F2:top`).
    fn other_role(&mut self, role: &Role, text: &str) -> String {
        match role.nested() {
            Some((opening, NestedRole::Edge(edge))) => return format!("{opening}{})", self.edge(&edge)),
            Some((opening, NestedRole::Rim(rim))) => return format!("{opening}{}", self.face(&rim)),
            None => {}
        }
        if holds_an_id(text) {
            self.doubt(Doubt::Unreadable);
        }
        let parts: Vec<&str> = text.split(':').collect();
        if parts.contains(&"link") {
            self.doubt(Doubt::Linked);
        }
        if counts(&parts) {
            self.doubt(Doubt::Counted);
        }
        let last = parts.len().saturating_sub(1);
        let written: Vec<String> = parts
            .iter()
            .enumerate()
            .map(|(k, part)| match feature_number(part) {
                Some(feature) if k > 0 && k < last && !text.contains('(') => self.feature(feature),
                Some(_) => {
                    self.doubt(Doubt::Unreadable);
                    part.to_string()
                }
                // A name in parentheses that is not one this module reads.
                None => {
                    if part.split(['(', '|']).skip(1).any(|inner| feature_number(inner).is_some()) {
                        self.doubt(Doubt::Unreadable);
                    }
                    part.to_string()
                }
            })
            .collect();
        written.join(":")
    }
}

/// Whether the parts of a role hold a bare number for a place in a list, where an edit can put
/// something else: `mesh:<digest>:face:4`, `fit_zone:3`, `split:in:2.out:3`, `fold:1`, or a form's
/// patch (`FormPatch12`). Two numbers are no such place: the id of a sketch point (`point:3:bore`),
/// and the segment of a tool's own profile (`bore:side:0`), which is the same in every design. The
/// profile of a lip's groove is the rim it is cut in, so its segments are places again.
fn counts(parts: &[&str]) -> bool {
    let bare = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    parts.iter().enumerate().any(|(k, part)| {
        let before = |back: usize| k.checked_sub(back).and_then(|at| parts.get(at)).copied();
        if part.starts_with("Form") && part.ends_with(|c: char| c.is_ascii_digit()) {
            return true;
        }
        match before(1) {
            _ if !bare(part.split('.').next().unwrap_or(part)) => false,
            Some("point") => false,
            Some("side") => matches!(before(2), None | Some("groove")),
            _ => true,
        }
    })
}

/// The feature `part` names, if it is `F<n>`.
fn feature_number(part: &str) -> Option<FeatureId> {
    part.strip_prefix('F').and_then(number::<u64>).map(FeatureId)
}

/// Whether `text` holds a feature in its new spelling (`F` and the 26 characters of an id), which a
/// name does not read yet: kept as written it could pass for a converted number.
fn holds_an_id(text: &str) -> bool {
    text.match_indices('F').any(|(at, _)| text.get(at + 1..at + 1 + ObjectId::CHARS).and_then(ObjectId::decode).is_some())
}
