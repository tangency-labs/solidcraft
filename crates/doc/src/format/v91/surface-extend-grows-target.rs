//! A Surface Extend up to a whole body can save `"extend_target": true` (#31077): the faces of that
//! body the extension stops on grow too, their surfaces continued, so the two meet all along the
//! extension's far end, and the target body is changed by the feature. It is saved only when set;
//! an older design has no such field and needs no step: its target bodies are left as they are.
//! The last release opens a design that has it with the newer-file warning and builds the
//! extension without growing the target, because its typed reading leaves the field out; saving
//! there keeps the field, as `newer_file` does.
//!
//! Not a format change, but a change of what designs build: an unflagged `up_to: {body}` that was
//! refused because part of the extension never met the body (the body smaller than the
//! extension) now builds, stopping on the surfaces of the faces it meets first, extended.
