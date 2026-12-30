//! Save one standard for the whole design (#40777): `design_standard`, with the `id` of the choice
//! (iso or asme), the `revision` of what it stood for and, under `areas`, the edition that the
//! model's tolerances, the drawings' tolerances and numbers, new welds and the first choice of
//! standard parts use. It is saved only when chosen. Older designs have none and read as before: by
//! their units and by the size of each drawing's first sheet. The last release warns about the newer
//! format, keeps the field when saving, and reads the design by its units: a design in millimetres
//! set to ASME shows as ISO there.
