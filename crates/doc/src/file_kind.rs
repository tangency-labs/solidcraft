//! File kinds (#22732): a design can say it is a part, an assembly or a drawing, and then holds only what
//! that kind may hold. A design without a kind is a hybrid design and holds anything, as every
//! design did before kinds.
//!
//! - A **part** holds bodies, features and sketches, and no components (so no placements and no
//!   joints either).
//! - An **assembly** holds components, their placements and joints, sketches (a layout sketch)
//!   and construction geometry. It makes no bodies of its own: every body comes from a component
//!   that is a part of its own (a linked design, an imported file, a standard part or a gear).
//! - A **drawing** holds its drawings and linked designs (Insert Design) with their placements
//!   and joints, sketches and construction geometry. It makes no bodies of its own and holds no
//!   component that is not a linked design or inside one. Its views can only show linked parts
//!   and assemblies.
//!
//! [`Document::kind_breaches`] lists what a design holds that its kind may not. The engine
//! refuses a command that adds to that list; a design that already breaks its kind (a damaged
//! file, or one a newer SolidCraft wrote) opens as it is and can still be cleaned up.
//!
//! The kind also shows in a file's name: [`NameTag`] puts a tag such as `_prt` after the name
//! (`bracket_prt.sc`) or before it (`PRT-bracket.sc`). The tag is only a hint for people: the
//! kind saved inside the design is the one that counts.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{Document, FeatureKind};

/// What a design is. `None` on a [`Document`] is a hybrid design.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Part,
    Assembly,
    Drawing,
}

impl FileKind {
    pub const ALL: [FileKind; 3] = [FileKind::Part, FileKind::Assembly, FileKind::Drawing];

    /// The id commands and saved designs use: `part`, `assembly`, `drawing`.
    pub fn id(self) -> &'static str {
        match self {
            FileKind::Part => "part",
            FileKind::Assembly => "assembly",
            FileKind::Drawing => "drawing",
        }
    }

    /// The kind an id names (`part`, `assembly`, `drawing`, ignoring case and surrounding spaces).
    pub fn parse(id: &str) -> Option<FileKind> {
        let id = id.trim();
        FileKind::ALL.into_iter().find(|kind| kind.id().eq_ignore_ascii_case(id))
    }

    /// The tag a file of this kind gets when no other is set: `_prt`, `_asm`, `_drw`, after the name.
    pub fn default_tag(self) -> NameTag {
        let text = match self {
            FileKind::Part => "_prt",
            FileKind::Assembly => "_asm",
            FileKind::Drawing => "_drw",
        };
        NameTag { text: text.to_string(), position: TagPosition::Suffix }
    }
}

/// Something a design holds that its kind may not.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KindBreach {
    /// A part holds this component, or a drawing one that is not a linked design (by id).
    Component(u64),
    /// An assembly or a drawing makes a body with this feature (by id), outside the parts it
    /// holds.
    Feature(u64),
}

impl Document {
    /// What this design holds that its kind may not (see the module notes), in a stable order:
    /// empty for a hybrid design.
    pub fn kind_breaches(&self) -> Vec<KindBreach> {
        match self.kind {
            None => Vec::new(),
            Some(FileKind::Part) => self.components.iter().map(|c| KindBreach::Component(c.id)).collect(),
            Some(FileKind::Assembly) => {
                let parts = self.part_components();
                self.features
                    .iter()
                    .filter(|f| !parts.contains(&f.component) && makes_assembly_body(&f.kind))
                    .map(|f| KindBreach::Feature(f.id))
                    .collect()
            }
            Some(FileKind::Drawing) => {
                let linked = self.linked_components();
                let components = self.components.iter().filter(|c| !linked.contains(&c.id)).map(|c| KindBreach::Component(c.id));
                let features = self
                    .features
                    .iter()
                    .filter(|f| !linked.contains(&f.component) && makes_assembly_body(&f.kind))
                    .map(|f| KindBreach::Feature(f.id));
                components.chain(features).collect()
            }
        }
    }

    /// What a breach names, for a refusal: a component's or a feature's name.
    pub fn kind_breach_name(&self, breach: &KindBreach) -> &str {
        match breach {
            KindBreach::Component(id) => self.components.iter().find(|c| c.id == *id).map_or("", |c| c.name.as_str()),
            KindBreach::Feature(id) => self.features.iter().find(|f| f.id == *id).map_or("", |f| f.name.as_str()),
        }
    }

    /// Is component `id` a part of its own in an assembly (see [`Document::part_components`])? The
    /// root (0) never is.
    pub fn is_part_component(&self, id: u64) -> bool {
        id != 0 && self.part_components().contains(&id)
    }

    /// The components that are parts of their own in an assembly: linked designs, standard parts
    /// and gears, and every component below one of them.
    fn part_components(&self) -> BTreeSet<u64> {
        self.below(self.links.keys().chain(self.parts.keys()).chain(self.gears.keys()).copied().collect())
    }

    /// The linked designs (Insert Design) and every component below one: all a drawing may hold.
    fn linked_components(&self) -> BTreeSet<u64> {
        self.below(self.links.keys().copied().collect())
    }

    /// `roots` and every component below one of them.
    fn below(&self, roots: BTreeSet<u64>) -> BTreeSet<u64> {
        let mut parts = roots;
        // Depth is bounded by the number of components; a damaged parent loop ends there too.
        for _ in 0..self.components.len() {
            let before = parts.len();
            parts.extend(self.components.iter().filter(|c| parts.contains(&c.parent)).map(|c| c.id).collect::<Vec<_>>());
            if parts.len() == before {
                break;
            }
        }
        parts
    }
}

/// Does a feature of this kind, in an assembly's own components, make or change a body? Sketches,
/// construction geometry, captured positions and patterns of components don't; an imported file
/// is a part the assembly holds; a feature a newer SolidCraft wrote is left to that release.
fn makes_assembly_body(kind: &FeatureKind) -> bool {
    match kind {
        FeatureKind::Sketch { .. }
        | FeatureKind::CapturePosition { .. }
        | FeatureKind::Import { .. }
        | FeatureKind::MeshImport { .. }
        | FeatureKind::NewerFileFeature { .. } => false,
        FeatureKind::Pattern { bodies, features, .. } => !bodies.is_empty() || !features.is_empty(),
        kind => !kind.is_construction(),
    }
}

/// Where a [`NameTag`] goes in a file's name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TagPosition {
    /// Before the name: `PRT-bracket`.
    Prefix,
    /// After the name: `bracket_prt` (the default).
    #[default]
    Suffix,
}

/// The tag that shows a file's kind in its name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NameTag {
    pub text: String,
    #[serde(default)]
    pub position: TagPosition,
}

/// The most characters a tag may have.
pub const MAX_TAG_CHARS: usize = 32;

impl NameTag {
    /// Why this tag can't be used in a file name, if it can't: it is empty, too long, or has a
    /// character some systems refuse in file names (`/ \ : * ? " < > |`, control characters) or
    /// a dot (which would read as the file's extension).
    pub fn problem(&self) -> Option<&'static str> {
        if self.text.trim().is_empty() {
            return Some("a tag can't be empty");
        }
        if self.text.chars().count() > MAX_TAG_CHARS {
            return Some("a tag can have at most 32 characters");
        }
        if self.text.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '.')) {
            return Some("a tag can't hold / \\ : * ? \" < > | or a dot");
        }
        None
    }

    /// Does `stem` (a file name without its extension) carry this tag? Letter case is ignored, as
    /// the file systems of Windows and macOS ignore it. A stem that is only the tag has no name.
    pub fn is_on(&self, stem: &str) -> bool {
        self.strip(stem).is_some()
    }

    /// `stem` without this tag: `bracket` for `bracket_prt`. None when it doesn't carry it.
    pub fn strip<'a>(&self, stem: &'a str) -> Option<&'a str> {
        let tag = self.text.as_str();
        if tag.is_empty() || stem.len() <= tag.len() {
            return None;
        }
        let rest = match self.position {
            TagPosition::Suffix => {
                let at = stem.len() - tag.len();
                (stem.is_char_boundary(at) && stem[at..].eq_ignore_ascii_case(tag)).then(|| &stem[..at])
            }
            TagPosition::Prefix => {
                let at = tag.len();
                (stem.is_char_boundary(at) && stem[..at].eq_ignore_ascii_case(tag)).then(|| &stem[at..])
            }
        }?;
        (!rest.trim().is_empty()).then_some(rest)
    }

    /// `name` with this tag: `bracket` gives `bracket_prt`. A name that already carries the tag
    /// is returned as it is, so the tag is never doubled.
    pub fn apply(&self, name: &str) -> String {
        if self.is_on(name) || self.text.is_empty() {
            return name.to_string();
        }
        match self.position {
            TagPosition::Suffix => format!("{name}{}", self.text),
            TagPosition::Prefix => format!("{}{name}", self.text),
        }
    }
}

/// The tag each kind gets: the defaults (`_prt`, `_asm`, `_drw`, after the name) until a host sets its
/// own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KindTags {
    pub part: NameTag,
    pub assembly: NameTag,
    pub drawing: NameTag,
}

impl Default for KindTags {
    fn default() -> Self {
        KindTags { part: FileKind::Part.default_tag(), assembly: FileKind::Assembly.default_tag(), drawing: FileKind::Drawing.default_tag() }
    }
}

impl KindTags {
    pub fn get(&self, kind: FileKind) -> &NameTag {
        match kind {
            FileKind::Part => &self.part,
            FileKind::Assembly => &self.assembly,
            FileKind::Drawing => &self.drawing,
        }
    }

    /// The kind whose tag `stem` carries. When two tags match (`_s` and `_sht` are both on
    /// `cover_sht`), the longer one wins.
    pub fn kind_of(&self, stem: &str) -> Option<FileKind> {
        FileKind::ALL.into_iter().filter(|kind| self.get(*kind).is_on(stem)).max_by_key(|kind| self.get(*kind).text.len())
    }

    /// The design's name in a file's stem: the stem without the tag of `kind`, else the stem.
    pub fn name_in<'a>(&self, kind: Option<FileKind>, stem: &'a str) -> &'a str {
        kind.and_then(|kind| self.get(kind).strip(stem)).unwrap_or(stem)
    }

    /// The file stem for a design named `name` of `kind`: the name with its tag, or the name for
    /// a hybrid design.
    pub fn file_stem(&self, kind: Option<FileKind>, name: &str) -> String {
        kind.map_or_else(|| name.to_string(), |kind| self.get(kind).apply(name))
    }
}

#[cfg(test)]
#[path = "file_kind_tests.rs"]
mod tests;
