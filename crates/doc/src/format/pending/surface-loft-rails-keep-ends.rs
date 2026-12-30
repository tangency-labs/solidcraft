//! A Surface Loft along one or two guide rails made since #18246 leaves the ends its open sections
//! share where they are, as the two outlines of a wing tip do, and is saved with `rails_keep_ends`.
//! A loft without the field, so every one the last release saved, goes on carrying them off with
//! the rail and running past its sections: the mended surface has other edges, and what a design
//! saved before made on them would move or fail. Every edit keeps the field as it is; a loft made
//! again has it. Older designs need no step: the field missing says it. The last release opens a
//! design with this change with a warning about the newer format, keeps the field it cannot read
//! when saving, and builds such a loft past its sections.
