//! A Delete Face feature saves `grow: true` when it may delete more than its pick where the
//! healer refuses the pick alone (the faces the pick encloses, a blind hole's floor with its
//! wall). Older designs omit the field and read it as off, so their Delete Face features rebuild
//! as they did, refusals included. The last release opens a design saved with this change with
//! its notice that a newer SolidCraft saved it and ignores `grow`: a Delete Face that grew is
//! then refused there, as it was before.
