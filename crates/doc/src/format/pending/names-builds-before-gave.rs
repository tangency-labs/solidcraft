//! A design's model cache keeps the name builds before #3438 gave a face, where it has another now
//! (`guessed`, beside `lent` and `earlier`): the flat wall a Shell raises at a round's end, the
//! flat face over a hole that reaches in under a wall, and what later features made of them. A
//! reference an older design saved finds its face by that name.
//!
//! An older design has no such record and needs no step. A window can show the model another build
//! kept with the design at once, and then rebuilds it: a face has the names that build gave it until
//! its timeline is evaluated, and both names from then on. A record without `guessed` reads as a model
//! none of whose faces had another name.
//!
//! The last release warns about the newer format number and names this change among those it
//! doesn't know. It evaluates the design from its timeline and gives those faces the names it
//! always gave them, so a reference to one that was picked with a newer build is reported as
//! lost there. Nothing in the design is lost, and saving writes the timeline back as it came.
