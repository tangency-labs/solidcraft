//! The neutral plane of a draft and the parting plane of a parting draft may be a face of a body with
//! its attachment, as a mirror's plane is saved, and the draft then follows the face when the model
//! changes. Older designs have the fixed plane the face had: they stay as saved, and nothing is
//! rewritten as they open.
//! The last release opens a design with such a draft with a newer-format warning, drafts about the
//! plane saved with the face, which is right until the face moves, and keeps the attachment when
//! saving.
