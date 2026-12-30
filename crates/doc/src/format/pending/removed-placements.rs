//! A Remove feature can carry `occurrences`: the ids of the component placements it takes out of
//! the design from there on in the timeline. The component, its features and its joints stay
//! saved, and suppressing or deleting the feature brings the placement back.
//!
//! Older designs have none, so their Removes take out bodies only and need no step. The last
//! release opens a design that has one with a warning that a newer SolidCraft saved it: the
//! placement is shown again there, a Remove of placements alone reports that it has no bodies to
//! remove, and saving writes the ids back unchanged.
