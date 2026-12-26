//! A display state as a value: how the design is shown (what is hidden), captured, applied and
//! compared. Named states saved with the design hold the same value, with the looks of the bodies.

use serde::{Deserialize, Serialize};

use crate::Visibility;

/// What is shown: a copy of the session's [`Visibility`] lists, without `locked_bodies` (locking
/// is not how the design looks, so a state neither stores nor changes it) and without
/// `before_isolate` (Isolate is a mode with its own way back, not a look: a state saved while
/// isolating keeps the isolated view, and applying any state ends the Isolate). `==` compares two
/// states.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VisibilitySnapshot {
    #[serde(default)]
    pub visibility: Visibility,
}

impl VisibilitySnapshot {
    /// The state `visibility` holds now.
    pub fn capture(visibility: &Visibility) -> Self {
        Self { visibility: Visibility { locked_bodies: Vec::new(), before_isolate: None, ..visibility.clone() } }
    }
    /// Make `visibility` this state, exactly, except that the bodies locked stay locked. Entries
    /// naming a body, sketch or placement that no longer exists stay in the lists: they hide
    /// nothing, and undoing the delete brings the item back as it was.
    pub fn apply(&self, visibility: &mut Visibility) {
        let locked_bodies = std::mem::take(&mut visibility.locked_bodies);
        let mut next = Visibility { locked_bodies, before_isolate: None, ..self.visibility.clone() };
        // A list that holds the same entries as the one it replaces stays as it is: a view that
        // already shows what the state shows is left alone, whatever order things were hidden in.
        macro_rules! keep_order {
            ($($field:ident),* $(,)?) => {
                $(if same_entries(&visibility.$field, &next.$field) {
                    next.$field = std::mem::take(&mut visibility.$field);
                })*
            };
        }
        keep_order!(
            hidden_bodies,
            hidden_occurrences,
            hidden_origin,
            hidden_sketches,
            shown_sketches,
            hidden_joints,
            hidden_joint_origins,
            hidden_routes,
            shown_component_origins,
            hidden_profiles,
            shown_dimensions,
            hidden_folders,
            disabled_occurrences,
            hidden_weld_symbols,
        );
        *visibility = next;
    }
    /// Does `visibility` show exactly what this state shows (locks apart)? Lists are compared as
    /// sets: the order things were hidden in does not matter.
    pub fn matches(&self, visibility: &Visibility) -> bool {
        self.matches_placements(visibility, |_| true)
    }
    /// [`Self::matches`] for a state whose hidden placements `keep` says are still there: the
    /// others are not compared, as applying the state leaves them out of the view.
    pub fn matches_placements(&self, visibility: &Visibility, keep: impl Fn(&Vec<u64>) -> bool) -> bool {
        // Exhaustive, so that a new field must be decided here. Nothing is copied.
        let Visibility {
            hidden_bodies,
            hidden_occurrences,
            hidden_origin,
            hidden_sketches,
            hidden_sketch_copies,
            shown_sketches,
            hidden_joints,
            hidden_joint_origins,
            hidden_weld_symbols,
            hidden_routes,
            origin_hidden,
            shown_component_origins,
            hidden_profiles,
            shown_dimensions,
            locked_bodies: _,
            hidden_folders,
            opacity,
            disabled_occurrences,
            before_isolate: _,
        } = &self.visibility;
        same_entries_where(hidden_occurrences, &keep, &visibility.hidden_occurrences)
            && same_entries(hidden_bodies, &visibility.hidden_bodies)
            && same_entries(hidden_origin, &visibility.hidden_origin)
            && same_entries(hidden_sketches, &visibility.hidden_sketches)
            && kept_copies(hidden_sketch_copies, &keep).eq(kept_copies(&visibility.hidden_sketch_copies, &|_| true))
            && same_entries(shown_sketches, &visibility.shown_sketches)
            && same_entries(hidden_joints, &visibility.hidden_joints)
            && same_entries(hidden_joint_origins, &visibility.hidden_joint_origins)
            && same_entries(hidden_weld_symbols, &visibility.hidden_weld_symbols)
            && same_entries(hidden_routes, &visibility.hidden_routes)
            && *origin_hidden == visibility.origin_hidden
            && same_entries(shown_component_origins, &visibility.shown_component_origins)
            && same_entries(hidden_profiles, &visibility.hidden_profiles)
            && same_entries(shown_dimensions, &visibility.shown_dimensions)
            && same_entries(hidden_folders, &visibility.hidden_folders)
            && opacity == &visibility.opacity
            && same_entries(disabled_occurrences, &visibility.disabled_occurrences)
    }
}

/// Each hidden sketch copy at a placement `keep` says is still there, in order.
fn kept_copies<'a>(
    copies: &'a std::collections::BTreeMap<u64, std::collections::BTreeSet<Vec<u64>>>,
    keep: &'a dyn Fn(&Vec<u64>) -> bool,
) -> impl Iterator<Item = (u64, &'a Vec<u64>)> {
    copies.iter().flat_map(move |(id, paths)| paths.iter().filter(move |p| keep(p)).map(move |p| (*id, p)))
}

/// Do two lists hold the same entries, in any order? The lists hold each entry once. Nothing
/// is cloned: lists that differ in length or in an entry in place are told apart by comparing
/// references.
fn same_entries<T: Ord>(a: &[T], b: &[T]) -> bool {
    same_entries_where(a, &|_| true, b)
}

/// [`same_entries`] for the entries of `a` that `keep` says to compare.
fn same_entries_where<T: Ord>(a: &[T], keep: &dyn Fn(&T) -> bool, b: &[T]) -> bool {
    let kept = a.iter().filter(|x| keep(x)).count();
    if kept != b.len() {
        return false;
    }
    if a.iter().filter(|x| keep(x)).eq(b.iter()) {
        return true;
    }
    let mut a: Vec<&T> = a.iter().filter(|x| keep(x)).collect();
    let mut b: Vec<&T> = b.iter().collect();
    a.sort_unstable();
    b.sort_unstable();
    a == b
}

/// A display state saved with the design: what is shown and how it looks. The camera is not part
/// of it: Named Views own that (an old file's `camera` field is ignored).
/// Its looks are display data too: applying it changes no geometry.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NamedDisplayState {
    pub name: String,
    #[serde(default)]
    pub snapshot: VisibilitySnapshot,
    /// How the bodies look (colours, appearances) when the state was saved. Absent in states
    /// saved before appearances were part of a state: applying those leaves the looks alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearances: Option<crate::appearance::Appearances>,
}

impl NamedDisplayState {
    /// A body was renamed: the state follows it, in what it hides and in the looks it keeps.
    pub fn rename_body(&mut self, old: &str, new: &str) {
        self.rename_bodies(&[(old, new)]);
    }

    /// Bodies were renamed together (`(old, new)` pairs, a chain or a cycle such as A <-> B): the
    /// state follows them all in one pass, as the design's own maps do, so a swap does not move an
    /// entry twice.
    pub fn rename_bodies(&mut self, pairs: &[(&str, &str)]) {
        if pairs.is_empty() {
            return;
        }
        let names: std::collections::BTreeMap<String, String> = pairs.iter().map(|&(old, new)| (old.to_string(), new.to_string())).collect();
        let destinations: std::collections::BTreeSet<String> = names.values().cloned().collect();
        // A stale entry of a deleted body that had a new name goes, as it does from the live
        // hides: it must not hide the renamed body, or leave the name twice.
        let hidden = &mut self.snapshot.visibility.hidden_bodies;
        *hidden = std::mem::take(hidden)
            .into_iter()
            .filter_map(|name| match names.get(&name) {
                Some(new) => Some(new.clone()),
                None => (!destinations.contains(&name)).then_some(name),
            })
            .collect();
        // The opacity it keeps follows the bodies too, as the live opacity does.
        let mut opacity = (*self.snapshot.visibility.opacity).clone();
        opacity.rename_bodies(&names, &destinations);
        if opacity != *self.snapshot.visibility.opacity {
            self.snapshot.visibility.opacity = opacity.into();
        }
        if let Some(looks) = &mut self.appearances {
            // Take every renamed body's look out first, then put them back under the new names:
            // a look must not land on a name whose own look has not moved yet.
            let moved: Vec<(String, _)> = names.iter().filter_map(|(old, new)| looks.bodies.remove(old).map(|look| (new.clone(), look))).collect();
            // A stale look on a new name goes, as a stale hide does.
            looks.bodies.retain(|name, _| !destinations.contains(name));
            looks.bodies.extend(moved);
            looks.faces.retain_mut(|face| match names.get(&face.body) {
                Some(new) => {
                    face.body = new.clone();
                    true
                }
                None => !destinations.contains(&face.body),
            });
        }
    }
}

/// Whose a display state is: every configuration's, or one configuration's (#5309).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayScope {
    All,
    /// The configuration row with this id.
    Configuration(u64),
}

impl crate::Document {
    /// The id of the active configuration's row, when there is one.
    pub fn active_configuration_id(&self) -> Option<u64> {
        self.configs.active_row().map(|r| r.id)
    }

    /// The display states on offer now: those of every configuration, then those of the active
    /// configuration. A name is used once among them.
    pub fn visible_display_states(&self) -> impl Iterator<Item = (DisplayScope, &NamedDisplayState)> {
        let own = self.active_configuration_id().and_then(|id| self.config_display_states.get(&id).map(|v| (id, v)));
        self.display_states
            .iter()
            .map(|s| (DisplayScope::All, s))
            .chain(own.into_iter().flat_map(|(id, v)| v.iter().map(move |s| (DisplayScope::Configuration(id), s))))
    }

    /// The display state on offer with this name, and whose it is.
    pub fn find_display_state(&self, name: &str) -> Option<(DisplayScope, &NamedDisplayState)> {
        self.visible_display_states().find(|(_, s)| s.name == name)
    }

    /// Does any display state have this name, among every configuration's and each configuration's
    /// own (also those of configurations that are not active)? A name is used once, so a state
    /// can always be found by it.
    pub fn display_state_name_taken(&self, name: &str) -> bool {
        self.display_states.iter().chain(self.config_display_states.values().flatten()).any(|s| s.name == name)
    }

    /// The list that holds the states of `scope`, for changing them.
    pub fn display_states_mut(&mut self, scope: DisplayScope) -> &mut Vec<NamedDisplayState> {
        match scope {
            DisplayScope::All => &mut self.display_states,
            DisplayScope::Configuration(id) => self.config_display_states.entry(id).or_default(),
        }
    }
}
