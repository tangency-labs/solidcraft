//! Profiles of one area are listed as SolidCraft's main lists them, by the last digits of their
//! areas (APP-196, behaviour decision 258); nothing new is saved. A pick by place (`indices`) that
//! was saved while the list went another way means another profile now, and is rewritten as the
//! design opens. Two kinds of designs hold such picks:
//!
//! - Those that list `tied-profile-order` and not this change. Only test builds on scx from
//!   2026-12-17 on wrote that, at formats past 88, and they listed profiles of one area in the
//!   order their loops are found. A design a release saved and such a build saved again says the
//!   same as one made there: its picks are read as that build showed them, as the user last saw
//!   them.
//! - Formats 89 and 90 (0.62.0, 0.63.0). They summed the areas as today, with the `sin`, `cos`,
//!   `atan2` and `hypot` of the system they ran on ([`Former::OfSomeSystem`]). 0.64.0 has its own
//!   since, which today's order is made with, and saved format 91. A main build between the two
//!   says 90 with changes pending and may have either; it is taken as before the change.
//!
//! Up to format 88 `tied-profile-order.rs` does it. Every other design was saved in today's order.
use crate::profile_places::Former;
use solidcraft_sketch::{AreaSums, ListOrder};

/// The change the builds with the loops' order list.
const LISTED_BY_LOOPS: &str = "tied-profile-order";

/// The last format `tied-profile-order` rewrites.
const LAST_REWRITTEN_BEFORE: u32 = 88;

/// The last format saved with the areas of the system's C library.
const LAST_WITH_THE_SYSTEMS_LIBRARY: u32 = 90;

/// Every pick by place says it is one.
pub const TEXT_WORDS: &[&str] = &["indices"];

pub fn text_step(text: &str, applied: Option<&[String]>) -> crate::Result<Option<String>> {
    if applied.is_some_and(|names| names.iter().any(|n| n == LISTED_BY_LOOPS)) {
        return crate::profile_places::follow(text, Former::Known(ListOrder::TiesByLoop), |version| version > LAST_REWRITTEN_BEFORE);
    }
    crate::profile_places::follow(text, Former::OfSomeSystem(AreaSums::AboutFirstPoint), |version| {
        (LAST_REWRITTEN_BEFORE + 1..=LAST_WITH_THE_SYSTEMS_LIBRARY).contains(&version)
    })
}
