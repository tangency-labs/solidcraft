//! A feature control frame on a drawing may name a common datum (`A-B`): a datum reference saves its
//! other datums in `common`, each with its modifier (#36625). It is saved only when there is one, so a
//! drawing without a common datum saves as before. The last release opens a drawing that has one with
//! a warning about the newer format number, opens what it can read and keeps the rest.
