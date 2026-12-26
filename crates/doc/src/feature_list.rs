//! A design's timeline: its features in a [`SharedList`] (#27041).
//!
//! A command's undo step keeps the design as it was, so the first change a command makes copies
//! the whole document (`Arc::make_mut`). With every feature held in place, adding or moving one
//! body copied every feature of a long timeline (with its names, picks and expressions) at every
//! command: on 800 boxes then 600 moves, about a tenth of each command's time. Shared, a command
//! that changes one feature copies that one.
//!
//! Speed #27041 (S4): without it every command, and every undo step, copies every feature. Pinned
//! by `speed_27041_a_command_at_the_end_costs_what_it_adds`.

use serde::Deserializer;

use crate::Feature;
use crate::shared_list::{SharedList, SharedSlice};

/// The features of a design, in timeline order.
pub type FeatureList = SharedList<Feature>;

/// A run of a timeline's features, read and changed as a slice of features is.
pub type FeatureSlice = SharedSlice<Feature>;

/// The document's `features` as the file reader gives them ([`crate::format::deserialize_features`]).
pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<FeatureList, D::Error> {
    crate::format::deserialize_features(deserializer).map(FeatureList::from)
}
