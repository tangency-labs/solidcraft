//! A design can save named motion envelope analyses (`saved_motion_envelopes`): the moving body,
//! joint, explicit range in joint command units, and optional fixed bodies to check. Body references
//! keep their definition name, creating feature ID, and occurrence path, where the root path may be
//! omitted. A missing reference stays missing if another body takes its name. The generated
//! envelope is not saved. An older design has no saved motion envelopes, and
//! the field is omitted when empty. The last release opens a design with this field with a warning
//! about the newer format and keeps what it can't read.
