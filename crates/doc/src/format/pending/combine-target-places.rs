//! A Combine that uses up a tool body of another component than its target's saves `target_places`:
//! where the target's body stood when the Combine was made, in the nearest component that holds the
//! components of both (#15374). The tool is met from there, so the cut goes along when the target's
//! component is moved. A tool that is kept, that stands inside the target's component, or that the
//! Combine's own placement puts against the target needs none. An older design has none and is not
//! rewritten: its tools are met where they stand, as before. The last release opens a design that has
//! them with a newer-format warning, meets every tool where it stands, and keeps the places when saving.
