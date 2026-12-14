//! A structured link saves the ids of the linked design's components with suppressed features
//! so the bill of materials recognizes parts switched off in that design. Older links have no
//! such ids until the source is read again. The last release warns about the newer format,
//! opens what it can read and keeps what it cannot.
