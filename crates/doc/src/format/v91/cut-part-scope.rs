//! A cut or intersect that names no bodies, sketched on the face of a part inside the active
//! component, saves `participants: ["*component:<id>"]`: every body of that part, read again at
//! each rebuild, so a body added to the part earlier in the history is cut too and no other
//! part is (T-6296). Designs saved before have no such entry and rebuild as they did. The last
//! release opens a design saved by this build with a warning about its newer format number, and
//! reads `*component:<id>` as the name of a body it does not have: that one cut fails to build
//! and says so, and the rest of the design opens.
