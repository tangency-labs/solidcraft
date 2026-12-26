//! A joint can name a value as a read-only parameter: `value_params`, per value, the name its
//! current number is read under (`parameters.name_joint_value`). Only the name is saved; the
//! number is the joint's own value. Older designs have no names, so nothing in them is rewritten.
//! An older release opens a design that has them with a warning about the newer format, does not
//! read the names (a feature that reads one fails there until it is given a number) and keeps
//! them when it saves the design again, as it keeps the other fields it does not know
//! (`newer_file.rs`).
