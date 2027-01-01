//! A Capture Position saves where the joints had each part they moved (#43507): `placed`, a list of
//! `{"occurrence": id, "by": placement}`, where `by` is measured from where the step's moves, and
//! those of the steps before it, leave the part, in the part's own frame. Such a part's
//! `base_transform` is where it stood before the joints moved it, so the features made before the
//! step are built with it there. While the joints hold the part they place it; when one of them is
//! deleted, suppressed or has lost its face, the part stays at the last `placed`.
//!
//! `placed` is saved only where it has something, so a design without a captured joint move saves as
//! before. An older design has none: its parts stand where its joints have them, as in the build that
//! saved it, until they are next moved and captured, so no step is needed. The last release opens a
//! design that has it with a warning about the newer format number, and there the joints alone place
//! the parts: one whose joint goes is back at its `base_transform`.
