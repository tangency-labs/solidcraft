//! An assembly can save `clash_review`: the pairs of parts whose clash is to be fixed or still open
//! (`decisions`, with sides as in `intended_contacts`, a state `to_fix` or `open` and the reason
//! the user gave), the settings of the last saved check (`check`), and what that check found
//! (`findings`: both bodies by name, making feature and occurrences, with volume, `radii` (how far
//! the material lies from the principal planes), centre of mass and frame, and the shared volume
//! with its centre and `spread` (its second moments as lengths), or the gap) (#39281). A volume of
//! 1e9 mm³ or more is a whole number, up to 1e18. No mesh and no shape is saved. The accepted pairs
//! stay where they were, in `intended_contacts`, so those of an older design are accepted ones. An
//! older design has no review: it is written as before until a decision or a check is saved in it.
//! The last release opens a design that has one with its notice that a newer SolidCraft saved it,
//! checks clashes as if there were none, and keeps it when it saves.
