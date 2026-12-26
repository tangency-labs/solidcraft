//! Joint Plate on timber (#21885): saves a wood screw fixing (`fixing: "wood_screw"`), its
//! `pilot_depth` and, without a rule set, its `pilot_diameter` (lengths, as expressions), and
//! each member's `loaded` tick (`members[].loaded`, left out when its end is loaded). Older plates
//! have none of them: their members are steel, their ends loaded, and they save no new key; no
//! step.
//!
//! The Timber rule set (`rules.set: "timber"`) saves its snapshot's own `timber` block (the screws,
//! nail and bolt rules, each with `a2_through` and `side_through` for a member running through the
//! joint, plate factors, plywood edges and pilot, each with its clause, edition and mark) and none
//! of the steel limits, and the plate's material (`rules.plate: "plywood"`, left out
//! for steel). A steel set's snapshot saves as before.
//! The last release warns about the newer format number, opens what it can read and keeps the rest.
