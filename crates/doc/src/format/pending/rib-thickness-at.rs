//! A `rib` feature's `thickness_at`, saved only as `support`: its drafted walls have their
//! thickness on the face they stand on, not where they are drawn (#36517).
//! Older designs have none and keep their thickness at the sketch, so nothing changes for them.
//! The last release warns and preserves the field on save, but builds those walls with their
//! thickness at the sketch. It takes no saved model of such a design, and this version takes none
//! that release saved.
