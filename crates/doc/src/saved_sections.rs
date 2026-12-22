//! Saved Section Analyses: named sets of cutting planes a design keeps, so one can be shown in
//! place of another without filling in the planes again (#20649). The section on show is view
//! state; what is kept here is only what a name stands for.

use cad_values::Vec3;
use serde::{Deserialize, Serialize};

/// Longest name a saved section may have (characters).
pub const MAX_SAVED_SECTION_NAME_CHARS: usize = 128;
/// Most sections a design keeps.
pub const MAX_SAVED_SECTIONS: usize = 100;

fn yes() -> bool {
    true
}

/// The placed body names a section plane cuts or leaves whole. Older planes cut every body.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionScope {
    #[default]
    All,
    Include(std::collections::BTreeSet<String>),
    Exclude(std::collections::BTreeSet<String>),
}

impl SectionScope {
    pub fn is_all(&self) -> bool {
        matches!(self, Self::All)
    }

    pub fn cuts(&self, body: &str) -> bool {
        match self {
            Self::All => true,
            Self::Include(names) => names.contains(body),
            Self::Exclude(names) => !names.contains(body),
        }
    }
}

/// One cutting plane of a saved section: what lies on the side its normal points to is hidden.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedSectionPlane {
    /// The plane's id in the section (1 to 6); it decides the hatch angle.
    pub id: u64,
    /// A point on the plane (design coordinates, mm).
    pub origin: Vec3,
    /// The plane's unit normal.
    pub normal: Vec3,
    /// The plane was hidden with its eye: kept, cutting nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// A slice: both sides hidden, keeping a slab this thick (mm) about the plane (none: the
    /// normal side alone is hidden).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slice: Option<f64>,
    #[serde(default, skip_serializing_if = "SectionScope::is_all")]
    pub scope: SectionScope,
}

/// A named Section Analysis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedSection {
    pub name: String,
    /// The planes, shown and hidden, by id.
    #[serde(default)]
    pub planes: Vec<SavedSectionPlane>,
    /// Whether the cut faces are hatched.
    #[serde(default = "yes")]
    pub hatch: bool,
}

impl SavedSection {
    /// Whether `name` can name a saved section: 1 to [`MAX_SAVED_SECTION_NAME_CHARS`] characters.
    pub fn name_is_valid(name: &str) -> bool {
        !name.is_empty() && name.chars().count() <= MAX_SAVED_SECTION_NAME_CHARS
    }
}

/// Older builds restore unknown plane fields by section name and plane id. A rename
/// loses the match, and replacing a section can reuse both keys. Keep the whole
/// list opaque to those builds when any plane depends on a body selection. Their
/// newer-file reader then preserves the list or reports an explicit replacement.
pub(crate) mod storage {
    use super::SavedSection;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Stored<T> {
        Scoped { sections: T },
        Plain(T),
    }

    pub fn serialize<S: Serializer>(sections: &[SavedSection], serializer: S) -> Result<S::Ok, S::Error> {
        let scoped = sections.iter().flat_map(|s| &s.planes).any(|p| !p.scope.is_all());
        let stored = if scoped { Stored::Scoped { sections } } else { Stored::Plain(sections) };
        stored.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<SavedSection>, D::Error> {
        match Stored::deserialize(deserializer)? {
            Stored::Scoped { sections } | Stored::Plain(sections) => Ok(sections),
        }
    }
}
