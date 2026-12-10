//! Save a weld's treatment (#24180 W39): `treatment` with a `preheat` and a `pwht` (post-weld heat
//! treatment), each a plain line in the user's words, and `low_hydrogen`; saved only when set.
//! Older designs have none, and nothing changes for them. The last release warns about the newer
//! format and preserves the weld data it cannot read when saving.
