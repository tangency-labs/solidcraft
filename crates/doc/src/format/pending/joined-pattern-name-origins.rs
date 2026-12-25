//! A Pattern with Join saves `pattern_name_origins`, `[{at, own, made_on}]`, while the name of a piece
//! is on another copy than its own: the copy that has the name, the one that had it first, and the
//! copies the steps on it were made on, by place (#36866). When the copies come apart the name goes
//! back to one of those copies. Saved only while there is such a name and a later step
//! asks for it. An older design has none: its
//! names stay on the copies they were saved on. The last release warns about the newer format number
//! and opens the design with the same bodies and names; the name stays on its copy there.
