//! A feature control frame on the model may name a common datum (`A-B`): a datum reference saves its
//! other datums in `common`, each with its modifier (#36625). It is saved only when there is one, so a
//! design without a common datum saves as before, and every frame of an older design reads as it did.
//! The last release opens a design that has one with a warning about the newer format number, leaves
//! out the annotations it can't read and keeps them when saving.
