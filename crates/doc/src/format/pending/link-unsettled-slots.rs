//! Keep 0-based `unsettled` Import body slots on `DesignLink` when a link update could not pair
//! them with a unique source body, so repeated `realign: "names"` calls keep refusing unverified
//! slot renames. Older files open with an empty set; the last release warns on the newer format
//! and preserves any saved slots when saving.
