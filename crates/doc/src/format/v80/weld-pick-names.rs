//! Save the persistent name of the face or edge a weld was picked on: a face or edge pick's
//! `name` (`F2:+z`), which finds it again after its part changes (T80). Older designs have none:
//! their picks are named from their parts the first time the weld follows them. The last release
//! warns about the newer format and preserves the weld data it cannot read when saving.
