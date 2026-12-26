//! A name as a design writes it once its features have ids instead of numbers (#1017), for the
//! lasting ids (`crate::ids::lasting`), and what in the name keeps it from naming one thing for
//! good.
//!
//! The text is [`Display`](std::fmt::Display)'s with three differences:
//!
//! - A feature is written with all 26 characters of its id (`F4ayrdkv4kxgzevzmjj5186v1fq:top` for
//!   `F7:top`).
//! - The faces of an edge and the faces around a piece are put in the order of that text, because
//!   the numbers they were sorted by are gone.
//! - The wall of a bore is `bore:side:0` and the face it starts at is `bore:top`, with a drill point
//!   or without. The tool with a point is turned from another profile, so its wall is named
//!   `bore:side:1` and the face it starts at `bore:side:0`. The same hole gets the one tool or the
//!   other as the plate gets thicker or thinner.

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
    /// (`face:12`) and a curve's among those that split a face (`split:in:2`). Or it is one of a ring
    /// spread evenly, which another count moves: a boss's rib (`rib2`), a spline's tooth (`tip3`).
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
    /// The bores with a drill point it names the wall or the point of.
    pub(crate) pointed: PointedBores,
}

/// The bores cut with a drill point among the names of a component, each as [`bore_of`] writes it.
/// Only the names of its other faces tell the face such a bore starts at, which is one of the model
/// when the hole starts inside the part, from the wall of a bore without a point: both are
/// `bore:side:0`.
pub(crate) type PointedBores = BTreeSet<String>;

impl FaceName {
    /// The name with the id `id` gives each feature, where `pointed` are the bores with a drill
    /// point among the names of its component.
    pub(crate) fn converted(&self, id: &dyn Fn(FeatureId) -> ObjectId, pointed: &PointedBores) -> Converted {
        Writer::write(id, pointed, |w| w.face(self))
    }
}

impl EdgeName {
    /// The name with the id `id` gives each feature, as [`FaceName::converted`].
    pub(crate) fn converted(&self, id: &dyn Fn(FeatureId) -> ObjectId, pointed: &PointedBores) -> Converted {
        Writer::write(id, pointed, |w| w.edge(self))
    }

    /// The edge while its faces were whole: each face the one it is a piece of. `None` when no
    /// face is a piece, and for an edge between two pieces of one face, which the face had not. It
    /// keeps the number that tells the edge from others between the same faces: which of them the
    /// whole faces' edge was is as uncertain.
    pub(crate) fn stem(&self) -> Option<EdgeName> {
        let faces: Vec<FaceName> = self.faces.iter().map(FaceName::stem).collect();
        let parted = faces.iter().enumerate().any(|(i, face)| faces.iter().skip(i + 1).any(|other| other == face));
        (faces != self.faces && !parted).then_some(EdgeName { faces, tie: self.tie })
    }
}

/// How deep names written one after the other in a role are read (`bottom:F2:cap:F1:top` is two).
const MAX_ROLE_DEPTH: usize = 32;

struct Writer<'a> {
    id: &'a dyn Fn(FeatureId) -> ObjectId,
    /// The bores with a drill point, as far as they are known.
    known: &'a PointedBores,
    /// How deep in faces a role is written after the writer is.
    depth: usize,
    doubt: Option<Doubt>,
    copied_by: BTreeSet<u64>,
    pointed: PointedBores,
}

impl Writer<'_> {
    fn write(id: &dyn Fn(FeatureId) -> ObjectId, known: &PointedBores, name: impl FnOnce(&mut Writer<'_>) -> String) -> Converted {
        let mut writer = Writer { id, known, depth: 0, doubt: None, copied_by: BTreeSet::new(), pointed: BTreeSet::new() };
        let text = name(&mut writer);
        Converted { text, doubt: writer.doubt, copied_by: writer.copied_by, pointed: writer.pointed }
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
            Base::Made { feature, role } => {
                let role = self.bore(face, *feature, role).unwrap_or_else(|| self.role(role));
                format!("{}:{role}", self.feature(*feature))
            }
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

    /// The role of a bore's wall, or of the face it starts at, in the one spelling both of its tools
    /// have here; `None` for every other role. A face another role is written after has no copies in
    /// its own name, so there a `bore:side:0` is taken for the wall: where it is not, two names are
    /// one, and neither gets an id.
    fn bore(&mut self, face: &FaceName, feature: FeatureId, role: &Role) -> Option<String> {
        let Role::Other(text) = role else { return None };
        let (part, segment) = text.rsplit_once(":side:")?;
        // At a sketch point it is written after the point's id, or after a digest of a long one
        // ([`crate::eval::hole_point_role`]).
        let at_point = part.starts_with("point:") || part.starts_with("point-digest:");
        if part != "bore" && !(at_point && part.ends_with(":bore")) {
            return None;
        }
        let pointed = (self.depth == 0).then(|| bore_of(face, feature, part));
        let starts = match segment {
            "0" => pointed.is_some_and(|bore| self.known.contains(&bore)),
            "1" => {
                self.pointed.extend(pointed);
                false
            }
            "2" => {
                self.pointed.extend(pointed);
                return None;
            }
            _ => return None,
        };
        Some(self.role(&Role::Other(if starts { format!("{part}:top") } else { format!("{part}:side:0") })))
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
        // The face the role is written after is a name of its own, read as one: what is doubtful in
        // it is doubtful here.
        let after = text.match_indices(":F").map(|(at, _)| at).find(|at| {
            let rest = text.get(at + 1..).unwrap_or_default();
            rest.split_once(':').is_some_and(|(feature, _)| feature_number(feature).is_some())
        });
        let (own, after) = after.filter(|_| !text.contains('(')).and_then(|at| text.split_at_checked(at)).unwrap_or((text, ""));
        if holds_an_id(own) {
            self.doubt(Doubt::Unreadable);
        }
        let parts: Vec<&str> = own.split(':').collect();
        if parts.contains(&"link") {
            self.doubt(Doubt::Linked);
        }
        if counts(&parts) {
            self.doubt(Doubt::Counted);
        }
        // A feature that starts no face's name, or stands in a name in parentheses that is not one
        // this module reads.
        let stray = |part: &&str| feature_number(part).is_some() || part.split(['(', '|']).skip(1).any(|inner| feature_number(inner).is_some());
        if parts.iter().any(stray) {
            self.doubt(Doubt::Unreadable);
        }
        let Some(name) = after.strip_prefix(':') else { return own.to_string() };
        match FaceName::parse(name).ok().filter(|_| self.depth < MAX_ROLE_DEPTH) {
            Some(face) => {
                self.depth += 1;
                let name = self.face(&face);
                self.depth -= 1;
                format!("{own}:{name}")
            }
            None => {
                self.doubt(Doubt::Unreadable);
                text.to_string()
            }
        }
    }
}

/// How [`PointedBores`] writes the bore that `face`, whose role in `feature` starts with `part`, is
/// of: its feature, the sketch point it is at, and which copy of a pattern it is.
fn bore_of(face: &FaceName, feature: FeatureId, part: &str) -> String {
    let copies = face.suffixes.iter().filter(|suffix| matches!(suffix, Suffix::Copy { .. })).cloned().collect();
    FaceName { base: Base::Made { feature, role: Role::Other(part.to_string()) }, suffixes: copies }.to_string()
}

/// Whether the parts of a role hold a number for a place in a list or a ring, where an edit can put
/// something else: `mesh:<digest>:face:4`, `fit_zone:3`, `split:in:2.out:3`, `fold:1`, a form's
/// patch (`FormPatch12`), or one of a boss's ribs (`rib1:side:0`) or a spline's teeth and spaces
/// (`tip3`, `space3:root`), which are spread evenly. The first rib is always at angle 0. Two numbers
/// are no such place: the id of a sketch point (`point:3:bore`), and the segment of a tool's own
/// profile (`cbore:side:0`), which is the same in every design. The profile of a lip's groove is the
/// rim it is cut in, so its segments are places again.
fn counts(parts: &[&str]) -> bool {
    let bare = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    // `tip3.1` is a further face of a tooth's top.
    let first = parts.first().map(|part| part.split('.').next().unwrap_or(part)).unwrap_or_default();
    let ring = ["rib", "tip", "root", "space", "tooth"].iter().any(|word| first.strip_prefix(word).is_some_and(bare));
    if ring && first != "rib0" {
        return true;
    }
    parts.iter().enumerate().any(|(k, part)| {
        let before = |back: usize| k.checked_sub(back).and_then(|at| parts.get(at)).copied();
        if part.starts_with("Form") && part.ends_with(|c: char| c.is_ascii_digit()) {
            return true;
        }
        match before(1) {
            _ if !bare(part.split('.').next().unwrap_or(part)) => false,
            Some("point" | "point-digest") => false,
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
