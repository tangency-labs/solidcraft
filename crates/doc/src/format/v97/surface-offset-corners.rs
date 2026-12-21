//! A Surface Offset feature may save `corners` (#32027): `"extended"`, where picked faces that
//! turn sharply across an edge they share move as one sheet, each extended until the offsets meet
//! or trimmed where they cross, or `"apart"`, where each face moves on its own and they come apart
//! there. New features save it. Older designs need no transformation: they have no `corners`, which
//! means apart, so they build as before. The last release warns about the newer format number; it
//! can't read `corners`, so it keeps what it can't read and builds the feature apart.
