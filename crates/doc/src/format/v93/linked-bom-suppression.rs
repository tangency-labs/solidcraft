//! A structured link saves the ids of the linked design's components with suppressed features
//! so the bill of materials recognizes parts switched off in that design. An empty set means
//! none were suppressed. For older links missing the field, assembly.bom warns that it may
//! count switched-off parts until Update Links reads the source. The last release warns about
//! the newer format, opens what it can read and keeps what it cannot.
