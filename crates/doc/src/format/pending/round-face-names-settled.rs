//! A design saves `rounds_named_before` (`true`) while its steps on faces of rounds from an older build
//! have not been given the names those faces have today (#36528), so the next open does it. A design
//! from before this change gets the same as it opens, from the bodies saved with it, so no step is
//! needed. The last release opens a design with the mark with a warning about the newer format and
//! keeps everything in it.
