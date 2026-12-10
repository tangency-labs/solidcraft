//! Save the names asked for the bodies a cut that keeps the material it removes makes (#29393)
//! in the feature's own `requested_kept_names`, as `requested_body_names` keeps them for
//! `body_names`: when a configuration suppresses the feature that holds such a name, the kept
//! body that asked for it gets it back. An older design has no such field: its kept bodies keep
//! the names saved in `kept_names`, and a rename or an edit of the cut records the request. A
//! design with it opens in the last release with a warning about the newer format number, and
//! that release keeps the field it cannot read.
