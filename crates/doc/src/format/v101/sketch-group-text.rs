//! Sketch groups can carry text links (#34470). Each `SketchGroup` saves `texts` (omitted when
//! empty): one entry per member text link with its link id and pose in the group's frame (`at`,
//! `angle`, `height`, and `letter_spacing` when nonzero). Older designs have no groups containing
//! text, so `texts` defaults to empty and nothing changes for them. The last release opens a
//! design that has it with a warning about the newer format number, keeps `texts` as an unknown
//! field when saving, and opens the sketch; because older releases lock every linked point, the
//! grouped text stays at its saved pose instead of moving with the group.
