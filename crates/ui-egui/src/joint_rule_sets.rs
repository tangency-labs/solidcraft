//! Company joint rule sets (#21885): the user's own sets, each a built-in set made only stricter,
//! kept in preferences and offered by the Joint Plate dialog's Rules section. A rule set is a
//! fabrication aid, not a design check.
use serde::{Deserialize, Serialize, de};
use solidcraft_engine::doc::{
    joint_rule_file::MAX_SETS,
    joint_rules::{Company, name_key},
};
use solidcraft_ui_text::format;

/// Stored as one preference array. An entry that doesn't read, that [`Company::validate`] refuses
/// or that repeats an earlier name ignoring case is dropped, and the rest load; so are the entries
/// past [`MAX_SETS`].
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Library(Vec<Company>);

impl<'de> Deserialize<'de> for Library {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LibraryVisitor;
        impl<'de> de::Visitor<'de> for LibraryVisitor {
            type Value = Library;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an array of company joint rule sets")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Library, A::Error> {
                let mut library = Library::default();
                for _ in 0..MAX_SETS {
                    let Some(row) = seq.next_element::<serde_json::Value>()? else { return Ok(library) };
                    if let Ok(set) = serde_json::from_value::<Company>(row) {
                        // A refused set is left out; the rest load.
                        let _ = library.add(set);
                    }
                }
                while seq.next_element::<de::IgnoredAny>()?.is_some() {}
                Ok(library)
            }
        }
        deserializer.deserialize_seq(LibraryVisitor)
    }
}

impl Library {
    pub(crate) fn sets(&self) -> &[Company] {
        &self.0
    }

    /// Names are unique ignoring case ([`name_key`]).
    fn find(&self, name: &str) -> Option<usize> {
        let name = name_key(name);
        self.0.iter().position(|set| name_key(&set.name) == name)
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Company> {
        self.find(name).and_then(|i| self.0.get(i))
    }

    /// Adds `set`; refused, naming why, when it isn't valid, its name is taken or the library is full.
    pub(crate) fn add(&mut self, set: Company) -> Result<(), String> {
        set.validate()?;
        if self.find(&set.name).is_some() {
            return Err(format("ui.joint_rules.name_exists", &[("name", &set.name)]));
        }
        if self.0.len() >= MAX_SETS {
            return Err(format("ui.joint_rules.full", &[("max", &MAX_SETS.to_string())]));
        }
        self.0.push(set);
        Ok(())
    }

    /// Replaces the set named `old` with `set`, which may rename it; refused as [`Library::add`].
    pub(crate) fn replace(&mut self, old: &str, set: Company) -> Result<(), String> {
        set.validate()?;
        let at = self.find(old).ok_or_else(|| format("ui.joint_rules.missing", &[("name", old)]))?;
        if self.find(&set.name).is_some_and(|other| other != at) {
            return Err(format("ui.joint_rules.name_exists", &[("name", &set.name)]));
        }
        if let Some(slot) = self.0.get_mut(at) {
            *slot = set;
        }
        Ok(())
    }

    pub(crate) fn remove(&mut self, name: &str) {
        if let Some(at) = self.find(name) {
            self.0.remove(at);
        }
    }

    /// Adds the sets whose names are free (Ruling 4): a name the library has already is skipped,
    /// so an import never changes a set. Returns how many were added and the names skipped.
    pub(crate) fn import(&mut self, sets: Vec<Company>) -> (usize, Vec<String>) {
        let mut added = 0;
        let mut skipped = Vec::new();
        for set in sets {
            let name = set.name.clone();
            match self.add(set) {
                Ok(()) => added += 1,
                Err(_) => skipped.push(name),
            }
        }
        (added, skipped)
    }
}
